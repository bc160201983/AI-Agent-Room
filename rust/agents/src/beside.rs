//! A program that goes on while something else looks at it. Everything it started ends when it is dropped, also what lost
//! its parent, such as a window that a script opened before it ended.

use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

const KEPT: usize = 100_000;

pub struct Beside {
    running: system::Running,
    said: Arc<Mutex<Vec<u8>>>,
}

impl Beside {
    /// `away` names the Windows desktop its windows open on, so that they never cover the user's or take the keyboard.
    pub fn start(program: &Path, args: &[String], folder: &str, away: Option<&str>) -> io::Result<Self> {
        let (running, outputs) = system::start(program, args, folder, away)?;
        let said = Arc::new(Mutex::new(Vec::new()));
        for from in outputs {
            keep(from, said.clone());
        }
        Ok(Beside { running, said })
    }

    /// The IDs of the program and of everything it started that still runs. Only Windows tells.
    pub fn processes(&self) -> Vec<u32> {
        self.running.processes()
    }

    /// Whether the program itself ended, and its exit code. What it started may still run.
    pub fn ended(&mut self) -> Option<Option<i32>> {
        self.running.ended()
    }

    /// The latest part of what it wrote.
    pub fn output(&self) -> String {
        String::from_utf8_lossy(&self.said.lock().unwrap_or_else(PoisonError::into_inner)).trim().to_owned()
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        self.running.end();
    }
}

