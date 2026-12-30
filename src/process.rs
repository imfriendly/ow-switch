use alloc::format;
use alloc::string::String;
use core::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use crate::winfs;

const OVERWATCH_EXE_NAME: &str = "Overwatch.exe";

struct SnapshotHandle(HANDLE);

impl Drop for SnapshotHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: Handle was returned by CreateToolhelp32Snapshot and is owned by this guard.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Check whether `Overwatch.exe` is currently running using a lightweight
/// Win32 ToolHelp process snapshot. Strictly read-only, never touches process memory.
pub fn is_overwatch_running() -> Result<bool, String> {
    // SAFETY: Standard Win32 snapshot of running process metadata.
    let raw_handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw_handle.is_null() || raw_handle == INVALID_HANDLE_VALUE {
        return Err(String::from("Could not inspect running Windows processes"));
    }
    let handle = SnapshotHandle(raw_handle);

    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    // SAFETY: `handle` is valid and `entry.dwSize` is initialized to the exact struct size.
    let mut has_entry = unsafe { Process32FirstW(handle.0, &mut entry) } != 0;
    while has_entry {
        let name = winfs::from_wide(&entry.szExeFile);
        if name.eq_ignore_ascii_case(OVERWATCH_EXE_NAME) {
            return Ok(true);
        }

        // SAFETY: `handle` is valid and `entry` remains properly sized.
        has_entry = unsafe { Process32NextW(handle.0, &mut entry) } != 0;
    }

    Ok(false)
}

/// Immediately terminate any running `Overwatch.exe` instances via `TerminateProcess`
/// and wait for them to exit so `WEB_TOKEN` can be swapped safely without delay.
pub fn terminate_overwatch() -> Result<bool, String> {
    let raw_handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw_handle.is_null() || raw_handle == INVALID_HANDLE_VALUE {
        return Err(String::from("Could not inspect running Windows processes"));
    }
    let handle = SnapshotHandle(raw_handle);

    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    let mut terminated_any = false;
    let mut had_error = false;
    let mut has_entry = unsafe { Process32FirstW(handle.0, &mut entry) } != 0;
    while has_entry {
        let name = winfs::from_wide(&entry.szExeFile);
        if name.eq_ignore_ascii_case(OVERWATCH_EXE_NAME) {
            let hproc = unsafe {
                OpenProcess(
                    PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                    0,
                    entry.th32ProcessID,
                )
            };
            if hproc.is_null() {
                had_error = true;
            } else {
                let ok = unsafe { TerminateProcess(hproc, 0) } != 0;
                if ok {
                    unsafe {
                        WaitForSingleObject(hproc, 5000);
                    }
                    terminated_any = true;
                } else {
                    had_error = true;
                }
                unsafe {
                    CloseHandle(hproc);
                }
            }
        }
        has_entry = unsafe { Process32NextW(handle.0, &mut entry) } != 0;
    }

    if had_error && !terminated_any {
        return Err(String::from(
            "Could not force-close Overwatch.exe (try closing it manually)",
        ));
    }
    Ok(terminated_any)
}

/// Launch Overwatch directly from `exe_path`, setting the parent directory as the
/// working directory (e.g. `C:\Program Files (x86)\Overwatch\_retail_`).
pub fn launch_overwatch(exe_path: &str) -> Result<(), String> {
    if !winfs::is_file(exe_path) {
        return Err(format!("Overwatch executable not found at {exe_path}"));
    }

    let work_dir = winfs::parent_dir(exe_path)
        .ok_or_else(|| String::from("Could not determine Overwatch working directory"))?;

    let cmd = format!("\"{exe_path}\"");
    winfs::spawn_process(Some(exe_path), &cmd, Some(&work_dir))
        .map_err(|err| format!("Failed to launch Overwatch: {err}"))
}

/// Open a local folder in Windows Explorer.
pub fn open_folder_in_explorer(dir: &str) -> Result<(), String> {
    if !winfs::exists(dir) {
        winfs::create_dir_all(dir)?;
    }

    let cmd = format!("explorer.exe \"{dir}\"");
    winfs::spawn_process(None, &cmd, None)
        .map_err(|err| format!("Could not open folder in Explorer: {err}"))
}
