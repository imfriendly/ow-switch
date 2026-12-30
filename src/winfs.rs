use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CreateDirectoryW, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FlushFileBuffers, GetFileAttributesExW, GetFileAttributesW, GetFileExInfoStandard,
    GetFileSizeEx, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    MoveFileExW, OPEN_EXISTING, ReadFile, WIN32_FILE_ATTRIBUTE_DATA, WriteFile,
};
use windows_sys::Win32::System::Environment::{GetCommandLineW, GetEnvironmentVariableW};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
};

/// Convert a Rust `&str` to a NUL-terminated UTF-16 `Vec<u16>`.
pub fn to_wide(s: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len() + 1);
    out.extend(s.encode_utf16());
    out.push(0);
    out
}

/// Convert a UTF-16 slice (stopping at the first NUL if present) to a `String`.
pub fn from_wide(units: &[u16]) -> String {
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// Read a Windows environment variable (e.g. `LOCALAPPDATA`).
pub fn get_env_var(name: &str) -> Option<String> {
    let name_w = to_wide(name);
    let needed = unsafe { GetEnvironmentVariableW(name_w.as_ptr(), null_mut(), 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    let written = unsafe { GetEnvironmentVariableW(name_w.as_ptr(), buf.as_mut_ptr(), needed) };
    if written == 0 || written >= needed {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..written as usize]))
}

/// Return the full path of the running executable.
pub fn current_exe_path() -> Result<String, String> {
    let mut cap = 260usize;
    loop {
        let mut buf = vec![0u16; cap];
        let len = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), cap as u32) } as usize;
        if len == 0 {
            return Err(format!(
                "Could not resolve current executable path (error {})",
                unsafe { GetLastError() }
            ));
        }
        if len < cap - 1 {
            return Ok(String::from_utf16_lossy(&buf[..len]));
        }
        cap *= 2;
        if cap > 32768 {
            return Err(String::from("Executable path exceeds 32768 characters"));
        }
    }
}

/// Check if the process command line contains an exact whitespace-separated argument (e.g. `--tray`).
pub fn command_line_has_arg(target: &str) -> bool {
    let ptr = unsafe { GetCommandLineW() };
    if ptr.is_null() {
        return false;
    }
    let mut len = 0usize;
    while len < 32768 && unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let cmd = String::from_utf16_lossy(unsafe { core::slice::from_raw_parts(ptr, len) });

    let mut in_quotes = false;
    let mut cur = String::new();
    let mut first = true;
    for ch in cmd.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    if !first && cur == target {
                        return true;
                    }
                    first = false;
                    cur.clear();
                }
            }
            c => cur.push(c),
        }
    }
    !first && cur == target
}

pub fn join_path(base: &str, child: &str) -> String {
    let base_trimmed = base.trim_end_matches(['\\', '/']);
    let child_trimmed = child.trim_start_matches(['\\', '/']);
    if base_trimmed.is_empty() {
        return child_trimmed.to_string();
    }
    if child_trimmed.is_empty() {
        return base_trimmed.to_string();
    }
    format!("{base_trimmed}\\{child_trimmed}")
}

pub fn parent_dir(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let sep = trimmed.rfind(['\\', '/'])?;
    if sep == 0 {
        return None;
    }
    let parent = &trimmed[..sep];
    if parent.len() == 2 && parent.as_bytes()[1] == b':' {
        Some(format!("{parent}\\"))
    } else {
        Some(parent.to_string())
    }
}

pub fn exists(path: &str) -> bool {
    let w = to_wide(path);
    unsafe { GetFileAttributesW(w.as_ptr()) != INVALID_FILE_ATTRIBUTES }
}

pub fn is_file(path: &str) -> bool {
    let w = to_wide(path);
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
}

pub fn is_dir(path: &str) -> bool {
    let w = to_wide(path);
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0
}

/// Return a file or directory's last-write time as a 100-nanosecond Windows FILETIME.
pub fn mtime_100ns(path: &str) -> Option<u64> {
    let w = to_wide(path);
    let mut data: WIN32_FILE_ATTRIBUTE_DATA = unsafe { zeroed() };
    let ok = unsafe {
        GetFileAttributesExW(
            w.as_ptr(),
            GetFileExInfoStandard,
            &mut data as *mut WIN32_FILE_ATTRIBUTE_DATA as *mut _,
        )
    };
    if ok == 0 {
        return None;
    }
    Some(((data.ftLastWriteTime.dwHighDateTime as u64) << 32) | (data.ftLastWriteTime.dwLowDateTime as u64))
}

