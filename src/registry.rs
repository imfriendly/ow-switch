use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND,
    ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_BINARY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_OPTION_NON_VOLATILE,
    REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent};

use crate::sha256;
use crate::winfs::{self, to_wide};

pub const WEB_TOKEN_SUBKEY: &str = r"Software\Blizzard Entertainment\Battle.net\Launch Options\Pro";
pub const WEB_TOKEN_VALUE: &str = "WEB_TOKEN";

pub const IDENTITY_SUBKEY: &str = r"Software\Blizzard Entertainment\Battle.net\Identity";
pub const IDENTITY_VALUE: &str = "Identity";

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "ow-switch";

const OW_UNINSTALL_SUBKEYS: [(HKEY, &str); 3] = [
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Overwatch",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Overwatch",
    ),
    (
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Overwatch",
    ),
];

const OW_COMMON_PATHS: [&str; 5] = [
    r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe",
    r"C:\Program Files\Overwatch\_retail_\Overwatch.exe",
    r"D:\Games\Overwatch\_retail_\Overwatch.exe",
    r"C:\Games\Overwatch\_retail_\Overwatch.exe",
    r"D:\Overwatch\_retail_\Overwatch.exe",
];

/// Auto-detect an existing `Overwatch.exe` install from Windows Uninstall registry keys
/// or common Battle.net install directories.
pub fn detect_overwatch_exe() -> Option<String> {
    for &(root, subkey) in &OW_UNINSTALL_SUBKEYS {
        if let Some(dir) = read_string_value(root, subkey, "InstallLocation") {
            let trimmed = dir.trim().trim_matches('"');
            if !trimmed.is_empty() {
                let retail = winfs::join_path(&winfs::join_path(trimmed, "_retail_"), "Overwatch.exe");
                if winfs::is_file(&retail) {
                    return Some(retail);
                }
                let direct = winfs::join_path(trimmed, "Overwatch.exe");
                if winfs::is_file(&direct) {
                    return Some(direct);
                }
            }
        }
    }
    for &path in &OW_COMMON_PATHS {
        if winfs::is_file(path) {
            return Some(String::from(path));
        }
    }
    None
}

fn read_string_value(root: HKEY, subkey_path: &str, value_name: &str) -> Option<String> {
    let sub_w = to_wide(subkey_path);
    let mut hkey: HKEY = null_mut();
    let status = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) };
    if status != ERROR_SUCCESS || hkey.is_null() {
        return None;
    }
    let _guard = RegKeyGuard(hkey);

    let val_w = to_wide(value_name);
    let mut vtype: u32 = 0;
    let mut len_bytes: u32 = 0;
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            null_mut(),
            &mut len_bytes,
        )
    };
    if st != ERROR_SUCCESS || vtype != REG_SZ || len_bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (len_bytes as usize).div_ceil(2)];
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            buf.as_mut_ptr() as *mut u8,
            &mut len_bytes,
        )
    };
    if st != ERROR_SUCCESS {
        return None;
    }
    Some(winfs::from_wide(&buf))
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

/// Check if `ow-switch` is registered to start minimized to the tray on Windows sign-in.
pub fn is_start_with_windows_enabled() -> bool {
    let sub_w = to_wide(RUN_SUBKEY);
    let mut hkey: HKEY = null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS || hkey.is_null() {
        return false;
    }
    let _guard = RegKeyGuard(hkey);

    let val_w = to_wide(RUN_VALUE_NAME);
    let mut vtype: u32 = 0;
    let mut len_bytes: u32 = 0;
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            null_mut(),
            &mut len_bytes,
        )
    };
    if st != ERROR_SUCCESS || vtype != REG_SZ || len_bytes < 2 {
        return false;
    }
    let mut buf = vec![0u16; (len_bytes as usize).div_ceil(2)];
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            buf.as_mut_ptr() as *mut u8,
            &mut len_bytes,
        )
    };
    if st != ERROR_SUCCESS {
        return false;
    }
    let s = winfs::from_wide(&buf);
    !s.trim().is_empty()
}

/// Enable or disable auto-starting `ow-switch --tray` on Windows sign-in via `HKCU\...\Run`.
pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = winfs::current_exe_path()?;
        let command = format!("\"{exe}\" --tray");
        let sub_w = to_wide(RUN_SUBKEY);
        let mut hkey: HKEY = null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut hkey,
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS || hkey.is_null() {
            return Err(format!(
                "Could not open Windows Run key: {}",
                friendly_win32_error(status)
            ));
        }
        let _guard = RegKeyGuard(hkey);

        let val_w = to_wide(RUN_VALUE_NAME);
        let cmd_w = to_wide(&command);
        let byte_len = (cmd_w.len() * 2) as u32;
        let status = unsafe {
            RegSetValueExW(
                hkey,
                val_w.as_ptr(),
                0,
                REG_SZ,
                cmd_w.as_ptr() as *const u8,
                byte_len,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Could not enable Start with Windows: {}",
                friendly_win32_error(status)
            ));
        }
        Ok(())
    } else {
        let _ = delete_value(RUN_SUBKEY, RUN_VALUE_NAME)?;
        Ok(())
    }
}

