//! Small Win32 helpers shared by the Windows pieces (from noxx-switcher's app-shell `win/mod.rs`).

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE};

/// NUL-terminated UTF-16.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn last_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

pub fn win32_error(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

pub fn hwnd(raw: isize) -> HWND {
    raw as *mut core::ffi::c_void as HWND
}

/// Owned kernel handle; closed on drop. `Send` because kernel handles are process-wide.
pub struct OwnedHandle(pub HANDLE);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub fn new(h: HANDLE) -> io::Result<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE { Err(last_error()) } else { Ok(Self(h)) }
    }
    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// The app icon (resource 1, embedded by build.rs) at `size` px, or the small-icon size.
pub fn app_icon(size: Option<i32>) -> Option<isize> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXSMICON, SM_CYSMICON,
    };
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let (w, h) = match size {
            Some(s) => (s, s),
            None => (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)),
        };
        // MAKEINTRESOURCE(1)
        let icon = LoadImageW(inst, std::ptr::without_provenance::<u16>(1), IMAGE_ICON, w, h, LR_DEFAULTCOLOR);
        (!icon.is_null()).then_some(icon as isize)
    }
}
