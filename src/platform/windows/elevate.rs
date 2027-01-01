//! Run only the requested registry update in a short-lived elevated process.
use crate::model::{Action, ApplyResult};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_sys::core::w;

pub(super) fn run(action: Action) -> io::Result<ApplyResult> {
    let exe = std::env::current_exe()?;
    if !exe.is_absolute() {
        return Err(io::Error::other(
            "expected an absolute Capswap executable path",
        ));
    }
    let path: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    // Both strings come from fixed constants, never from caller-supplied arguments.
    let parameters: Vec<_> = format!("{} {}", super::HELPER, action.verb())
        .encode_utf16()
        .chain([0])
        .collect();
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: path.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };

    // SAFETY: The reserved pointer is null. The shell may use COM on this thread.
    let flags = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
    let hr = unsafe { CoInitializeEx(ptr::null(), flags as u32) };
    if hr < 0 {
        return Err(io::Error::other(format!(
            "cannot initialize COM (0x{hr:08x})"
        )));
    }
    // SAFETY: The request owns no borrowed data beyond this synchronous call.
    // All string pointers are null-terminated and remain valid throughout.
    let launched = unsafe { ShellExecuteExW(&mut request) };
    let error = (launched == 0).then(io::Error::last_os_error);
    // SAFETY: Balance both S_OK and S_FALSE on the same thread before waiting.
    unsafe { CoUninitialize() };
    if let Some(error) = error {
        if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "UAC cancelled",
            ));
        }
        return Err(error);
    }
    if request.hProcess.is_null() {
        return Err(io::Error::other(
            "cannot verify the elevated Capswap process",
        ));
    }

    // SAFETY: SEE_MASK_NOCLOSEPROCESS transfers ownership of a process handle.
    let child = unsafe { OwnedHandle::from_raw_handle(request.hProcess) };
    let mut code = 0;
    // SAFETY: The handle stays open for both calls and code is writable.
    if unsafe { WaitForSingleObject(child.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0
        || unsafe { GetExitCodeProcess(child.as_raw_handle(), &mut code) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    super::helper_result(code)
}
