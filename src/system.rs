//! The few places where the program talks to Windows directly.

use std::path::Path;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, process::CommandExt};
    use std::process::Command;
    use windows_sys::Win32::UI::Shell::*;

    pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
        let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
        if from.len() >= 260 {
            return Err("its path is too long for the Recycle Bin".into());
        }
        from.extend([0, 0]); // The list of paths ends with two zeros.
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        // WANTNUKEWARNING: Windows asks first if an item is too big for the bin.
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as _;
        let code = unsafe { SHFileOperationW(&mut op) };
        if op.fAnyOperationsAborted != 0 {
            Err("you cancelled it".into())
        } else if code != 0 {
            Err("another program is using it, or Windows refused".into())
        } else if path.exists() {
            Err("Windows did not move it".into())
        } else {
            Ok(())
        }
    }

    /// (bytes, items) in the Recycle Bins of all drives.
    pub fn recycle_bin_size() -> Option<(u64, u64)> {
        let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
        let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
        (hr == 0).then_some((info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64))
    }

    pub fn empty_recycle_bin() -> bool {
        let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
        unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), flags) == 0 }
    }

    /// (free, total) bytes on the drive that holds `path`.
    pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let (mut free, mut total) = (0, 0);
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        (ok != 0).then_some((free, total))
    }

    /// (idle, total) processor time since Windows started.
    pub fn cpu_times() -> (u64, u64) {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        (n(idle), n(kernel) + n(user)) // Kernel time already includes idle time.
    }

    pub fn show_in_explorer(path: &Path) {
        let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }

    pub fn open(target: &str) {
        let _ = Command::new("explorer.exe").arg(target).spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn move_to_recycle_bin(_: &Path) -> Result<(), String> {
        Err("only available on Windows".into())
    }
    pub fn recycle_bin_size() -> Option<(u64, u64)> {
        None
    }
    pub fn empty_recycle_bin() -> bool {
        false
    }
    pub fn disk_space(_: &Path) -> Option<(u64, u64)> {
        None
    }
    pub fn cpu_times() -> (u64, u64) {
        (0, 0)
    }
    pub fn show_in_explorer(_: &Path) {}
    pub fn open(_: &str) {}
}

pub use imp::*;
