//! Takes pictures of programs and web pages, so that an agent, a reviewer and the user can see what was made. Only windows
//! of the program that is started here are pictured, never the screen or another program.

use crate::attachments::MAX_IMAGE;
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::Cancel;
use agent_room_agents::beside::Beside;
use agent_room_agents::find::on_path;
use agent_room_agents::process::{self, Heard, Input, Limits, Start};
use image::codecs::png::{CompressionType, FilterType as Rows, PngEncoder};
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, ImageEncoder as _, Rgb, RgbImage};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

/// How long a program may take until its window shows, or its server answers.
const APPEARS: Duration = Duration::from_secs(180);
const LOOK: Duration = Duration::from_millis(100);
/// Larger pictures are made smaller. Agents see no more than this.
const LONGEST: u32 = 1600;
/// Below this share of a picture, a difference is noise, such as a blinking cursor.
const STILL: f64 = 0.002;

pub struct Wanted {
    /// How long to wait once the window or the page is there.
    pub seconds: f64,
    /// Pictures of a program, one after another.
    pub count: usize,
    /// The size of a web page.
    pub size: (u32, u32),
    /// The program needs the user's own screen, such as a game that fills it.
    pub on_screen: bool,
}

pub struct Shot {
    pub png: Vec<u8>,
    /// What the picture shows in words, such as its size and whether something moved.
    pub words: String,
    /// It shows one colour and nothing else.
    pub empty: bool,
    /// Several pictures were taken, and they are all the same.
    pub still: bool,
}

/// What the program wrote, and its picture or why there is none.
pub struct Seen {
    pub output: String,
    pub shot: Result<Shot, String>,
}

/// Whether a picture has one colour and next to nothing else. Its edges and the corner where a window is made larger don't
/// count, and neither does a blinking cursor.
fn is_empty(picture: &RgbImage) -> bool {
    const EDGE: u32 = 3;
    const CORNER: u32 = 28;
    let (width, height) = picture.dimensions();
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    let mut all = 0;
    for (x, y, pixel) in picture.enumerate_pixels() {
        let edge = x < EDGE || y < EDGE || x + EDGE >= width || y + EDGE >= height;
        if edge || (x + CORNER >= width && y + CORNER >= height) {
            continue;
        }
        all += 1;
        // Colours that nobody can tell apart count as one.
        *counts.entry(pixel.0.map(|v| v / 8)).or_default() += 1;
    }
    let most = counts.values().max().copied().unwrap_or(0);
    (all - most) as f64 <= all as f64 * 0.0002
}

/// The share of two pictures that differs. Pictures of different sizes differ altogether.
fn difference(a: &RgbImage, b: &RgbImage) -> f64 {
    if a.dimensions() != b.dimensions() {
        return 1.0;
    }
    let differs = a.pixels().zip(b.pixels()).filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 16)).count();
    differs as f64 / (a.width() as f64 * a.height() as f64).max(1.0)
}

fn fitted(picture: RgbImage, longest: u32) -> RgbImage {
    let (width, height) = picture.dimensions();
    let long = width.max(height);
    if long <= longest {
        return picture;
    }
    let to = |side: u32| (u64::from(side) * u64::from(longest) / u64::from(long)).max(1) as u32;
    imageops::resize(&picture, to(width), to(height), FilterType::Triangle)
}

/// A small copy for lists. Only a PNG can be made smaller here.
pub fn small(png: &[u8]) -> Option<Vec<u8>> {
    let picture = image::load_from_memory(png).ok()?.to_rgb8();
    packed(fitted(picture, 560)).ok()
}

