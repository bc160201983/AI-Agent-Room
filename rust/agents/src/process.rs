//! Runs a program: passes its output on, keeps the time limits, and ends it together with everything it started.

use crate::cancel::Cancel;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How long a program that has ended may keep its output open. Something it left running can hold on to it forever.
const DRAIN: Duration = Duration::from_secs(2);
/// How long to wait for a program to go after it was ended.
const GIVE_UP: Duration = Duration::from_secs(10);
const KEPT_ERRORS: usize = 100_000;

pub struct Limits {
    pub total: Duration,
    /// The longest silence.
    pub silent: Duration,
    /// How long a program may stay open after its answer was complete.
    pub linger: Duration,
}

/// What to do after a piece of output.
pub struct Heard {
    pub answered: bool,
    pub then: Input,
}

pub enum Input {
    Keep,
    Close,
    /// Send this and leave it open.
    More(Vec<u8>),
    /// Send this, then close.
    Last(Vec<u8>),
}

pub struct Ended {
    pub errors: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    /// It was closed because it stayed open after its answer.
    pub lingered: bool,
}

enum Message {
    Output(Vec<u8>),
    Error(Vec<u8>),
    Closed,
    Stop,
}

pub struct Start<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a str>,
    pub input: Vec<u8>,
    /// Leaves the program's input open until `hear` closes it.
    pub more_input: bool,
    /// Variables beside this app's own.
    pub env: &'a [(&'a str, &'a str)],
    /// Hears what the program writes to its error output, as it arrives.
    pub errors: Option<&'a mut dyn FnMut(&[u8])>,
}

/// Windows looks for a program in the current folder first, which is often the user's project. A project could hold its
/// own git.exe that way. This turns that off for a program and for what it starts.
pub const ONLY_INSTALLED: (&str, &str) = ("NoDefaultCurrentDirectoryInExePath", "1");

pub fn run(mut start: Start, limits: &Limits, cancel: &Cancel, mut hear: impl FnMut(&[u8]) -> Heard) -> io::Result<Ended> {
    let mut command = command(start.program, start.args);
    if let Some(cwd) = start.cwd.filter(|c| !c.is_empty()) {
        command.current_dir(cwd);
    }
    command.envs(start.env.iter().copied());
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = tree::spawn(&mut command)?;

    let (send, messages) = mpsc::channel();
    read(child.process.stdout.take(), send.clone(), Message::Output);
    read(child.process.stderr.take(), send.clone(), Message::Error);
    let (more, pieces) = mpsc::channel::<Vec<u8>>();
    let stdin = child.process.stdin.take();
    // On its own thread, because a program that isn't reading would block this one.
    std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            for piece in pieces {
                if stdin.write_all(&piece).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        }
    });
    let _ = more.send(start.input);
    let mut input = Some(more).filter(|_| start.more_input);
    let _listening = cancel.on_cancel(move || drop(send.send(Message::Stop)));

    let started = Instant::now();
    let mut heard = started;
    let mut answered: Option<Instant> = None;
    let mut errors = Vec::new();
    let (mut open, mut timed_out, mut lingered) = (2, false, false);
    let mut killed: Option<Instant> = None;
    let mut exit: Option<(Instant, Option<i32>)> = None;
    loop {
        if exit.is_none() {
            exit = child.process.try_wait()?.map(|status| (Instant::now(), status.code()));
        }
        if let Some((at, _)) = exit {
            if open == 0 || at.elapsed() > DRAIN {
                break;
            }
        } else if killed.is_some_and(|at| at.elapsed() > GIVE_UP) {
            break;
        } else if killed.is_none() {
            timed_out = !cancel.is_set() && (started.elapsed() >= limits.total || heard.elapsed() >= limits.silent);
            lingered = !cancel.is_set() && !timed_out && answered.is_some_and(|at| at.elapsed() >= limits.linger);
            if cancel.is_set() || timed_out || lingered {
                child.kill();
                killed = Some(Instant::now());
                continue;
            }
        }
        let wait = Duration::from_millis(if open == 0 { 20 } else { 100 });
        match messages.recv_timeout(wait) {
            Ok(Message::Output(piece)) => {
                heard = Instant::now();
                let next = hear(&piece);
                answered = next.answered.then_some(heard);
                match next.then {
                    Input::Keep => {}
                    Input::Close => input = None,
                    Input::More(piece) => drop(input.as_ref().map(|input| input.send(piece))),
                    Input::Last(piece) => drop(input.take().map(|input| input.send(piece))),
                }
            }
            Ok(Message::Error(piece)) => {
                heard = Instant::now();
                if let Some(hear) = &mut start.errors {
                    hear(&piece);
                }
                errors.extend_from_slice(&piece);
                if errors.len() > KEPT_ERRORS * 2 {
                    errors.drain(..errors.len() - KEPT_ERRORS);
                }
            }
            Ok(Message::Closed) => open -= 1,
            Ok(Message::Stop) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open = 0,
        }
    }
    if exit.is_some() && killed.is_none() {
        child.release();
    }
    Ok(Ended { errors: String::from_utf8_lossy(&errors).into_owned(), code: exit.and_then(|(_, code)| code), timed_out, lingered })
}

