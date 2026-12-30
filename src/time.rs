use alloc::format;
use alloc::string::String;
use core::mem::zeroed;

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows_sys::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows_sys::Win32::System::Time::FileTimeToSystemTime;

const FILETIME_UNIX_DIFF_SECS: i64 = 11_644_473_600;
const TICKS_PER_SEC: u64 = 10_000_000;

pub fn now_ticks_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub fn now_filetime_100ns() -> u64 {
    let mut ft: FILETIME = unsafe { zeroed() };
    unsafe {
        GetSystemTimeAsFileTime(&mut ft);
    }
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn now_unix_secs() -> i64 {
    (now_filetime_100ns() / TICKS_PER_SEC) as i64 - FILETIME_UNIX_DIFF_SECS
}

pub fn format_relative_unix(ts_unix: i64) -> String {
    if ts_unix <= 0 {
        return String::from("never");
    }
    let now_unix = now_unix_secs();
    let delta = now_unix.saturating_sub(ts_unix);

    if delta < 0 {
        return format_local_date(ts_unix).unwrap_or_else(|| String::from("just now"));
    }
    if delta < 45 {
        return String::from("just now");
    }
    let mins = delta / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = delta / 3600;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = delta / 86_400;
    if days < 14 {
        return format!("{days}d ago");
    }
    format_local_date(ts_unix).unwrap_or_else(|| format!("{days}d ago"))
}

fn format_local_date(unix_secs: i64) -> Option<String> {
    let secs_since_1601 = unix_secs.checked_add(FILETIME_UNIX_DIFF_SECS)?;
    if secs_since_1601 < 0 {
        return None;
    }
    let ft_100ns = (secs_since_1601 as u64).checked_mul(TICKS_PER_SEC)?;
    let utc_ft = FILETIME {
        dwLowDateTime: ft_100ns as u32,
        dwHighDateTime: (ft_100ns >> 32) as u32,
    };
    let mut local_ft: FILETIME = unsafe { zeroed() };
    let mut st: SYSTEMTIME = unsafe { zeroed() };
    unsafe {
        if FileTimeToLocalFileTime(&utc_ft, &mut local_ft) == 0 {
            return None;
        }
        if FileTimeToSystemTime(&local_ft, &mut st) == 0 {
            return None;
        }
    }
    Some(format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay))
}