/// Recursively create directories.
pub fn create_dir_all(path: &str) -> Result<(), String> {
    if path.is_empty() || is_dir(path) {
        return Ok(());
    }
    if let Some(parent) = parent_dir(path)
        && parent != path
        && !is_dir(&parent)
    {
        create_dir_all(&parent)?;
    }
    let w = to_wide(path);
    let ok = unsafe { CreateDirectoryW(w.as_ptr(), null()) };
    if ok != 0 {
        return Ok(());
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_ALREADY_EXISTS && is_dir(path) {
        return Ok(());
    }
    Err(format!("Could not create directory {path} (error {err})"))
}

struct FileGuard(HANDLE);

impl Drop for FileGuard {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Read an entire file into memory (read-only, allows concurrent readers/writers).
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    let w = to_wide(path);
    let raw = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        return Err(format!("Could not open {path} (error {err})"));
    }
    let handle = FileGuard(raw);

    let mut size: i64 = 0;
    if unsafe { GetFileSizeEx(handle.0, &mut size) } == 0 || size < 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("Could not query size of {path} (error {err})"));
    }

    let size_usize = size as usize;
    let mut buf = vec![0u8; size_usize];
    let mut offset = 0usize;
    while offset < size_usize {
        let chunk = (size_usize - offset).min(u32::MAX as usize) as u32;
        let mut read_bytes: u32 = 0;
        let ok = unsafe {
            ReadFile(
                handle.0,
                buf.as_mut_ptr().add(offset),
                chunk,
                &mut read_bytes,
                null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("Could not read {path} (error {err})"));
        }
        if read_bytes == 0 {
            buf.truncate(offset);
            break;
        }
        offset += read_bytes as usize;
    }

    Ok(buf)
}

/// Write to a sibling `.tmp`, flush to disk, and atomically replace target.
pub fn atomic_write(dest: &str, bytes: &[u8]) -> Result<(), String> {
    if let Some(p) = parent_dir(dest) {
        create_dir_all(&p)?;
    }

    let tmp_path = format!("{dest}.tmp");
    let tmp_w = to_wide(&tmp_path);
    let write_res = (|| -> Result<(), u32> {
        let raw = unsafe {
            CreateFileW(
                tmp_w.as_ptr(),
                GENERIC_WRITE,
                0,
                null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return Err(unsafe { GetLastError() });
        }
        let handle = FileGuard(raw);

        let mut offset = 0usize;
        while offset < bytes.len() {
            let chunk = (bytes.len() - offset).min(u32::MAX as usize) as u32;
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    handle.0,
                    bytes.as_ptr().add(offset),
                    chunk,
                    &mut written,
                    null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return Err(unsafe { GetLastError() });
            }
            offset += written as usize;
        }

        if unsafe { FlushFileBuffers(handle.0) } == 0 {
            return Err(unsafe { GetLastError() });
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        unsafe {
            DeleteFileW(tmp_w.as_ptr());
        }
        return Err(format!("Could not write temporary file (error {err})"));
    }

    let dest_w = to_wide(dest);
    let moved = unsafe {
        MoveFileExW(
            tmp_w.as_ptr(),
            dest_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        let err = unsafe { GetLastError() };
        unsafe {
            DeleteFileW(tmp_w.as_ptr());
        }
        return Err(format!("Could not commit {dest} (error {err})"));
    }

    Ok(())
}

/// Spawn a detached Windows process via `CreateProcessW`.
pub fn spawn_process(
    app_name: Option<&str>,
    cmd_line: &str,
    work_dir: Option<&str>,
) -> Result<(), String> {
    let app_w = app_name.map(to_wide);
    let mut cmd_w = to_wide(cmd_line);
    let dir_w = work_dir.map(to_wide);

    let mut si: STARTUPINFOW = unsafe { zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };

    let ok = unsafe {
        CreateProcessW(
            app_w.as_ref().map_or(null(), |v| v.as_ptr()),
            cmd_w.as_mut_ptr(),
            null(),
            null(),
            0,
            0,
            null(),
            dir_w.as_ref().map_or(null(), |v| v.as_ptr()),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("Failed to launch process (error {err})"));
    }
    unsafe {
        if !pi.hThread.is_null() {
            CloseHandle(pi.hThread);
        }
        if !pi.hProcess.is_null() {
            CloseHandle(pi.hProcess);
        }
    }
    Ok(())
}