fn read(from: Option<impl Read + Send + 'static>, to: Sender<Message>, wrap: fn(Vec<u8>) -> Message) {
    std::thread::spawn(move || {
        let mut buffer = vec![0; 64 * 1024];
        if let Some(mut from) = from {
            while let Ok(count @ 1..) = from.read(&mut buffer) {
                if to.send(wrap(buffer[..count].to_vec())).is_err() {
                    return;
                }
            }
        }
        let _ = to.send(Message::Closed);
    });
}

/// How to start a program. Rust starts .cmd and .bat files through cmd.exe itself, and quotes what goes to them.
fn command(program: &Path, args: &[String]) -> Command {
    let script = cfg!(windows) && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1"));
    let mut command = if script {
        let mut shell = Command::new("powershell.exe");
        shell.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(program);
        shell
    } else {
        Command::new(program)
    };
    if let Some(path) = crate::find::path().filter(|_| !cfg!(windows)) {
        command.env("PATH", path);
    }
    // The Command Prompt takes the whole line as it is. Quoting it would change what it means.
    #[cfg(windows)]
    if program.file_name().is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe")) {
        std::os::windows::process::CommandExt::raw_arg(&mut command, args.join(" "));
        return command;
    }
    command.args(args);
    command
}

#[cfg(windows)]
mod tree {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::*;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// A program and what it starts, held in a Windows job. If this app ends unexpectedly, Windows ends them too.
    pub struct Running {
        pub process: Child,
        job: Option<HANDLE>,
    }

    pub fn spawn(command: &mut Command) -> io::Result<Running> {
        let process = command.creation_flags(CREATE_NO_WINDOW).spawn()?;
        // SAFETY: the job handle is checked before use, and the process handle is valid while `process` lives.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                None
            } else if limit(job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) && AssignProcessToJobObject(job, process.as_raw_handle() as HANDLE) != 0 {
                Some(job)
            } else {
                CloseHandle(job);
                None
            }
        };
        Ok(Running { process, job })
    }

    /// SAFETY: `job` must be a job handle.
    unsafe fn limit(job: HANDLE, flags: JOB_OBJECT_LIMIT) -> bool {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // An agent may put its own commands into a sandbox, which needs them outside this job.
        info.BasicLimitInformation.LimitFlags = flags | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        // SAFETY: the pointer and size describe `info`, which outlives the call.
        unsafe { SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size_of_val(&info) as u32) != 0 }
    }

    impl Running {
        pub fn kill(&mut self) {
            // Follows who started whom, so it also finds what left the job.
            let _ = Command::new("taskkill")
                .args(["/PID", &self.process.id().to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Some(job) = self.job {
                // SAFETY: the handle stays open until this is dropped. Finds what lost its parent.
                unsafe { TerminateJobObject(job, 1) };
            }
            let _ = self.process.kill();
        }

        /// The program ended by itself. What it left running, such as its own update, may finish.
        pub fn release(&mut self) {
            if let Some(job) = self.job {
                // SAFETY: the handle stays open until this is dropped.
                unsafe { limit(job, 0) };
            }
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            if let Some(job) = self.job.take() {
                // SAFETY: closed once, here.
                unsafe { CloseHandle(job) };
            }
        }
    }
}

#[cfg(unix)]
mod tree {
    use super::*;
    use std::os::unix::process::CommandExt;

    /// A program and what it starts, held in a process group of its own.
    pub struct Running {
        pub process: Child,
    }

    pub fn spawn(command: &mut Command) -> io::Result<Running> {
        command.process_group(0).spawn().map(|process| Running { process })
    }

    impl Running {
        pub fn kill(&mut self) {
            // SAFETY: only sends a signal. The process hasn't been waited for yet, so its number is still its own.
            unsafe { libc::kill(-(self.process.id() as i32), libc::SIGKILL) };
            let _ = self.process.kill();
        }

        pub fn release(&mut self) {}
    }
}