/// Puts pictures beside each other, in the order they were taken.
fn in_a_row(pictures: Vec<RgbImage>) -> RgbImage {
    const GAP: u32 = 12;
    let count = pictures.len() as u32;
    if count == 1 {
        return pictures.into_iter().map(|picture| fitted(picture, LONGEST)).next().unwrap_or_default();
    }
    let parts: Vec<RgbImage> = pictures.into_iter().map(|picture| fitted(picture, if count == 2 { 1000 } else { 800 })).collect();
    let width = parts.iter().map(|p| p.width()).sum::<u32>() + GAP * (count - 1);
    let height = parts.iter().map(|p| p.height()).max().unwrap_or(1);
    let mut whole = RgbImage::from_pixel(width, height, Rgb([128, 128, 128]));
    let mut at = 0;
    for part in &parts {
        imageops::replace(&mut whole, part, at, 0);
        at += i64::from(part.width() + GAP);
    }
    whole
}

/// As a PNG that is small enough to send.
fn packed(mut picture: RgbImage) -> Outcome<Vec<u8>> {
    loop {
        let mut png = Vec::new();
        let (width, height) = picture.dimensions();
        if let Err(error) = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, Rows::Adaptive).write_image(&picture, width, height, ExtendedColorType::Rgb8) {
            return fail(format!("The picture could not be saved: {error}"));
        }
        if png.len() <= MAX_IMAGE || width.max(height) < 200 {
            return Ok(png);
        }
        picture = fitted(picture, width.max(height) * 7 / 10);
    }
}

/// Waits, and fails when the user stops it.
fn pause(cancel: &Cancel, time: Duration) -> Outcome<()> {
    if cancel.sleep(time) { Ok(()) } else { Err(Trouble::Stopped) }
}

/// Starts a program, takes pictures of its window and ends it with everything it started.
pub fn of_program(command: &str, folder: &str, wanted: &Wanted, cancel: &Cancel) -> Outcome<Seen> {
    if !cfg!(windows) {
        return fail("Pictures of a program’s window work on Windows only for now. Save a picture with the program itself or with another tool, and give it with file.");
    }
    let (program, args) = crate::terminal::shell(command);
    // Windows that open elsewhere never cover what the user is doing or take the keyboard.
    let away = if wanted.on_screen { None } else { window::away() };
    let mut running = Beside::start(&program, &args, folder, away)?;
    let started = Instant::now();
    let shot = loop {
        pause(cancel, LOOK)?;
        if window::of(&running.processes(), away.is_some()).is_some() {
            break pictures(&running, wanted, away.is_some(), cancel)?;
        }
        if let Some(code) = running.ended().filter(|_| running.processes().is_empty()) {
            break Err(format!("The program ended before it showed a window{}.", code.map(|code| format!(" (exit code {code})")).unwrap_or_default()));
        }
        if started.elapsed() > APPEARS {
            break Err(format!("No window showed within {} seconds. The program was ended. If it builds first, build it with run_command and start only the finished program here.", APPEARS.as_secs()));
        }
    };
    let output = running.output();
    Ok(Seen { output, shot })
}

fn pictures(running: &Beside, wanted: &Wanted, away: bool, cancel: &Cancel) -> Outcome<Result<Shot, String>> {
    pause(cancel, Duration::from_secs_f64(wanted.seconds))?;
    let mut taken: Vec<window::Taken> = Vec::new();
    // One more picture soon after the last one is only compared. Something that goes round every few seconds could be at
    // the same place in all the others.
    let extra = usize::from(wanted.count > 1);
    for n in 0..wanted.count + extra {
        if n > 0 {
            pause(cancel, Duration::from_millis(if n == wanted.count { 400 } else { 1900 }))?;
        }
        // The window may be another one by now, such as after a start screen.
        let Some(found) = window::of(&running.processes(), away) else {
            return Ok(Err(if n == 0 { "Its window closed again before the picture was taken.".into() } else { format!("Its window closed after {n} {}.", if n == 1 { "picture" } else { "pictures" }) }));
        };
        match window::picture(found, away) {
            Ok(picture) => taken.push(picture),
            Err(why) => return Ok(Err(why)),
        }
    }
    let empty = taken.iter().all(|one| is_empty(&one.inside));
    let (width, height) = taken[0].whole.dimensions();
    let mut words = format!("{width} × {height}");
    let moved = taken.windows(2).map(|pair| difference(&pair[0].inside, &pair[1].inside)).fold(None, |most: Option<f64>, now| Some(most.map_or(now, |most| most.max(now))));
    let still = moved.is_some_and(|share| share < STILL);
    if let Some(moved) = moved {
        words += &if still { " · nothing moved".to_owned() } else { format!(" · {} of it changed", percent(moved)) };
    }
    taken.truncate(wanted.count);
    if empty {
        words += " · one colour only";
    }
    Ok(Ok(Shot { png: packed(in_a_row(taken.into_iter().map(|one| one.whole).collect()))?, words, empty, still }))
}

