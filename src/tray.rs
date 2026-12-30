use alloc::string::String;
use core::mem::{size_of, zeroed};
use core::ptr::null;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, FindWindowW, GetCursorPos,
    GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, PostMessageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_APP, WM_NULL,
};

pub use crate::winfs::to_wide;

pub const TRAY_HOST_CLASS: &str = "ow_switch_tray_host_v1";
pub const TRAY_HOST_TITLE: &str = "ow-switch-tray";

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
pub const WM_TRAY_SHOW_EXISTING: u32 = WM_APP + 2;

const TRAY_ICON_ID: u32 = 1;
const EMBEDDED_ICON_RES_ID: usize = 1;

const CMD_OPEN: u32 = 1001;
const CMD_LOGIN_NEW: u32 = 1002;
const CMD_SIGN_OUT: u32 = 1003;
const CMD_QUIT: u32 = 1004;
const CMD_ACCOUNT_BASE: u32 = 2000;

#[derive(Clone, Debug)]
pub struct TrayAccountItem {
    pub id: u64,
    pub name: String,
    pub is_active: bool,
}

#[derive(Clone, Debug)]
pub enum TrayAction {
    ShowWindow,
    SwitchAndLaunch(u64),
    LoginNew,
    SignOut,
    Quit,
}

/// If another `ow-switch` instance is already running, tell it to show/focus its window
/// (unless launched with `--tray`) and return `true`.
pub fn try_focus_existing_instance(start_hidden: bool) -> bool {
    let class_w = to_wide(TRAY_HOST_CLASS);
    let title_w = to_wide(TRAY_HOST_TITLE);
    // SAFETY: Standard Win32 lookup for our permanent tray host window.
    let existing = unsafe { FindWindowW(class_w.as_ptr(), title_w.as_ptr()) };
    if !existing.is_null() {
        if !start_hidden {
            // SAFETY: Valid HWND owned by the existing `ow-switch` instance.
            unsafe {
                PostMessageW(existing, WM_TRAY_SHOW_EXISTING, 0, 0);
            }
        }
        return true;
    }
    false
}

/// Load both large (`SM_CXICON`) and small (`SM_CXSMICON`) icons from the embedded resource.
pub fn load_app_hicons(hinstance: HINSTANCE) -> (HICON, HICON) {
    // SAFETY: Loads icon resource ID 1 embedded by `build.rs` into the executable's `.rsrc`.
    unsafe {
        let big = LoadImageW(
            hinstance,
            EMBEDDED_ICON_RES_ID as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        ) as HICON;
        let small = LoadImageW(
            hinstance,
            EMBEDDED_ICON_RES_ID as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        ) as HICON;
        (big, small)
    }
}

pub fn destroy_hicon(hicon: HICON) {
    if !hicon.is_null() {
        // SAFETY: Valid HICON owned by caller.
        unsafe {
            DestroyIcon(hicon);
        }
    }
}

fn write_tip(dest: &mut [u16; 128], text: &str) {
    dest.fill(0);
    for (slot, unit) in dest.iter_mut().take(127).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

pub fn add_or_update_tray_icon(hwnd: HWND, hicon: HICON, tooltip: &str, add: bool) {
    // SAFETY: Properly sized `NOTIFYICONDATAW`.
    unsafe {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = hicon;
        write_tip(&mut nid.szTip, tooltip);
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
    }
}

pub fn remove_tray_icon(hwnd: HWND) {
    // SAFETY: Properly sized `NOTIFYICONDATAW`.
    unsafe {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Display the native Windows right-click popup menu at the cursor and return any selected action.
pub fn show_tray_context_menu(
    hwnd: HWND,
    accounts: &[TrayAccountItem],
    has_live_token: bool,
) -> Option<TrayAction> {
    // SAFETY: Standard Win32 popup menu construction and tracking.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }

        let open_w = to_wide("Open ow-switch");
        AppendMenuW(menu, MF_STRING, CMD_OPEN as usize, open_w.as_ptr());

        if !accounts.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            for (idx, acct) in accounts.iter().take(20).enumerate() {
                let flags = if acct.is_active {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let label_w = to_wide(&acct.name);
                AppendMenuW(
                    menu,
                    flags,
                    (CMD_ACCOUNT_BASE as usize) + idx,
                    label_w.as_ptr(),
                );
            }
        }

        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let login_new_w = to_wide("Login New (Signed Out)");
        AppendMenuW(
            menu,
            MF_STRING,
            CMD_LOGIN_NEW as usize,
            login_new_w.as_ptr(),
        );

        if has_live_token {
            let sign_out_w = to_wide("Sign Out (Clear Token)");
            AppendMenuW(menu, MF_STRING, CMD_SIGN_OUT as usize, sign_out_w.as_ptr());
        }

        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let quit_w = to_wide("Quit");
        AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, quit_w.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        ) as u32;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match cmd {
            CMD_OPEN => Some(TrayAction::ShowWindow),
            CMD_LOGIN_NEW => Some(TrayAction::LoginNew),
            CMD_SIGN_OUT => Some(TrayAction::SignOut),
            CMD_QUIT => Some(TrayAction::Quit),
            n if n >= CMD_ACCOUNT_BASE => {
                let idx = (n - CMD_ACCOUNT_BASE) as usize;
                accounts
                    .get(idx)
                    .map(|acct| TrayAction::SwitchAndLaunch(acct.id))
            }
            _ => None,
        }
    }
}
