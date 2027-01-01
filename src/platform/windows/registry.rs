//! Keep the read, edit and verification on one transacted key. If Windows
//! cannot provide a transaction, fail without attempting a plain write.
use super::scancode::Edit;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{CommitTransaction, CreateTransaction};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, RegCloseKey,
    RegDeleteValueW, RegOpenKeyExW, RegOpenKeyTransactedW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::core::{PCWSTR, w};

const PATH: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\Keyboard Layout");
const VALUE: PCWSTR = w!("Scancode Map");
const EDIT_ACCESS: u32 = KEY_QUERY_VALUE | KEY_SET_VALUE;

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: Only successfully opened, owned key handles reach Drop.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn open(access: u32) -> io::Result<Self> {
        let mut key = null_mut();
        // SAFETY: PATH is terminated and key receives the opened handle.
        check(unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PATH, 0, access, &mut key) })?;
        Ok(Self(key))
    }

    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        // At most 3 * 255 distinct sources (plain, E0, E1) plus the header
        // and terminator fit our supported format. Never allocate an untrusted size.
        let mut bytes = [0u8; 4096];
        let mut len = bytes.len() as u32;
        let mut kind = 0;
        // SAFETY: The key is open, VALUE is terminated, and len bounds the buffer.
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                VALUE,
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            )
        };
        match status {
            ERROR_FILE_NOT_FOUND => Ok(None),
            ERROR_SUCCESS if kind == REG_BINARY => Ok(Some(bytes[..len as usize].to_vec())),
            ERROR_SUCCESS | ERROR_MORE_DATA => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported Scancode Map type or size",
            )),
            _ => Err(io::Error::from_raw_os_error(status as i32)),
        }
    }
}

pub(super) fn read() -> io::Result<Option<Vec<u8>>> {
    Key::open(KEY_QUERY_VALUE)?.read()
}

pub(super) fn can_write() -> io::Result<bool> {
    match Key::open(EDIT_ACCESS) {
        Ok(_) => Ok(true),
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => Ok(false),
        Err(e) => Err(e),
    }
}

// Close the key before the transaction. Dropping the last handle without
// committing rolls back the edit, including on any verification error.
struct Transaction {
    key: Key,
    transaction: OwnedHandle,
}

pub(super) fn begin() -> io::Result<impl Edit> {
    // SAFETY: All optional inputs are null or use the default flags.
    let handle = unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, null()) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateTransaction returned a new handle closed by CloseHandle.
    let transaction = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut key = null_mut();
    // SAFETY: The transaction outlives the key, PATH is terminated, key is writable.
    check(unsafe {
        RegOpenKeyTransactedW(
            HKEY_LOCAL_MACHINE,
            PATH,
            0,
            EDIT_ACCESS,
            &mut key,
            transaction.as_raw_handle(),
            null(),
        )
    })?;
    Ok(Transaction {
        key: Key(key),
        transaction,
    })
}

impl Edit for Transaction {
    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        self.key.read()
    }

    fn replace(&mut self, value: Option<&[u8]>) -> io::Result<()> {
        // SAFETY: The key is transacted and writable. The validated binary map
        // is bounded and borrowed only for the duration of RegSetValueExW.
        check(unsafe {
            match value {
                Some(bytes) => RegSetValueExW(
                    self.key.0,
                    VALUE,
                    0,
                    REG_BINARY,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                ),
                None => RegDeleteValueW(self.key.0, VALUE),
            }
        })
    }

    fn commit(self) -> io::Result<()> {
        // SAFETY: The handle is valid through completion of this call.
        if unsafe { CommitTransaction(self.transaction.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