fn percent(share: f64) -> String {
    if share < 0.01 { "less than 1%".into() } else { format!("{:.0}%", share * 100.0) }
}

/// The address and port of a page on this computer, or nothing when it is on another one.
fn local(page: &str) -> Option<(String, u16)> {
    let (scheme, rest) = page.split_once("://")?;
    let port = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let host = rest.split(['/', '?', '#', '\\']).next()?.to_ascii_lowercase();
    if host.contains('@') || page.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (name, port) = match host.strip_prefix("[::1]") {
        Some("") => ("::1", port),
        Some(rest) => ("::1", rest.strip_prefix(':')?.parse().ok()?),
        None => match host.split_once(':') {
            Some((name, port)) => (name, port.parse().ok()?),
            None => (host.as_str(), port),
        },
    };
    let here = matches!(name, "localhost" | "::1") || name.ends_with(".localhost") || name.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    here.then(|| (name.to_owned(), port))
}

/// Whether this is a page of a server on this computer.
pub fn is_local(page: &str) -> bool {
    local(page).is_some()
}

fn answers((host, port): &(String, u16)) -> bool {
    let host = if host.ends_with("localhost") { "localhost" } else { host };
    (host, *port).to_socket_addrs().is_ok_and(|mut all| all.any(|at| TcpStream::connect_timeout(&at, Duration::from_millis(500)).is_ok()))
}

/// Takes a picture of a page of a server on this computer. With a command, it starts the server for it and ends it again.
pub fn of_server(page: &str, command: Option<&str>, folder: &str, wanted: &Wanted, cancel: &Cancel) -> Outcome<Seen> {
    let Some(at) = local(page) else {
        return fail("Only pages on this computer can be pictured, such as http://localhost:3000 or an HTML file of the project.");
    };
    // Copies of one project use the same port. Two servers at once would be in each other's way, or one task would get a
    // picture of the other's page.
    static ONE_SERVER: Mutex<()> = Mutex::new(());
    let _turn = loop {
        match ONE_SERVER.try_lock() {
            Err(TryLockError::WouldBlock) => pause(cancel, LOOK * 2)?,
            Err(TryLockError::Poisoned(turn)) => break turn.into_inner(),
            Ok(turn) => break turn,
        }
    };
    let mut running = match command {
        Some(_) if answers(&at) => return fail(format!("Something else already answers at port {}. Leave command out if that is the right server. Otherwise end it or use another port.", at.1)),
        Some(command) => {
            let (program, args) = crate::terminal::shell(command);
            Some(Beside::start(&program, &args, folder, window::away())?)
        }
        None => None,
    };
    let started = Instant::now();
    while !answers(&at) {
        let Some(server) = &mut running else {
            return fail(format!("Nothing answers at {page}. Start the server, or give the command that starts it."));
        };
        let why = if let Some(code) = server.ended().filter(|_| server.processes().is_empty()) {
            format!("The server ended before it answered{}.", code.map(|code| format!(" (exit code {code})")).unwrap_or_default())
        } else if started.elapsed() > APPEARS {
            format!("Nothing answered at {page} within {} seconds.", APPEARS.as_secs())
        } else {
            pause(cancel, LOOK * 2)?;
            continue;
        };
        return Ok(Seen { output: server.output(), shot: Err(why) });
    }
    let shot = of_page(page, wanted, cancel)?;
    Ok(Seen { output: running.map(|server| server.output()).unwrap_or_default(), shot })
}