/// Raw binary registry payload. `Debug` intentionally redacts raw bytes
/// so token material is never printed or logged.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenBlob {
    bytes: Vec<u8>,
}

impl TokenBlob {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn sha256(&self) -> [u8; 32] {
        sha256::sha256(&self.bytes)
    }
}

impl fmt::Debug for TokenBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenBlob")
            .field("len", &self.bytes.len())
            .finish()
    }
}

/// Non-sensitive metadata derived from the currently live `WEB_TOKEN` registry value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveTokenInfo {
    pub sha256: [u8; 32],
    pub byte_len: usize,
}

impl LiveTokenInfo {
    pub fn short_hash(&self) -> String {
        sha256::short_hex(&self.sha256)
    }
}

/// Read the raw `WEB_TOKEN` `REG_BINARY` bytes from `HKCU`.
/// Returns `Ok(None)` if either the subkey or the value does not exist.
pub fn read_web_token() -> Result<Option<TokenBlob>, String> {
    read_binary_value(WEB_TOKEN_SUBKEY, WEB_TOKEN_VALUE)
}

/// Read only non-sensitive metadata (hash and byte length) for the live `WEB_TOKEN`.
pub fn inspect_live_web_token() -> Result<Option<LiveTokenInfo>, String> {
    let Some(blob) = read_web_token()? else {
        return Ok(None);
    };
    Ok(Some(LiveTokenInfo {
        sha256: blob.sha256(),
        byte_len: blob.len(),
    }))
}

/// Write raw `WEB_TOKEN` bytes as `REG_BINARY`, creating the subkey path if absent.
pub fn write_web_token(bytes: &[u8]) -> Result<(), String> {
    write_binary_value(WEB_TOKEN_SUBKEY, WEB_TOKEN_VALUE, bytes)
}

/// Delete `WEB_TOKEN` from the registry.
/// Returns `Ok(true)` if a value was deleted, or `Ok(false)` if it was already absent.
pub fn delete_web_token() -> Result<bool, String> {
    delete_value(WEB_TOKEN_SUBKEY, WEB_TOKEN_VALUE)
}

/// Read the optional `Identity` `REG_BINARY` bytes from `HKCU`.
pub fn read_identity() -> Result<Option<TokenBlob>, String> {
    read_binary_value(IDENTITY_SUBKEY, IDENTITY_VALUE)
}

/// Write the optional `Identity` bytes as `REG_BINARY`.
pub fn write_identity(bytes: &[u8]) -> Result<(), String> {
    write_binary_value(IDENTITY_SUBKEY, IDENTITY_VALUE, bytes)
}

/// Delete the optional `Identity` value from `HKCU`.
pub fn delete_identity() -> Result<bool, String> {
    delete_value(IDENTITY_SUBKEY, IDENTITY_VALUE)
}

fn read_binary_value(subkey_path: &str, value_name: &str) -> Result<Option<TokenBlob>, String> {
    let sub_w = to_wide(subkey_path);
    let mut hkey: HKEY = null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS || hkey.is_null() {
        return Err(format!(
            "Could not open HKCU\\{subkey_path}: {}",
            friendly_win32_error(status)
        ));
    }
    let _guard = RegKeyGuard(hkey);

    let val_w = to_wide(value_name);
    let mut vtype: u32 = 0;
    let mut len: u32 = 0;
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            null_mut(),
            &mut len,
        )
    };
    if st == ERROR_FILE_NOT_FOUND || st == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if st != ERROR_SUCCESS && st != ERROR_MORE_DATA {
        return Err(format!(
            "Could not read {value_name}: {}",
            friendly_win32_error(st)
        ));
    }
    if vtype != REG_BINARY {
        return Err(format!(
            "Registry value {value_name} has unexpected type {vtype} (expected REG_BINARY)"
        ));
    }

    let mut buf = vec![0u8; len as usize];
    let st = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null(),
            &mut vtype,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if st != ERROR_SUCCESS {
        return Err(format!(
            "Could not read {value_name}: {}",
            friendly_win32_error(st)
        ));
    }
    buf.truncate(len as usize);
    Ok(Some(TokenBlob::new(buf)))
}

