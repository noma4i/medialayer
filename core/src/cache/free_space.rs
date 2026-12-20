use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub trait FreeSpace: Send + Sync + 'static {
    fn free_bytes(&self, dir: &Path) -> Option<u64>;
}

pub struct SystemFreeSpace;

impl FreeSpace for SystemFreeSpace {
    #[allow(clippy::unnecessary_cast)]
    fn free_bytes(&self, dir: &Path) -> Option<u64> {
        let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        (stats.f_bavail as u64).checked_mul(stats.f_frsize as u64)
    }
}
