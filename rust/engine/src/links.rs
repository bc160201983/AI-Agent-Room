//! Lets a task's copy of a project use the packages the project has installed, without installing them again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Marks a folder whose entries are links, so only those are ever removed.
const LINKED: &str = ".agent-room-links";

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|about| about.file_type().is_symlink())
}

pub(crate) fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The whole folder is one link, or it holds links that `link_packages` made.
pub(crate) fn is_linked(folder: &Path) -> bool {
    is_link(folder) || is_there(&folder.join(LINKED))
}

/// The entries of a packages folder: `name`, or `@scope/name`.
fn entries(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for entry in fs::read_dir(folder)? {
        let name = PathBuf::from(entry?.file_name());
        if name.to_string_lossy().starts_with('@') && !is_link(&folder.join(&name)) {
            for inner in fs::read_dir(folder.join(&name))? {
                all.push(name.join(inner?.file_name()));
            }
        } else {
            all.push(name);
        }
    }
    Ok(all)
}

/// Links the installed packages at `real` into a copy, at `at`. In a workspace, some entries are links to the project's
/// own packages. Those must lead to the copy's versions, or a check there would test the original code.
pub(crate) fn link_packages(real: &Path, at: &Path, real_top: &Path, copy_top: &Path) -> io::Result<()> {
    let names = if real.file_name().is_some_and(|name| name == "node_modules") { entries(real)? } else { vec![] };
    let (top, installed) = (real_top.canonicalize()?, real.canonicalize()?);
    let own = |name: &Path| {
        let entry = real.join(name);
        let target = Some(&entry).filter(|e| is_link(e))?.canonicalize().ok()?;
        if target.starts_with(&installed) { None } else { Some(copy_top.join(target.strip_prefix(&top).ok()?)) }
    };
    let targets: Vec<(PathBuf, Option<PathBuf>)> = names.into_iter().map(|name| { let own = own(&name); (name, own) }).collect();
    if targets.iter().all(|(_, own)| own.is_none()) {
        return link(real, at);
    }
    fs::create_dir(at)?;
    fs::write(at.join(LINKED), "")?;
    for (name, own) in targets {
        let target = own.unwrap_or_else(|| real.join(&name));
        // The few files in there are the installer's own notes. Nothing loads them.
        if target.is_dir() {
            let place = at.join(&name);
            fs::create_dir_all(place.parent().unwrap_or(at))?;
            link(&target, &place)?;
        }
    }
    Ok(())
}

/// Removes what `link_packages` made. False when a link could not be removed.
pub(crate) fn unlink_packages(at: &Path) -> bool {
    let remove = |link: &Path| {
        let _ = if cfg!(windows) { fs::remove_dir(link) } else { fs::remove_file(link) };
        !is_there(link)
    };
    if is_link(at) {
        return remove(at);
    }
    if !is_there(&at.join(LINKED)) {
        return true;
    }
    let Ok(names) = entries(at) else { return false };
    names.iter().map(|name| at.join(name)).filter(|entry| is_link(entry)).fold(true, |gone, entry| remove(&entry) && gone)
}

#[cfg(unix)]
pub(crate) fn link(real: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(real, at)
}

/// A junction, which needs no special rights.
#[cfg(windows)]
pub(crate) fn link(real: &Path, at: &Path) -> io::Result<()> {
    fs::create_dir(at)?;
    let made = join_folders(real, at);
    if made.is_err() {
        let _ = fs::remove_dir(at);
    }
    made
}

#[cfg(windows)]
fn join_folders(real: &Path, at: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::GENERIC_WRITE;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT};
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
    const MOUNT_POINT: u32 = 0xA000_0003;

    let full = std::path::absolute(real)?;
    let shown: Vec<u16> = full.as_os_str().encode_wide().collect();
    let plain = shown.strip_prefix(&[92, 92, 63, 92][..]).unwrap_or(&shown);
    let target: Vec<u16> = "\\??\\".encode_utf16().chain(plain.iter().copied()).collect();
    // The layout Windows calls REPARSE_DATA_BUFFER: the kind, the sizes, where both names are, and then the names.
    let (target_size, shown_size) = (target.len() * 2, plain.len() * 2);
    let size = |n: usize| u16::try_from(n).map(u16::to_le_bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidFilename));
    let mut data = MOUNT_POINT.to_le_bytes().to_vec();
    for part in [8 + target_size + 2 + shown_size + 2, 0, 0, target_size, target_size + 2, shown_size] {
        data.extend(size(part)?);
    }
    data.extend(target.iter().copied().chain([0]).chain(plain.iter().copied()).chain([0]).flat_map(u16::to_le_bytes));
    let folder = fs::OpenOptions::new().access_mode(GENERIC_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(at)?;
    let mut written = 0;
    // SAFETY: the handle is open while `folder` lives, and the pointer and size describe `data`, which outlives the call.
    let done = unsafe {
        DeviceIoControl(folder.as_raw_handle() as _, FSCTL_SET_REPARSE_POINT, data.as_ptr().cast(), data.len() as u32, std::ptr::null_mut(), 0, &mut written, std::ptr::null_mut())
    };
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_uses_its_own_packages_and_the_real_ones_stay() {
        let dir = tempfile::Builder::new().prefix("50% é ").tempdir().unwrap();
        let (root, copy) = (dir.path().join("project"), dir.path().join("copy"));
        for (top, word) in [(&root, "original"), (&copy, "changed")] {
            for package in ["lib", "tools"] {
                fs::create_dir_all(top.join("packages").join(package)).unwrap();
                fs::write(top.join("packages").join(package).join("index.js"), word).unwrap();
            }
        }
        let installed = root.join("node_modules");
        for name in ["dep", "@other/thing", "@my", ".bin"] {
            fs::create_dir_all(installed.join(name)).unwrap();
        }
        fs::write(installed.join("dep/index.js"), "dep").unwrap();
        link(&root.join("packages/lib"), &installed.join("lib")).unwrap();
        link(&root.join("packages/tools"), &installed.join("@my/tools")).unwrap();

        let linked = copy.join("node_modules");
        link_packages(&installed, &linked, &root, &copy).unwrap();
        let read = |path: &str| fs::read_to_string(linked.join(path)).unwrap();
        assert_eq!([read("lib/index.js"), read("@my/tools/index.js"), read("dep/index.js")], ["changed", "changed", "dep"]);
        assert!(linked.join("@other/thing").is_dir() && is_linked(&linked));
        assert!(unlink_packages(&linked));
        fs::remove_dir_all(&linked).unwrap();
        assert_eq!(fs::read_to_string(installed.join("lib/index.js")).unwrap(), "original");
        assert!(installed.join("dep/index.js").exists() && copy.join("packages/lib/index.js").exists());

        // Without packages of its own the whole folder is one link.
        fs::create_dir_all(root.join("app/node_modules/x")).unwrap();
        let whole = copy.join("whole");
        link_packages(&root.join("app/node_modules"), &whole, &root, &copy).unwrap();
        assert!(is_link(&whole) && whole.join("x").is_dir() && unlink_packages(&whole) && !is_there(&whole));
        assert!(root.join("app/node_modules/x").is_dir() && unlink_packages(&whole));
    }
}