fn write_binary_value(subkey_path: &str, value_name: &str, bytes: &[u8]) -> Result<(), String> {
    let sub_w = to_wide(subkey_path);
    let mut hkey: HKEY = null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        )
    };
    if status != ERROR_SUCCESS || hkey.is_null() {
        return Err(format!(
            "Could not open or create HKCU\\{subkey_path}: {}",
            friendly_win32_error(status)
        ));
    }
    let _guard = RegKeyGuard(hkey);

    let val_w = to_wide(value_name);
    let status = unsafe {
        RegSetValueExW(
            hkey,
            val_w.as_ptr(),
            0,
            REG_BINARY,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "Could not write {value_name}: {}",
            friendly_win32_error(status)
        ));
    }
    Ok(())
}

fn delete_value(subkey_path: &str, value_name: &str) -> Result<bool, String> {
    let sub_w = to_wide(subkey_path);
    let mut hkey: HKEY = null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(false);
    }
    if status != ERROR_SUCCESS || hkey.is_null() {
        return Err(format!(
            "Could not open HKCU\\{subkey_path}: {}",
            friendly_win32_error(status)
        ));
    }
    let _guard = RegKeyGuard(hkey);

    let val_w = to_wide(value_name);
    let status = unsafe { RegDeleteValueW(hkey, val_w.as_ptr()) };
    if status == ERROR_SUCCESS {
        Ok(true)
    } else if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        Ok(false)
    } else {
        Err(format!(
            "Could not delete {value_name}: {}",
            friendly_win32_error(status)
        ))
    }
}

fn friendly_win32_error(code: u32) -> String {
    match code {
        ERROR_ACCESS_DENIED => String::from("permission denied"),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => String::from("not found"),
        _ => format!("Windows error {code}"),
    }
}

// Single-threaded registry watcher using RegNotifyChangeKeyValue + MsgWaitForMultipleObjects.

const WATCH_CANDIDATES: [&str; 4] = [
    r"Software\Blizzard Entertainment\Battle.net\Launch Options",
    r"Software\Blizzard Entertainment\Battle.net",
    r"Software\Blizzard Entertainment",
    r"Software",
];

fn open_deepest_watch_key() -> Option<(HKEY, usize)> {
    for (idx, subkey) in WATCH_CANDIDATES.iter().enumerate() {
        let wide = to_wide(subkey);
        let mut hkey: HKEY = null_mut();
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide.as_ptr(), 0, KEY_NOTIFY, &mut hkey) };
        if status == ERROR_SUCCESS && !hkey.is_null() {
            return Some((hkey, idx));
        }
    }
    None
}

pub struct RegistryWatcher {
    reg_event: HANDLE,
    watched: Option<(HKEY, usize)>,
    armed: bool,
}

impl RegistryWatcher {
    pub fn new() -> Self {
        let reg_event = unsafe { CreateEventW(null(), 1, 0, null()) };
        let mut watcher = Self {
            reg_event,
            watched: None,
            armed: false,
        };
        watcher.arm();
        watcher
    }

    /// Event handle to pass into `MsgWaitForMultipleObjects` when armed.
    pub fn event_handle(&self) -> Option<HANDLE> {
        if self.armed && !self.reg_event.is_null() {
            Some(self.reg_event)
        } else {
            None
        }
    }

    /// Arm (or re-arm) asynchronous kernel notification on the deepest existing key.
    pub fn arm(&mut self) {
        self.armed = false;
        if self.reg_event.is_null() {
            return;
        }

        // Upgrade to `Launch Options` if we were watching an ancestor key.
        if self.watched.is_none() || matches!(self.watched, Some((_, idx)) if idx > 0) {
            if let Some((old_key, _)) = self.watched.take() {
                unsafe {
                    RegCloseKey(old_key);
                }
            }
            self.watched = open_deepest_watch_key();
        }

        let Some((hkey, _)) = self.watched else {
            return;
        };

        unsafe {
            ResetEvent(self.reg_event);
        }

        let status = unsafe {
            RegNotifyChangeKeyValue(
                hkey,
                1, // watch subtree (`Pro\WEB_TOKEN` + key create/delete)
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                self.reg_event,
                1, // asynchronous
            )
        };
        if status == ERROR_SUCCESS {
            self.armed = true;
        } else if let Some((old_key, _)) = self.watched.take() {
            unsafe {
                RegCloseKey(old_key);
            }
        }
    }
}

impl Default for RegistryWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RegistryWatcher {
    fn drop(&mut self) {
        if let Some((hkey, _)) = self.watched.take() {
            unsafe {
                RegCloseKey(hkey);
            }
        }
        if !self.reg_event.is_null() {
            unsafe {
                CloseHandle(self.reg_event);
            }
            self.reg_event = null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_blob_debug_does_not_leak_bytes() {
        let blob = TokenBlob::new(b"super-secret-dpapi-bytes".to_vec());
        let formatted = format!("{blob:?}");
        assert!(!formatted.contains("super-secret"));
        assert!(formatted.contains("24"));
    }
}