/// Collects what a program writes until nobody can write any more.
fn keep(mut from: impl Read + Send + 'static, to: Arc<Mutex<Vec<u8>>>) {
    std::thread::spawn(move || {
        let mut buffer = vec![0; 16 * 1024];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            let mut said = to.lock().unwrap_or_else(PoisonError::into_inner);
            said.extend_from_slice(&buffer[..count]);
            if said.len() > KEPT * 2 {
                let extra = said.len() - KEPT;
                said.drain(..extra);
            }
        }
    });
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::*;

    /// A program and what it starts, held in a Windows job. If this app ends unexpectedly, Windows ends them too.
    pub struct Running {
        process: OwnedHandle,
        job: OwnedHandle,
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    /// One line, as programs take it apart again. The Command Prompt takes the line as it is.
    pub(super) fn line(program: &Path, args: &[String]) -> String {
        let mut line = format!("\"{}\"", program.display());
        let as_is = program.file_name().is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"));
        for arg in args {
            line.push(' ');
            if as_is || (!arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"'])) {
                line += arg;
                continue;
            }
            line.push('"');
            let mut slashes = 0;
            for letter in arg.chars() {
                match letter {
                    '\\' => slashes += 1,
                    // Those before a quote count half.
                    '"' => line.extend(std::iter::repeat_n('\\', slashes + 1)),
                    _ => {}
                }
                if letter != '\\' {
                    slashes = 0;
                }
                line.push(letter);
            }
            line.extend(std::iter::repeat_n('\\', slashes));
            line.push('"');
        }
        line
    }

    pub fn start(program: &Path, args: &[String], folder: &str, away: Option<&str>) -> io::Result<(Running, Vec<io::PipeReader>)> {
        let checked = |worked: bool| if worked { Ok(()) } else { Err(io::Error::last_os_error()) };
        // SAFETY: a new job, closed when its owner goes. The size describes `limits`, which outlives the call.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            checked(!job.is_null())?;
            let job = OwnedHandle::from_raw_handle(job);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            checked(SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32) != 0)?;
            job
        };
        // It inherits this app's own PATH, and this brings that up to date.
        crate::find::path();
        let (reader, writer) = io::pipe()?;
        // SAFETY: the pipe is open. Only its end for writing goes to the program.
        checked(unsafe { SetHandleInformation(writer.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } != 0)?;
        let mut desktop = away.map(|name| wide(OsStr::new(name)));
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut().map_or(std::ptr::null_mut(), |name| name.as_mut_ptr()),
            dwFlags: STARTF_USESTDHANDLES,
            hStdOutput: writer.as_raw_handle(),
            hStdError: writer.as_raw_handle(),
            ..Default::default()
        };
        let (path, mut line, folder) = (wide(program.as_os_str()), wide(OsStr::new(&line(program, args))), wide(OsStr::new(folder)));
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: every text ends with a zero and outlives the call. The two handles are owned right after it.
        let (process, thread) = unsafe {
            checked(CreateProcessW(path.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, CREATE_NO_WINDOW | CREATE_SUSPENDED, std::ptr::null(), folder.as_ptr(), &start, &mut made) != 0)?;
            (OwnedHandle::from_raw_handle(made.hProcess), OwnedHandle::from_raw_handle(made.hThread))
        };
        // It starts only once it is held, so nothing it starts can get away.
        // SAFETY: all three handles are open.
        let held = unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) != 0 && ResumeThread(thread.as_raw_handle()) != u32::MAX };
        if !held {
            let error = io::Error::last_os_error();
            // SAFETY: the handle is open. Not in the job, it would wait for ever.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
            return Err(error);
        }
        Ok((Running { process, job }, vec![reader]))
    }

    impl Running {
        fn job(&self) -> HANDLE {
            self.job.as_raw_handle()
        }

        pub fn processes(&self) -> Vec<u32> {
            const MOST: usize = 512;
            #[repr(C)]
            struct List {
                assigned: u32,
                listed: u32,
                ids: [usize; MOST],
            }
            let mut list = List { assigned: 0, listed: 0, ids: [0; MOST] };
            // SAFETY: the pointer and size describe `list`, which outlives the call. Without room for all, it fills what fits.
            unsafe { QueryInformationJobObject(self.job(), JobObjectBasicProcessIdList, (&raw mut list).cast(), size_of::<List>() as u32, std::ptr::null_mut()) };
            list.ids[..(list.listed as usize).min(MOST)].iter().map(|id| *id as u32).collect()
        }

        pub fn ended(&mut self) -> Option<Option<i32>> {
            let mut code = 0;
            // SAFETY: the handle is open, and the pointer is to a local.
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_OBJECT_0 }.then(|| (unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } != 0).then_some(code as i32))
        }

        pub fn end(&mut self) {
            // SAFETY: both handles are open. It waits a little, so that files the program held are free again.
            unsafe {
                TerminateJobObject(self.job(), 1);
                WaitForSingleObject(self.process.as_raw_handle(), 5000);
            }
        }
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    /// A program and what it starts, held in a process group of its own.
    pub struct Running(Child);

    pub fn start(program: &Path, args: &[String], folder: &str, _away: Option<&str>) -> io::Result<(Running, Vec<io::PipeReader>)> {
        let (reader, writer) = io::pipe()?;
        let mut command = Command::new(program);
        if let Some(path) = crate::find::path() {
            command.env("PATH", path);
        }
        command.args(args).current_dir(folder).stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer).process_group(0);
        Ok((Running(command.spawn()?), vec![reader]))
    }

    impl Running {
        pub fn processes(&self) -> Vec<u32> {
            vec![]
        }

        pub fn ended(&mut self) -> Option<Option<i32>> {
            self.0.try_wait().ok().flatten().map(|status| status.code())
        }

        pub fn end(&mut self) {
            // SAFETY: only sends a signal. The group has the number of its first process.
            unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "waited too long for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn quotes_what_a_program_gets() {
        let line = |args: &[&str]| system::line(Path::new("C:\\a b\\x.exe"), &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        assert_eq!(line(&["a", "b c", "", "d\"e", "f\\", "g h\\", "i\\\"j"]), r#""C:\a b\x.exe" a "b c" "" "d\"e" f\ "g h\\" "i\\\"j""#);
        assert_eq!(system::line(Path::new("cmd.exe"), &["/c".into(), "\"echo \"a\"\"".into()]), r#""cmd.exe" /c "echo "a"""#);
    }

    /// Its own child goes on after it, and ends with everything else.
    #[test]
    fn ends_everything_it_started() {
        let folder = std::env::temp_dir().display().to_string();
        let shell = Path::new(&std::env::var("SystemRoot").unwrap()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let command = "Start-Process ping -ArgumentList '-n','60','127.0.0.1' -NoNewWindow; Write-Output \"it is `\"on`\" its way\"; exit 3";
        let mut beside = Beside::start(&shell, &["-NoProfile".into(), "-Command".into(), command.into()], &folder, None).unwrap();
        until("the first to end", || beside.ended().is_some());
        assert_eq!(beside.ended(), Some(Some(3)));
        until("its words", || beside.output().contains("it is \"on\" its way"));
        let left = beside.processes();
        assert!(!left.is_empty(), "ping goes on");
        let runs = |id: u32| String::from_utf8_lossy(&std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {id}"), "/NH"]).output().unwrap().stdout).to_lowercase().contains("ping");
        assert!(left.iter().any(|id| runs(*id)));
        drop(beside);
        until("ping to end", || !left.iter().any(|id| runs(*id)));
    }
}