/// Takes a picture of an HTML file.
pub fn of_file(file: &Path, wanted: &Wanted, cancel: &Cancel) -> Outcome<Seen> {
    let mut address = String::from("file:///");
    for byte in file.display().to_string().trim_start_matches('/').bytes() {
        match byte {
            b'\\' => address.push('/'),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'-' | b'_' | b'~' => address.push(char::from(byte)),
            _ => address += &format!("%{byte:02X}"),
        }
    }
    Ok(Seen { output: String::new(), shot: of_page(&address, wanted, cancel)? })
}

/// A browser that is installed and can take pictures without a window.
fn browser() -> Option<PathBuf> {
    let known: Vec<PathBuf> = if cfg!(windows) {
        let programs = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"];
        let paths = [r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe", r"Chromium\Application\chrome.exe"];
        paths.iter().flat_map(|path| programs.iter().filter_map(move |place| Some(PathBuf::from(std::env::var_os(place)?).join(path)))).collect()
    } else {
        ["Google Chrome", "Microsoft Edge", "Chromium"].iter().map(|name| PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}"))).collect()
    };
    known.into_iter().find(|path| path.is_file()).or_else(|| ["google-chrome", "chromium", "chromium-browser", "microsoft-edge"].iter().find_map(|name| on_path(name)))
}

/// The browser gets a folder of its own, so it knows nothing of the user: no sign-ins, history or extensions.
fn of_page(address: &str, wanted: &Wanted, cancel: &Cancel) -> Outcome<Result<Shot, String>> {
    let Some(browser) = browser() else {
        return Ok(Err("No browser was found that can take the picture. Google Chrome, Microsoft Edge or Chromium has to be installed.".into()));
    };
    let place = std::env::temp_dir().join(format!("agent-room-page-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&place)?;
    let file = place.join("page.png");
    let args: Vec<String> = [
        "--headless=new".to_owned(),
        "--disable-gpu".into(),
        "--hide-scrollbars".into(),
        "--mute-audio".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-extensions".into(),
        "--disable-sync".into(),
        format!("--user-data-dir={}", place.join("profile").display()),
        format!("--window-size={},{}", wanted.size.0, wanted.size.1),
        // Lets the page's own timers run this far, without waiting for it here.
        format!("--virtual-time-budget={}", (wanted.seconds * 1000.0) as u64),
        format!("--screenshot={}", file.display()),
        address.to_owned(),
    ].into();
    let start = Start { program: &browser, args: &args, cwd: place.to_str(), input: vec![], more_input: false, env: &[], errors: None };
    let limit = Duration::from_secs(60);
    let ended = process::run(start, &Limits { total: limit, silent: limit, linger: limit }, cancel, |_| Heard { answered: false, then: Input::Keep });
    let picture = std::fs::read(&file).ok().and_then(|bytes| image::load_from_memory(&bytes).ok()).map(|picture| picture.to_rgb8());
    // The browser may still hold its folder for a moment.
    for _ in 0..10 {
        if std::fs::remove_dir_all(&place).is_ok() || !place.exists() {
            break;
        }
        std::thread::sleep(LOOK);
    }
    if cancel.is_set() {
        return Err(Trouble::Stopped);
    }
    let Some(picture) = picture else {
        return Ok(Err(match ended {
            Ok(ended) if ended.timed_out => "The page did not finish loading within a minute.".into(),
            Ok(_) => "The browser took no picture of the page.".into(),
            Err(error) => format!("The browser could not be started: {error}"),
        }));
    };
    let (width, height) = picture.dimensions();
    let empty = is_empty(&picture);
    let words = format!("{width} × {height}{}", if empty { " · one colour only" } else { "" });
    Ok(Ok(Shot { png: packed(fitted(picture, LONGEST))?, words, empty, still: false }))
}

#[cfg(windows)]
mod window {
    use super::*;
    use std::sync::{OnceLock, mpsc};
    use windows_sys::Win32::Foundation::{GENERIC_ALL, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, SelectObject};
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, EnumDesktopWindows, HDESK, SetThreadDesktop};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const AWAY: &str = "agent-room-pictures";

    /// A second Windows desktop, made once. Windows draws there as usual, but nobody sees it.
    fn desktop() -> Option<HDESK> {
        static MADE: OnceLock<usize> = OnceLock::new();
        let made = *MADE.get_or_init(|| {
            let name: Vec<u16> = AWAY.encode_utf16().chain([0]).collect();
            // SAFETY: the name ends with a zero and outlives the call. The desktop stays open as long as the app.
            unsafe { CreateDesktopW(name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, GENERIC_ALL, std::ptr::null()) as usize }
        });
        (made != 0).then_some(made as HDESK)
    }

    /// Its name for a program that is started, when there is one.
    pub fn away() -> Option<&'static str> {
        desktop().map(|_| AWAY)
    }

    /// A window, named by its number so that another thread can use it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Found(usize);

    pub struct Taken {
        /// The window with its frame.
        pub whole: RgbImage,
        /// What the program itself draws.
        pub inside: RgbImage,
    }

    struct Search<'a> {
        processes: &'a [u32],
        /// Windows of a program come before the ones of a console, and then the largest first.
        best: Option<((bool, i64), HWND)>,
    }

    unsafe extern "system" fn look(hwnd: HWND, search: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `of` passes a search that outlives the call, and Windows calls this only during it.
        let search = unsafe { &mut *(search as *mut Search) };
        let (mut process, mut cloaked, mut place) = (0, 0_u32, RECT::default());
        // SAFETY: Windows checks the handle, and every pointer is to a local of the right size.
        let shows = unsafe {
            GetWindowThreadProcessId(hwnd, &mut process);
            search.processes.contains(&process)
                && IsWindowVisible(hwnd) != 0
                && (DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) != 0 || cloaked == 0)
                && (IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut place) != 0)
        };
        if !shows {
            return 1;
        }
        // SAFETY: Windows checks the handle.
        let small = unsafe { IsIconic(hwnd) } != 0;
        let (width, height) = (i64::from(place.right - place.left), i64::from(place.bottom - place.top));
        // Helpers such as a tray icon have tiny windows. One that is only made small is brought back later.
        if small || (width >= 64 && height >= 64) {
            let mut name = [0_u16; 64];
            // SAFETY: the buffer and its length belong together.
            let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
            let rank = (String::from_utf16_lossy(&name[..length]) != "ConsoleWindowClass", width * height);
            if search.best.is_none_or(|(best, _)| rank > best) {
                search.best = Some((rank, hwnd));
            }
        }
        1
    }

    /// The main window of these processes.
    pub fn of(processes: &[u32], away: bool) -> Option<Found> {
        let mut search = Search { processes, best: None };
        let about = (&raw mut search) as LPARAM;
        // SAFETY: the search outlives the call, and the desktop stays open.
        match desktop().filter(|_| away) {
            Some(desktop) => unsafe { EnumDesktopWindows(desktop, Some(look), about) },
            None => unsafe { EnumWindows(Some(look), about) },
        };
        search.best.map(|(_, hwnd)| Found(hwnd as usize))
    }

    /// Asks a window to draw itself. A program that doesn't answer would hold this up for ever, so it has ten seconds.
    pub fn picture(found: Found, away: bool) -> Result<Taken, String> {
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            if let Some(desktop) = desktop().filter(|_| away) {
                // SAFETY: this thread is new and has no windows of its own.
                unsafe { SetThreadDesktop(desktop) };
            }
            let _ = tell.send(draw(found.0 as HWND));
        });
        told.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Err("Its window doesn’t answer, so no picture could be taken.".into()))
    }

    fn draw(hwnd: HWND) -> Result<Taken, String> {
        // SAFETY: only this thread is changed. Sizes are real pixels from here on.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // SAFETY: Windows checks the handle.
        if unsafe { IsHungAppWindow(hwnd) } != 0 {
            return Err("Its window doesn’t answer, so no picture could be taken.".into());
        }
        // SAFETY: as above. The window comes back without taking the keyboard from the user.
        if unsafe { IsIconic(hwnd) } != 0 {
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            std::thread::sleep(Duration::from_millis(500));
        }
        let (mut place, mut frame, mut client, mut corner) = (RECT::default(), RECT::default(), RECT::default(), POINT::default());
        // SAFETY: every pointer is to a local of the right type.
        let known = unsafe { GetWindowRect(hwnd, &mut place) != 0 && GetClientRect(hwnd, &mut client) != 0 && ClientToScreen(hwnd, &mut corner) != 0 };
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        if !known || !(1..=16_384).contains(&width) || !(1..=16_384).contains(&height) {
            return Err("Its window closed before the picture was taken.".into());
        }
        // SAFETY: as above, with the size of the rectangle.
        if unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut frame).cast(), size_of::<RECT>() as u32) } != 0 {
            frame = place;
        }
        // A colour that no window uses shows which part was not drawn.
        const UNTOUCHED: [u8; 4] = [0xfd, 0x01, 0xfe, 0x5a];
        let about = BITMAPINFO {
            // A negative height puts the first row at the top.
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let count = width as usize * height as usize * 4;
        let mut bits = std::ptr::null_mut();
        // SAFETY: everything made here is checked before use and freed once. `bits` holds `count` bytes while the bitmap lives.
        let pixels = unsafe {
            let screen = CreateCompatibleDC(std::ptr::null_mut());
            let bitmap = CreateDIBSection(screen, &about, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if screen.is_null() || bitmap.is_null() || bits.is_null() {
                DeleteDC(screen);
                return Err("Windows could not make the picture.".into());
            }
            let before = SelectObject(screen, bitmap);
            std::slice::from_raw_parts_mut(bits.cast::<u8>(), count).as_chunks_mut::<4>().0.fill(UNTOUCHED);
            let drawn = PrintWindow(hwnd, screen, PW_RENDERFULLCONTENT);
            GdiFlush();
            let pixels = (drawn != 0).then(|| std::slice::from_raw_parts(bits.cast::<u8>(), count).to_vec());
            SelectObject(screen, before);
            DeleteObject(bitmap);
            DeleteDC(screen);
            pixels
        };
        let Some(pixels) = pixels else { return Err("Its window could not be drawn.".into()) };
        let (width, height) = (width as usize, height as usize);
        let touched = |x: usize, y: usize| pixels[(y * width + x) * 4..][..4] != UNTOUCHED;
        // An older program draws itself smaller than Windows shows it.
        let wide = (0..width).rev().find(|x| (0..height).step_by(7).any(|y| touched(*x, y))).map_or(0, |x| x + 1);
        let high = (0..height).rev().find(|y| (0..width).step_by(7).any(|x| touched(x, *y))).map_or(0, |y| y + 1);
        if wide == 0 || high == 0 {
            return Err("Its window drew nothing.".into());
        }
        let scale = if wide + 2 < width { wide as f64 / width as f64 } else { 1.0 };
        let part = |from: (i32, i32), to: (i32, i32)| {
            let at = |side: i32| (f64::from(side) * scale).round().max(0.0) as usize;
            let (x, y) = (at(from.0 - place.left).min(wide - 1), at(from.1 - place.top).min(high - 1));
            let (right, bottom) = (at(to.0 - place.left).clamp(x + 1, wide), at(to.1 - place.top).clamp(y + 1, high));
            RgbImage::from_fn((right - x) as u32, (bottom - y) as u32, |column, row| {
                let at = ((y + row as usize) * width + x + column as usize) * 4;
                Rgb([pixels[at + 2], pixels[at + 1], pixels[at]])
            })
        };
        Ok(Taken { whole: part((frame.left, frame.top), (frame.right, frame.bottom)), inside: part((corner.x, corner.y), (corner.x + client.right, corner.y + client.bottom)) })
    }
}

#[cfg(not(windows))]
mod window {
    use super::RgbImage;

    pub struct Taken {
        pub whole: RgbImage,
        pub inside: RgbImage,
    }

    pub fn away() -> Option<&'static str> {
        None
    }

    pub fn of(_: &[u32], _: bool) -> Option<()> {
        None
    }

    pub fn picture((): (), _: bool) -> Result<Taken, String> {
        Err("Pictures of a window work on Windows only.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_of_this_computer_are_pictured() {
        for (page, port) in [("http://localhost:3000/cart?x=1#y", 3000), ("https://127.0.0.1", 443), ("http://[::1]:8080/", 8080), ("HTTP://shop.localhost", 80), ("http://127.1.2.3:1/", 1)] {
            assert_eq!(local(page).map(|at| at.1), Some(port), "{page}");
        }
        for page in ["https://example.com", "http://localhost.example.com", "http://localhost@example.com/", "http://example.com/localhost", "file:///C:/a.html", "http://192.168.1.4:3000", "ftp://localhost", "localhost:3000", "http://localhost:99999", "http://localhost:3000 --x", "http://example.com\\@localhost"] {
            assert!(!is_local(page), "{page}");
        }
    }

    #[test]
    fn tells_an_empty_picture_and_one_that_moves() {
        let black = RgbImage::new(200, 100);
        let mut dot = black.clone();
        dot.put_pixel(3, 3, Rgb([255, 255, 255]));
        assert!(is_empty(&black) && is_empty(&dot), "a cursor is nothing");
        // The size of a short word in a small window.
        let mut word = RgbImage::from_pixel(400, 300, Rgb([250, 250, 250]));
        (0..150).for_each(|n| word.put_pixel(20 + n % 30, 20 + n / 30, Rgb([0, 0, 0])));
        assert!(!is_empty(&word));
        let mut half = black.clone();
        half.enumerate_pixels_mut().filter(|(x, ..)| *x < 100).for_each(|(_, _, p)| *p = Rgb([200, 0, 0]));
        assert!(!is_empty(&half));
        assert_eq!((difference(&black, &half), difference(&black, &black)), (0.5, 0.0));
        assert!(difference(&black, &dot) < STILL && difference(&black, &RgbImage::new(1, 1)) == 1.0);
    }

    #[test]
    fn makes_large_pictures_fit() {
        let sizes = |all: Vec<(u32, u32)>| in_a_row(all.into_iter().map(|(w, h)| RgbImage::new(w, h)).collect()).dimensions();
        assert_eq!((sizes(vec![(300, 200)]), sizes(vec![(3200, 1000)])), ((300, 200), (1600, 500)));
        assert_eq!((sizes(vec![(2000, 1000), (2000, 1000)]), sizes(vec![(100, 50), (100, 80), (100, 50)])), ((2012, 500), (324, 80)));
        // Noise doesn't get smaller by packing it.
        let mut seed = 1_u32;
        let noise = RgbImage::from_fn(1600, 1600, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Rgb([(seed >> 8) as u8, (seed >> 16) as u8, (seed >> 24) as u8])
        });
        let png = packed(noise).unwrap();
        assert!(png.len() <= MAX_IMAGE && image::load_from_memory(&png).unwrap().width() < 1600);
    }
}
