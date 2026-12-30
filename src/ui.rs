use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::mem::{size_of, transmute, zeroed};
use core::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    COLORREF, FreeLibrary, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    Arc, BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, Ellipse, EndPaint, FW_NORMAL, FW_SEMIBOLD, FillRect, GetStockObject, HBRUSH, HDC,
    HFONT, InvalidateRect, LineTo, MoveToEx, NULL_BRUSH, NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, Polygon, RoundRect, SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, INFINITE};
use windows_sys::Win32::UI::Controls::Dialogs::{
    OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, ES_AUTOHSCROLL, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HICON, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, IDC_HAND, IsIconic, KillTimer, LoadCursorW, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MINMAXINFO, MSG, MoveWindow, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    PostMessageW, PostQuitMessage, QS_ALLINPUT, RegisterClassExW, RegisterWindowMessageW,
    SM_CXSCREEN, SM_CYSCREEN, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu, TranslateMessage, WM_ACTIVATE, WM_COMMAND,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE,
    WM_NCHITTEST, WM_NCPAINT, WM_NULL, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFONT,
    WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
};

use crate::bnet_cache;
use crate::process;
use crate::registry::{self, LiveTokenInfo, RegistryWatcher};
use crate::storage::{Profile, Settings, Storage, StoreData};
use crate::time;
use crate::tray::{
    self, TRAY_HOST_CLASS, TRAY_HOST_TITLE, TrayAccountItem, TrayAction, WM_TRAY_CALLBACK,
    WM_TRAY_SHOW_EXISTING, to_wide,
};
use crate::winfs;

const MAIN_WINDOW_CLASS: &str = "ow_switch_main_win_v1";
const TOAST_TIMER_ID: usize = 7;
const REG_COALESCE_TIMER_ID: usize = 8;
const TOAST_DURATION_MS: u32 = 3800;
const REG_COALESCE_MS: u32 = 150;
const BNET_CACHE_FRESH_WINDOW_SECS: u64 = 15 * 60;
const BNET_CACHE_IMMEDIATE_WINDOW_SECS: u64 = 90;

const DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE_ATTR: u32 = 33;
const DWMWA_BORDER_COLOR_ATTR: u32 = 34;
const DWMWCP_ROUND_VAL: i32 = 2;

const ID_EDIT_EXE: usize = 301;
const ID_EDIT_NAME: usize = 302;
const ID_EDIT_NOTE: usize = 303;
const EN_CHANGE_CODE: u16 = 0x0300;
const EM_SETSEL: u32 = 0x00B1;
const WM_MOUSELEAVE: u32 = 0x02A3;
// Undocumented UxTheme non-client paint messages sent on deactivation/resizing of WS_THICKFRAME windows
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

// Clean flat monochrome dark palette (COLORREF is 0x00BBGGRR)
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

const COL_BG: COLORREF = rgb(17, 17, 20); // #111114
const COL_ROW: COLORREF = rgb(24, 24, 28); // #18181C
const COL_ROW_HOVER: COLORREF = rgb(31, 31, 36); // #1F1F24
const COL_CTRL: COLORREF = rgb(34, 34, 40); // #222228
const COL_CTRL_HOVER: COLORREF = rgb(44, 44, 52); // #2C2C34
const COL_INPUT: COLORREF = rgb(14, 14, 17); // #0E0E11
const COL_BORDER_SUBTLE: COLORREF = rgb(34, 34, 40); // #222228
const COL_BORDER: COLORREF = rgb(44, 44, 52); // #2C2C34
const COL_BORDER_HOVER: COLORREF = rgb(62, 62, 72); // #3E3E48

const COL_TEXT: COLORREF = rgb(236, 236, 240); // #ECECF0
const COL_TEXT_SEC: COLORREF = rgb(148, 148, 158); // #94949E
const COL_TEXT_MUTED: COLORREF = rgb(98, 98, 108); // #62626C
const COL_TEXT_DISABLED: COLORREF = rgb(64, 64, 72);

const COL_BTN_PRI: COLORREF = rgb(236, 236, 240);
const COL_BTN_PRI_HOVER: COLORREF = rgb(212, 212, 220);
const COL_BTN_PRI_TEXT: COLORREF = rgb(17, 17, 20);

const COL_GREEN: COLORREF = rgb(52, 211, 120);
const COL_AMBER: COLORREF = rgb(245, 166, 35);
const COL_RED: COLORREF = rgb(239, 83, 80);
const COL_RED_LIGHT: COLORREF = rgb(248, 128, 128);

const COL_WARN_BG: COLORREF = rgb(34, 27, 18);
const COL_WARN_BORDER: COLORREF = rgb(84, 62, 28);
const COL_DANGER_BG: COLORREF = rgb(38, 20, 22);
const COL_DANGER_HOVER: COLORREF = rgb(60, 24, 28);
const COL_DANGER_BORDER: COLORREF = rgb(96, 40, 44);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveView {
    Accounts,
    Settings,
}

#[derive(Clone, Debug)]
enum LiveStatus {
    Matched {
        profile_id: u64,
        info: LiveTokenInfo,
    },
    Unsaved(LiveTokenInfo),
    SignedOut,
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastKind {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
struct Toast {
    message: String,
    kind: ToastKind,
    created_at_ms: u64,
}

#[derive(Clone, Debug)]
enum ModalState {
    SaveCurrent {
        live_info: LiveTokenInfo,
        identity_len: Option<usize>,
        duplicate_name: Option<String>,
        duplicate_id: Option<u64>,
    },
    EditProfile {
        id: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconKind {
    Settings,
    Minimize,
    Close,
    Back,
    Play,
    SwitchArrows,
    Plus,
    Save,
    SignOut,
    Refresh,
    Edit,
    Trash,
    Folder,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    ToggleSettings,
    MinimizeWindow,
    CloseWindow,
    RetryRegistry,
    OpenSaveModal,
    LoginNew,
    SignOut,
    ForceCloseOverwatch,
    RecheckOverwatch,
    ConfirmClearUnsaved,
    CancelClearUnsaved,
    LaunchActive(String),
    SwitchProfile { id: u64, launch: bool },
    RefreshProfile(u64),
    EditProfile(u64),
    RequestDelete(u64),
    ConfirmDelete(u64),
    CancelDelete,
    BrowseExe,
    ToggleAutoCapture,
    ToggleMinimizeToTray,
    ToggleStartWithWindows,
    ToggleLaunchOnSwitch,
    ToggleForceCloseOnSwitch,
    ToggleCloseAfterLaunch,
    ToggleSnapshotIdentity,
    OpenDataFolder,
    ModalCancel,
    ModalSubmit,
    ModalOverwriteDup(u64),
    DismissToast,
}

#[derive(Clone)]
struct HitBox {
    rect: RECT,
    action: Action,
    enabled: bool,
    hand_cursor: bool,
}

#[derive(Clone)]
struct RowHit {
    rect: RECT,
    profile_id: u64,
    index: usize,
    is_active: bool,
}

struct FontSet {
    dpi: u32,
    semibold_14: HFONT,
    semibold_13: HFONT,
    semibold_12: HFONT,
    body_13: HFONT,
    small_12: HFONT,
    mono_11: HFONT,
    input_brush: HBRUSH,
}

impl FontSet {
    fn new(dpi: u32) -> Self {
        Self {
            dpi,
            semibold_14: make_font("Segoe UI Semibold", 14, FW_SEMIBOLD, dpi),
            semibold_13: make_font("Segoe UI Semibold", 13, FW_SEMIBOLD, dpi),
            semibold_12: make_font("Segoe UI Semibold", 12, FW_SEMIBOLD, dpi),
            body_13: make_font("Segoe UI", 13, FW_NORMAL, dpi),
            small_12: make_font("Segoe UI", 12, FW_NORMAL, dpi),
            mono_11: make_font("Consolas", 11, FW_NORMAL, dpi),
            input_brush: unsafe { CreateSolidBrush(COL_INPUT) },
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.semibold_14 as _);
            DeleteObject(self.semibold_13 as _);
            DeleteObject(self.semibold_12 as _);
            DeleteObject(self.body_13 as _);
            DeleteObject(self.small_12 as _);
            DeleteObject(self.mono_11 as _);
            DeleteObject(self.input_brush as _);
        }
    }
}

fn make_font(face: &str, px_at_96: i32, weight: u32, dpi: u32) -> HFONT {
    let height = -((px_at_96 * dpi as i32 + 48) / 96);
    let face_w = to_wide(face);
    // SAFETY: Standard GDI ClearType font creation.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face_w.as_ptr(),
        )
    }
}

pub struct AppController {
    hinstance: *mut core::ffi::c_void,
    hicon: HICON,
    tray_hwnd: HWND,
    taskbar_created_msg: u32,

    main_hwnd: HWND,
    fonts: Option<FontSet>,
    edit_exe_hwnd: HWND,
    edit_name_hwnd: HWND,
    edit_note_hwnd: HWND,
    suppress_edit_change: bool,

    storage: Result<Storage, String>,
    settings: Settings,
    next_id: u64,
    start_with_windows: bool,
    profiles: Vec<Profile>,
    live_status: LiveStatus,
    overwatch_running: bool,
    reg_watcher: RegistryWatcher,

    view: ActiveView,
    modal: Option<ModalState>,
    confirm_delete_id: Option<u64>,
    confirm_clear_unsaved: bool,
    pending_launch_after_clear: bool,
    suppressed_auto_capture_hash: Option<[u8; 32]>,
    toast: Option<Toast>,

    scroll_y: i32,
    max_scroll_y: i32,
    hover_pos: Option<(i32, i32)>,
    tracking_mouse: bool,
    hitboxes: Vec<HitBox>,
    row_hits: Vec<RowHit>,
    title_buttons_left: i32,
    last_window_rect: Option<(i32, i32, i32, i32)>,
}

/// Entry point for the pure Win32 application.
pub fn run_app(start_in_tray: bool) {
    // Enable Per-Monitor V2 DPI awareness before creating any window
    // SAFETY: Standard Win32 process DPI awareness call.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    if tray::try_focus_existing_instance(start_in_tray) {
        return;
    }

    let hinstance = unsafe { GetModuleHandleW(null()) };
    let (hicon_big, hicon_small) = tray::load_app_hicons(hinstance);
    let hicon = if !hicon_small.is_null() {
        hicon_small
    } else {
        hicon_big
    };

    // Register hidden permanent tray host class & visible main window class with both large & small icons
    let tray_class_w = to_wide(TRAY_HOST_CLASS);
    let main_class_w = to_wide(MAIN_WINDOW_CLASS);
    let taskbar_msg_w = to_wide("TaskbarCreated");

    unsafe {
        let tray_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_host_wnd_proc),
            hInstance: hinstance,
            hIcon: hicon_big,
            hIconSm: hicon_small,
            lpszClassName: tray_class_w.as_ptr(),
            ..zeroed()
        };
        RegisterClassExW(&tray_wc);

        let main_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinstance,
            hIcon: hicon_big,
            hIconSm: hicon_small,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: main_class_w.as_ptr(),
            ..zeroed()
        };
        RegisterClassExW(&main_wc);
    }

    let tray_title_w = to_wide(TRAY_HOST_TITLE);
    let tray_hwnd = unsafe {
        CreateWindowExW(
            0,
            tray_class_w.as_ptr(),
            tray_title_w.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        )
    };
    if tray_hwnd.is_null() {
        tray::destroy_hicon(hicon_big);
        tray::destroy_hicon(hicon_small);
        return;
    }

    let taskbar_created_msg = unsafe { RegisterWindowMessageW(taskbar_msg_w.as_ptr()) };

    let storage = Storage::open_default();
    let mut store_data = StoreData::default();
    let mut startup_toast = None;

    match &storage {
        Ok(store) => match store.load() {
            Ok(data) => store_data = data,
            Err(err) => {
                startup_toast = Some(Toast {
                    message: err,
                    kind: ToastKind::Error,
                    created_at_ms: time::now_ticks_ms(),
                });
            }
        },
        Err(err) => {
            startup_toast = Some(Toast {
                message: err.clone(),
                kind: ToastKind::Error,
                created_at_ms: time::now_ticks_ms(),
            });
        }
    }

    let reg_watcher = RegistryWatcher::new();

    let mut app = Box::new(AppController {
        hinstance,
        hicon,
        tray_hwnd,
        taskbar_created_msg,
        main_hwnd: null_mut(),
        fonts: None,
        edit_exe_hwnd: null_mut(),
        edit_name_hwnd: null_mut(),
        edit_note_hwnd: null_mut(),
        suppress_edit_change: false,
        storage,
        settings: store_data.settings,
        next_id: store_data.next_id,
        start_with_windows: registry::is_start_with_windows_enabled(),
        profiles: store_data.profiles,
        live_status: LiveStatus::SignedOut,
        overwatch_running: false,
        reg_watcher,
        view: ActiveView::Accounts,
        modal: None,
        confirm_delete_id: None,
        confirm_clear_unsaved: false,
        pending_launch_after_clear: false,
        suppressed_auto_capture_hash: None,
        toast: startup_toast,
        scroll_y: 0,
        max_scroll_y: 0,
        hover_pos: None,
        tracking_mouse: false,
        hitboxes: Vec::new(),
        row_hits: Vec::new(),
        title_buttons_left: 360,
        last_window_rect: None,
    });

    let app_ptr = &mut *app as *mut AppController;
    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, app_ptr as isize);
    }

    tray::add_or_update_tray_icon(tray_hwnd, hicon, "ow-switch", true);
    app.refresh_live_state(true);

    if !start_in_tray {
        app.show_or_create_window();
    } else {
        trim_working_set();
    }

    // Single-threaded, zero-CPU-when-idle event loop waiting on both Win32 messages
    // and the kernel `RegNotifyChangeKeyValue` event handle via `MsgWaitForMultipleObjects`.
    unsafe {
        let mut msg: MSG = zeroed();
        'main_loop: loop {
            // Drain all queued Win32 messages before sleeping again.
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    break 'main_loop;
                }

                // Handle Enter / Escape / Tab cleanly inside modal EDIT boxes
                if !app.main_hwnd.is_null() && app.modal.is_some() && msg.message == WM_KEYDOWN {
                    let vk = msg.wParam as u16;
                    if vk == VK_ESCAPE {
                        app.close_modal();
                        continue;
                    } else if vk == VK_RETURN {
                        app.submit_modal();
                        continue;
                    } else if vk == VK_TAB
                        && !app.edit_name_hwnd.is_null()
                        && !app.edit_note_hwnd.is_null()
                    {
                        if msg.hwnd == app.edit_name_hwnd {
                            SetFocus(app.edit_note_hwnd);
                            SendSelectAll(app.edit_note_hwnd);
                        } else {
                            SetFocus(app.edit_name_hwnd);
                            SendSelectAll(app.edit_name_hwnd);
                        }
                        continue;
                    }
                }

                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if let Some(ev) = app.reg_watcher.event_handle() {
                let wait = MsgWaitForMultipleObjects(1, &ev, 0, INFINITE, QS_ALLINPUT);
                if wait == WAIT_OBJECT_0 {
                    // Re-arm immediately and coalesce for 150ms so Battle.net finishes updating CachedData.db.
                    app.reg_watcher.arm();
                    SetTimer(tray_hwnd, REG_COALESCE_TIMER_ID, REG_COALESCE_MS, None);
                }
            } else {
                MsgWaitForMultipleObjects(0, null(), 0, INFINITE, QS_ALLINPUT);
            }
        }
    }

    // Clean shutdown
    if !app.main_hwnd.is_null() {
        unsafe {
            DestroyWindow(app.main_hwnd);
        }
        app.main_hwnd = null_mut();
    }
    app.fonts = None;
    tray::remove_tray_icon(tray_hwnd);
    unsafe {
        KillTimer(tray_hwnd, REG_COALESCE_TIMER_ID);
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, 0);
        DestroyWindow(tray_hwnd);
    }
    tray::destroy_hicon(hicon_big);
    tray::destroy_hicon(hicon_small);
}

#[allow(non_snake_case)]
unsafe fn SendSelectAll(hwnd: HWND) {
    unsafe {
        SendMessageW(hwnd, EM_SETSEL, 0, 0);
        PostMessageW(hwnd, EM_SETSEL, 0, -1);
    }
}

fn trim_working_set() {
    // SAFETY: Standard Win32 hint asking Windows to release unused working-set pages while hidden.
    unsafe {
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0);
    }
}

/// Dynamically load `dwmapi.dll` only while creating the window (zero startup DLL import).
unsafe fn apply_dwm_attributes(hwnd: HWND) {
    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;

    let dll_w = to_wide("dwmapi.dll");
    let hmod = unsafe { LoadLibraryW(dll_w.as_ptr()) };
    if hmod.is_null() {
        return;
    }
    if let Some(proc) = unsafe { GetProcAddress(hmod, c"DwmSetWindowAttribute".as_ptr() as *const u8) } {
        let set_attr: DwmSetWindowAttributeFn = unsafe { transmute(proc) };
        let dark: i32 = 1;
        let corner: i32 = DWMWCP_ROUND_VAL;
        let border_col: COLORREF = COL_BORDER;
        unsafe {
            let _ = set_attr(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR,
                &dark as *const i32 as *const _,
                size_of::<i32>() as u32,
            );
            let _ = set_attr(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE_ATTR,
                &corner as *const i32 as *const _,
                size_of::<i32>() as u32,
            );
            let _ = set_attr(
                hwnd,
                DWMWA_BORDER_COLOR_ATTR,
                &border_col as *const COLORREF as *const _,
                size_of::<COLORREF>() as u32,
            );
        }
    }
    unsafe {
        FreeLibrary(hmod);
    }
}

/// Dynamically load `comdlg32.dll` only when the user clicks Browse, then unload immediately.
unsafe fn dynamic_get_open_file_name(ofn: *mut OPENFILENAMEW) -> i32 {
    type GetOpenFileNameWFn = unsafe extern "system" fn(*mut OPENFILENAMEW) -> i32;

    let dll_w = to_wide("comdlg32.dll");
    let hmod = unsafe { LoadLibraryW(dll_w.as_ptr()) };
    if hmod.is_null() {
        return 0;
    }
    let res = if let Some(proc) =
        unsafe { GetProcAddress(hmod, c"GetOpenFileNameW".as_ptr() as *const u8) }
    {
        let open_fn: GetOpenFileNameWFn = unsafe { transmute(proc) };
        unsafe { open_fn(ofn) }
    } else {
        0
    };
    unsafe {
        FreeLibrary(hmod);
    }
    res
}

impl AppController {
    fn dpi(&self) -> u32 {
        if !self.main_hwnd.is_null() {
            let d = unsafe { GetDpiForWindow(self.main_hwnd) };
            if d >= 96 {
                return d;
            }
        }
        96
    }

    fn sc(&self, logical: i32) -> i32 {
        let dpi = self.dpi() as i32;
        (logical * dpi + 48) / 96
    }

    fn invalidate(&self) {
        if !self.main_hwnd.is_null() {
            unsafe {
                InvalidateRect(self.main_hwnd, null(), 0);
            }
        }
    }

    fn show_or_create_window(&mut self) {
        if !self.main_hwnd.is_null() {
            unsafe {
                ShowWindow(self.main_hwnd, SW_RESTORE);
                SetForegroundWindow(self.main_hwnd);
            }
            self.refresh_live_state(true);
            self.invalidate();
            return;
        }

        let (x, y, w, h) = if let Some(r) = self.last_window_rect {
            r
        } else {
            let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
            let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
            let w = 460;
            let h = 580;
            (((sw - w) / 2).max(40), ((sh - h) / 2).max(40), w, h)
        };

        let class_w = to_wide(MAIN_WINDOW_CLASS);
        let title_w = to_wide("ow-switch");

        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                self.hinstance,
                null(),
            )
        };
        if hwnd.is_null() {
            return;
        }

        self.main_hwnd = hwnd;
        let ptr = self as *mut AppController as isize;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
            apply_dwm_attributes(hwnd);
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }

        let dpi = self.dpi();
        self.fonts = Some(FontSet::new(dpi));
        if self.last_window_rect.is_none() && dpi > 96 {
            let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
            let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
            let scaled_w = self.sc(460);
            let scaled_h = self.sc(580);
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    ((sw - scaled_w) / 2).max(40),
                    ((sh - scaled_h) / 2).max(40),
                    scaled_w,
                    scaled_h,
                    SWP_NOZORDER,
                );
            }
        }

        self.sync_native_edits();
        self.refresh_live_state(true);

        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
        self.invalidate();
    }

    fn hide_window_to_tray(&mut self) {
        if self.main_hwnd.is_null() {
            return;
        }
        // Remember last window bounds before destroying
        let mut r: RECT = unsafe { zeroed() };
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(self.main_hwnd, &mut r) } != 0 {
            self.last_window_rect = Some((r.left, r.top, r.right - r.left, r.bottom - r.top));
        }

        self.modal = None;
        self.confirm_delete_id = None;
        self.hover_pos = None;
        self.hitboxes.clear();
        self.row_hits.clear();
        self.destroy_native_edits();

        let hwnd = self.main_hwnd;
        self.main_hwnd = null_mut();
        unsafe {
            KillTimer(hwnd, TOAST_TIMER_ID);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
        }
        // Free all GDI fonts & brushes while hidden in tray
        self.fonts = None;
        trim_working_set();
    }

    fn quit_application(&mut self) {
        if !self.main_hwnd.is_null() {
            let hwnd = self.main_hwnd;
            self.main_hwnd = null_mut();
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DestroyWindow(hwnd);
            }
        }
        self.fonts = None;
        unsafe {
            PostQuitMessage(0);
        }
    }

    fn destroy_native_edits(&mut self) {
        self.suppress_edit_change = true;
        for slot in [
            &mut self.edit_exe_hwnd,
            &mut self.edit_name_hwnd,
            &mut self.edit_note_hwnd,
        ] {
            let old = *slot;
            *slot = null_mut();
            if !old.is_null() {
                unsafe {
                    DestroyWindow(old);
                }
            }
        }
        self.suppress_edit_change = false;
    }

    fn create_edit_box(&self, id: usize, text: &str, font: HFONT) -> HWND {
        let edit_w = to_wide("EDIT");
        let text_w = to_wide(text);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                edit_w.as_ptr(),
                text_w.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                self.sc(320),
                self.sc(22),
                self.main_hwnd,
                id as _,
                self.hinstance,
                null(),
            )
        };
        if !hwnd.is_null() && !font.is_null() {
            unsafe {
                SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
            }
        }
        hwnd
    }

    fn sync_native_edits(&mut self) {
        if self.main_hwnd.is_null() {
            return;
        }
        let mono_font = self.fonts.as_ref().map(|f| f.mono_11).unwrap_or(null_mut());
        let body_font = self.fonts.as_ref().map(|f| f.body_13).unwrap_or(null_mut());

        // Settings exe edit box
        let need_exe = self.view == ActiveView::Settings && self.modal.is_none();
        if need_exe && self.edit_exe_hwnd.is_null() {
            self.suppress_edit_change = true;
            self.edit_exe_hwnd =
                self.create_edit_box(ID_EDIT_EXE, &self.settings.overwatch_exe_path, mono_font);
            self.suppress_edit_change = false;
        } else if !need_exe && !self.edit_exe_hwnd.is_null() {
            self.suppress_edit_change = true;
            let old = self.edit_exe_hwnd;
            self.edit_exe_hwnd = null_mut();
            unsafe {
                DestroyWindow(old);
            }
            self.suppress_edit_change = false;
        }

        // Modal Name & Note edit boxes
        if self.modal.is_none() {
            if !self.edit_name_hwnd.is_null() {
                unsafe {
                    DestroyWindow(self.edit_name_hwnd);
                }
                self.edit_name_hwnd = null_mut();
            }
            if !self.edit_note_hwnd.is_null() {
                unsafe {
                    DestroyWindow(self.edit_note_hwnd);
                }
                self.edit_note_hwnd = null_mut();
            }
        } else if self.edit_name_hwnd.is_null() {
            let (init_name, init_note) = match &self.modal {
                Some(ModalState::SaveCurrent {
                    duplicate_id: None, ..
                }) => self.detect_fresh_battletag_suggestion().unwrap_or_default(),
                Some(ModalState::EditProfile { id }) => self
                    .profiles
                    .iter()
                    .find(|p| p.id == *id)
                    .map(|p| (p.name.clone(), p.note.clone()))
                    .unwrap_or_default(),
                _ => (String::new(), String::new()),
            };
            self.edit_name_hwnd = self.create_edit_box(ID_EDIT_NAME, &init_name, body_font);
            self.edit_note_hwnd = self.create_edit_box(ID_EDIT_NOTE, &init_note, body_font);
            if !self.edit_name_hwnd.is_null() {
                unsafe {
                    SetFocus(self.edit_name_hwnd);
                    SendSelectAll(self.edit_name_hwnd);
                }
            }
        }
    }

    fn read_edit_text(hwnd: HWND) -> String {
        if hwnd.is_null() {
            return String::new();
        }
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied <= 0 {
                return String::new();
            }
            winfs::from_wide(&buf[..copied as usize])
        }
    }

    fn show_toast(&mut self, message: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            message: message.into(),
            kind,
            created_at_ms: time::now_ticks_ms(),
        });
        if !self.main_hwnd.is_null() {
            unsafe {
                SetTimer(self.main_hwnd, TOAST_TIMER_ID, TOAST_DURATION_MS, None);
            }
            self.invalidate();
        }
    }

    fn has_new_alert_toast(&self, prev: Option<u64>) -> bool {
        let Some(t) = self.toast.as_ref() else {
            return false;
        };
        let is_new = prev.is_none_or(|p| t.created_at_ms > p);
        is_new && matches!(t.kind, ToastKind::Warning | ToastKind::Error)
    }

    fn refresh_process_state(&mut self) {
        if let Ok(running) = process::is_overwatch_running() {
            self.overwatch_running = running;
        }
    }

    fn refresh_live_state(&mut self, allow_auto_capture: bool) {
        self.refresh_process_state();
        self.live_status = match registry::inspect_live_web_token() {
            Ok(Some(info)) => {
                if let Some(matched) = self
                    .profiles
                    .iter()
                    .find(|p| p.token_sha256 == info.sha256)
                {
                    LiveStatus::Matched {
                        profile_id: matched.id,
                        info,
                    }
                } else {
                    LiveStatus::Unsaved(info)
                }
            }
            Ok(None) => LiveStatus::SignedOut,
            Err(err) => LiveStatus::Error(err),
        };
        if !matches!(self.live_status, LiveStatus::Unsaved(_)) {
            self.confirm_clear_unsaved = false;
            self.pending_launch_after_clear = false;
        }
        match &self.live_status {
            LiveStatus::Unsaved(info) => {
                if self.suppressed_auto_capture_hash != Some(info.sha256) {
                    self.suppressed_auto_capture_hash = None;
                }
            }
            _ => {
                self.suppressed_auto_capture_hash = None;
            }
        }
        if allow_auto_capture {
            self.maybe_auto_capture();
        }
        if self.reg_watcher.event_handle().is_none() {
            self.reg_watcher.arm();
        }
        self.sync_tray_tooltip();
        self.invalidate();
    }

    fn sync_tray_tooltip(&self) {
        let tip = match &self.live_status {
            LiveStatus::Matched { profile_id, .. } => {
                let name = self
                    .profiles
                    .iter()
                    .find(|p| p.id == *profile_id)
                    .map(|p| p.name.as_str())
                    .unwrap_or("Active");
                format!("ow-switch - {name}")
            }
            LiveStatus::Unsaved(_) => "ow-switch - Unsaved session".to_owned(),
            LiveStatus::SignedOut => "ow-switch - Signed out".to_owned(),
            LiveStatus::Error(_) => "ow-switch".to_owned(),
        };
        tray::add_or_update_tray_icon(self.tray_hwnd, self.hicon, &tip, false);
    }

    fn tray_accounts(&self) -> Vec<TrayAccountItem> {
        let active_id = match &self.live_status {
            LiveStatus::Matched { profile_id, .. } => Some(*profile_id),
            _ => None,
        };
        self.profiles
            .iter()
            .map(|p| TrayAccountItem {
                id: p.id,
                name: p.name.clone(),
                is_active: active_id == Some(p.id),
            })
            .collect()
    }

    fn detect_fresh_battletag_suggestion(&self) -> Option<(String, String)> {
        let detected = bnet_cache::detect_latest_battletag()?;
        if !detected.is_recent_secs(BNET_CACHE_FRESH_WINDOW_SECS) {
            return None;
        }
        let name_taken = self
            .profiles
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&detected.display_name));
        if !name_taken {
            return Some((detected.display_name, detected.discriminator));
        }
        if detected.is_recent_secs(BNET_CACHE_IMMEDIATE_WINDOW_SECS) {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{} ({suffix})", detected.display_name);
                if !self
                    .profiles
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&candidate))
                {
                    return Some((candidate, detected.discriminator));
                }
                suffix += 1;
            }
        }
        None
    }

    fn next_fallback_account_name(&self) -> String {
        let mut n = self.profiles.len() + 1;
        loop {
            let candidate = format!("Account {n}");
            if !self
                .profiles
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
            n += 1;
        }
    }

    fn alloc_profile_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    fn save_store_snapshot(&self, settings: &Settings, next_id: u64, profiles: &[Profile]) -> Result<(), String> {
        match &self.storage {
            Ok(store) => store.save(&StoreData {
                settings: settings.clone(),
                next_id,
                profiles: profiles.to_vec(),
            }),
            Err(err) => Err(err.clone()),
        }
    }

    fn maybe_auto_capture(&mut self) {
        if !self.settings.auto_capture || self.modal.is_some() || self.storage.is_err() {
            return;
        }
        let LiveStatus::Unsaved(info) = &self.live_status else {
            return;
        };
        if self.suppressed_auto_capture_hash == Some(info.sha256) {
            return;
        }

        let (name, note, from_bnet) = match self.detect_fresh_battletag_suggestion() {
            Some((name, note)) => (name, note, true),
            None => (self.next_fallback_account_name(), String::new(), false),
        };

        let Ok(Some(live_blob)) = registry::read_web_token() else {
            return;
        };
        let sha = live_blob.sha256();
        if self.profiles.iter().any(|p| p.token_sha256 == sha) {
            return;
        }

        let identity_bytes = if self.settings.snapshot_identity {
            registry::read_identity()
                .ok()
                .flatten()
                .map(|b| b.as_bytes().to_vec())
        } else {
            None
        };

        let id = self.alloc_profile_id();
        let profile = Profile::new(
            id,
            name.clone(),
            note.clone(),
            live_blob.as_bytes().to_vec(),
            identity_bytes,
        );

        let mut next = self.profiles.clone();
        next.push(profile);
        if self
            .save_store_snapshot(&self.settings, self.next_id, &next)
            .is_ok()
        {
            self.profiles = next;
            self.refresh_live_state(false);
            let msg = if from_bnet && !note.is_empty() {
                format!("Auto-saved \"{name}\" ({note})")
            } else if from_bnet {
                format!("Auto-saved \"{name}\"")
            } else {
                format!("Auto-saved \"{name}\", click Edit to rename")
            };
            self.show_toast(msg, ToastKind::Success);
        }
    }

    fn ensure_overwatch_closed(&mut self) -> bool {
        self.refresh_process_state();
        if !self.overwatch_running {
            return true;
        }
        if self.settings.force_close_on_switch {
            match process::terminate_overwatch() {
                Ok(_) => {
                    self.refresh_process_state();
                    if !self.overwatch_running {
                        return true;
                    }
                    self.show_toast(
                        "Overwatch.exe is still running, close it manually",
                        ToastKind::Warning,
                    );
                    false
                }
                Err(err) => {
                    self.show_toast(err, ToastKind::Error);
                    false
                }
            }
        } else {
            self.show_toast(
                "Overwatch.exe is still running, close it first",
                ToastKind::Warning,
            );
            false
        }
    }

    fn open_save_modal(&mut self) {
        self.refresh_live_state(false);
        let live_info = match &self.live_status {
            LiveStatus::Matched { info, .. } | LiveStatus::Unsaved(info) => *info,
            LiveStatus::SignedOut => {
                self.show_toast("No active WEB_TOKEN found", ToastKind::Warning);
                return;
            }
            LiveStatus::Error(err) => {
                self.show_toast(err.clone(), ToastKind::Error);
                return;
            }
        };

        let identity_len = if self.settings.snapshot_identity {
            registry::read_identity()
                .ok()
                .flatten()
                .map(|blob| blob.len())
        } else {
            None
        };

        let existing = self
            .profiles
            .iter()
            .find(|p| p.token_sha256 == live_info.sha256);

        self.modal = Some(ModalState::SaveCurrent {
            live_info,
            identity_len,
            duplicate_name: existing.map(|p| p.name.clone()),
            duplicate_id: existing.map(|p| p.id),
        });
        self.sync_native_edits();
        self.invalidate();
    }

    fn open_edit_modal(&mut self, id: u64) {
        if self.profiles.iter().any(|p| p.id == id) {
            self.modal = Some(ModalState::EditProfile { id });
            self.sync_native_edits();
            self.invalidate();
        }
    }

    fn close_modal(&mut self) {
        self.modal = None;
        self.sync_native_edits();
        self.invalidate();
    }

    fn submit_modal(&mut self) {
        let name = Self::read_edit_text(self.edit_name_hwnd).trim().to_owned();
        let note = Self::read_edit_text(self.edit_note_hwnd).trim().to_owned();
        if name.is_empty() {
            self.show_toast("Enter an account name first", ToastKind::Warning);
            return;
        }

        match self.modal.clone() {
            Some(ModalState::SaveCurrent { .. }) => self.commit_save_current(name, note),
            Some(ModalState::EditProfile { id }) => self.commit_edit_profile(id, name, note),
            None => {}
        }
    }

    fn commit_save_current(&mut self, name: String, note: String) {
        let live_blob = match registry::read_web_token() {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                self.show_toast("WEB_TOKEN disappeared before saving", ToastKind::Warning);
                self.close_modal();
                self.refresh_live_state(false);
                return;
            }
            Err(err) => {
                self.show_toast(err, ToastKind::Error);
                return;
            }
        };

        let identity_bytes = if self.settings.snapshot_identity {
            registry::read_identity()
                .ok()
                .flatten()
                .map(|b| b.as_bytes().to_vec())
        } else {
            None
        };

        let id = self.alloc_profile_id();
        let profile = Profile::new(
            id,
            name.clone(),
            note,
            live_blob.as_bytes().to_vec(),
            identity_bytes,
        );

        let mut next = self.profiles.clone();
        next.push(profile);
        match self.save_store_snapshot(&self.settings, self.next_id, &next) {
            Ok(()) => {
                self.profiles = next;
                self.close_modal();
                self.refresh_live_state(false);
                self.show_toast(format!("Saved \"{name}\""), ToastKind::Success);
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn commit_edit_profile(&mut self, id: u64, name: String, note: String) {
        let Some(idx) = self.profiles.iter().position(|p| p.id == id) else {
            self.close_modal();
            return;
        };
        let mut next = self.profiles.clone();
        next[idx].name = name.clone();
        next[idx].note = note;

        match self.save_store_snapshot(&self.settings, self.next_id, &next) {
            Ok(()) => {
                self.profiles = next;
                self.close_modal();
                self.sync_tray_tooltip();
                self.show_toast(format!("Updated \"{name}\""), ToastKind::Success);
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn refresh_profile_token(&mut self, profile_id: u64) {
        let Some(idx) = self.profiles.iter().position(|p| p.id == profile_id) else {
            return;
        };
        let live_blob = match registry::read_web_token() {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                self.show_toast("No live WEB_TOKEN in registry", ToastKind::Warning);
                self.refresh_live_state(false);
                return;
            }
            Err(err) => {
                self.show_toast(err, ToastKind::Error);
                return;
            }
        };

        let identity_bytes = if self.settings.snapshot_identity {
            registry::read_identity()
                .ok()
                .flatten()
                .map(|b| b.as_bytes().to_vec())
        } else {
            None
        };

        let name = self.profiles[idx].name.clone();
        let mut next = self.profiles.clone();
        next[idx].token_sha256 = live_blob.sha256();
        next[idx].token_bytes = live_blob.as_bytes().to_vec();
        if self.settings.snapshot_identity {
            next[idx].identity_bytes = identity_bytes;
        }
        next[idx].touch_last_used();

        match self.save_store_snapshot(&self.settings, self.next_id, &next) {
            Ok(()) => {
                self.profiles = next;
                self.close_modal();
                self.refresh_live_state(false);
                self.show_toast(format!("Refreshed \"{name}\""), ToastKind::Success);
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn reorder_profile(&mut self, from: usize, to: usize) {
        if from >= self.profiles.len() || to >= self.profiles.len() || from == to {
            return;
        }
        let mut next = self.profiles.clone();
        next.swap(from, to);
        match self.save_store_snapshot(&self.settings, self.next_id, &next) {
            Ok(()) => {
                self.profiles = next;
                self.invalidate();
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn delete_profile(&mut self, profile_id: u64) {
        let Some(idx) = self.profiles.iter().position(|p| p.id == profile_id) else {
            self.confirm_delete_id = None;
            return;
        };
        let removed_name = self.profiles[idx].name.clone();
        let removed_hash = self.profiles[idx].token_sha256;

        let mut next = self.profiles.clone();
        next.remove(idx);

        match self.save_store_snapshot(&self.settings, self.next_id, &next) {
            Ok(()) => {
                self.profiles = next;
                self.confirm_delete_id = None;
                self.suppressed_auto_capture_hash = Some(removed_hash);
                self.refresh_live_state(false);
                self.show_toast(format!("Deleted \"{removed_name}\""), ToastKind::Success);
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn switch_to_profile(&mut self, profile_id: u64, launch: bool) {
        if !self.ensure_overwatch_closed() {
            return;
        }
        let Some(idx) = self.profiles.iter().position(|p| p.id == profile_id) else {
            return;
        };
        let name = self.profiles[idx].name.clone();
        let token_bytes = self.profiles[idx].token_bytes.clone();
        let identity_bytes = if self.settings.snapshot_identity {
            self.profiles[idx].identity_bytes.clone()
        } else {
            None
        };

        if let Err(err) = registry::write_web_token(&token_bytes) {
            self.show_toast(err, ToastKind::Error);
            return;
        }

        if self.settings.snapshot_identity
            && let Some(id_bytes) = identity_bytes
            && let Err(err) = registry::write_identity(&id_bytes)
        {
            self.show_toast(err, ToastKind::Warning);
        }

        let mut next = self.profiles.clone();
        next[idx].touch_last_used();
        if self
            .save_store_snapshot(&self.settings, self.next_id, &next)
            .is_ok()
        {
            self.profiles = next;
        }

        self.refresh_live_state(false);

        if launch {
            self.launch_overwatch_with_message(format!(
                "Switched to \"{name}\", launching Overwatch"
            ));
        } else {
            self.show_toast(format!("Switched to \"{name}\""), ToastKind::Success);
        }
    }

    fn launch_overwatch_with_message(&mut self, success_msg: String) {
        let exe = self
            .settings
            .overwatch_exe_path
            .trim()
            .trim_matches('"')
            .to_owned();
        match process::launch_overwatch(&exe) {
            Ok(()) => {
                self.show_toast(success_msg, ToastKind::Success);
                if self.settings.close_after_launch {
                    if self.settings.minimize_to_tray {
                        self.hide_window_to_tray();
                    } else {
                        self.quit_application();
                    }
                }
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn clear_web_token(&mut self, force_unsaved: bool, launch_after: bool) {
        if !self.ensure_overwatch_closed() {
            return;
        }
        if !force_unsaved && matches!(self.live_status, LiveStatus::Unsaved(_)) {
            self.confirm_clear_unsaved = true;
            self.pending_launch_after_clear = launch_after;
            self.invalidate();
            return;
        }

        self.confirm_clear_unsaved = false;
        self.pending_launch_after_clear = false;
        match registry::delete_web_token() {
            Ok(existed) => {
                if self.settings.snapshot_identity {
                    let _ = registry::delete_identity();
                }
                self.refresh_live_state(false);
                if launch_after {
                    self.launch_overwatch_with_message(
                        "Cleared token, launching Overwatch to sign in".to_owned(),
                    );
                } else if existed {
                    self.show_toast("Signed out", ToastKind::Success);
                } else {
                    self.show_toast("Already signed out", ToastKind::Success);
                }
            }
            Err(err) => self.show_toast(err, ToastKind::Error),
        }
    }

    fn persist_settings(&mut self) {
        if let Err(err) = self.save_store_snapshot(&self.settings, self.next_id, &self.profiles) {
            self.show_toast(err, ToastKind::Error);
        }
    }

    fn pick_overwatch_exe(&mut self) {
        let mut file_buf = [0u16; 1024];
        let filter_w: Vec<u16> = "Executable (*.exe)\0*.exe\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title_w = to_wide("Select Overwatch.exe");
        let init_dir_w = winfs::parent_dir(self.settings.overwatch_exe_path.trim())
            .filter(|p| winfs::is_dir(p))
            .map(|p| to_wide(&p));

        let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = self.main_hwnd;
        ofn.lpstrFilter = filter_w.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title_w.as_ptr();
        if let Some(ref d) = init_dir_w {
            ofn.lpstrInitialDir = d.as_ptr();
        }
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

        let ok = unsafe { dynamic_get_open_file_name(&mut ofn) };
        if ok != 0 {
            let picked = winfs::from_wide(&file_buf);
            self.settings.overwatch_exe_path = picked.clone();
            if !self.edit_exe_hwnd.is_null() {
                self.suppress_edit_change = true;
                let w = to_wide(&picked);
                unsafe {
                    SetWindowTextW(self.edit_exe_hwnd, w.as_ptr());
                }
                self.suppress_edit_change = false;
            }
            self.persist_settings();
            self.invalidate();
        }
    }

    fn handle_tray_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::ShowWindow => self.show_or_create_window(),
            TrayAction::SwitchAndLaunch(id) => {
                let prev = self.toast.as_ref().map(|t| t.created_at_ms);
                let is_active = matches!(
                    &self.live_status,
                    LiveStatus::Matched { profile_id, .. } if *profile_id == id
                );
                if is_active {
                    if let Some(p) = self.profiles.iter().find(|p| p.id == id) {
                        let name = p.name.clone();
                        self.launch_overwatch_with_message(format!(
                            "Launching Overwatch as \"{name}\""
                        ));
                    }
                } else {
                    self.switch_to_profile(id, true);
                }
                if self.has_new_alert_toast(prev) {
                    self.show_or_create_window();
                }
            }
            TrayAction::LoginNew => {
                let prev = self.toast.as_ref().map(|t| t.created_at_ms);
                self.clear_web_token(false, true);
                if self.confirm_clear_unsaved || self.has_new_alert_toast(prev) {
                    self.show_or_create_window();
                }
            }
            TrayAction::SignOut => {
                let prev = self.toast.as_ref().map(|t| t.created_at_ms);
                self.clear_web_token(false, false);
                if self.confirm_clear_unsaved || self.has_new_alert_toast(prev) {
                    self.show_or_create_window();
                }
            }
            TrayAction::Quit => self.quit_application(),
        }
    }

    fn execute_action(&mut self, action: Action) {
        match action {
            Action::ToggleSettings => {
                self.view = match self.view {
                    ActiveView::Accounts => ActiveView::Settings,
                    ActiveView::Settings => ActiveView::Accounts,
                };
                self.scroll_y = 0;
                self.confirm_delete_id = None;
                self.confirm_clear_unsaved = false;
                self.sync_native_edits();
                self.invalidate();
            }
            Action::MinimizeWindow => {
                if !self.main_hwnd.is_null() {
                    unsafe {
                        ShowWindow(self.main_hwnd, SW_MINIMIZE);
                    }
                }
            }
            Action::CloseWindow => {
                if self.settings.minimize_to_tray {
                    self.hide_window_to_tray();
                } else {
                    self.quit_application();
                }
            }
            Action::RetryRegistry => self.refresh_live_state(true),
            Action::OpenSaveModal => self.open_save_modal(),
            Action::LoginNew => self.clear_web_token(false, true),
            Action::SignOut => self.clear_web_token(false, false),
            Action::ForceCloseOverwatch => match process::terminate_overwatch() {
                Ok(true) => {
                    self.refresh_live_state(true);
                    self.show_toast("Force-closed Overwatch.exe", ToastKind::Success);
                }
                Ok(false) => {
                    self.refresh_live_state(true);
                }
                Err(err) => self.show_toast(err, ToastKind::Error),
            },
            Action::RecheckOverwatch => self.refresh_live_state(true),
            Action::ConfirmClearUnsaved => {
                let launch = self.pending_launch_after_clear;
                self.clear_web_token(true, launch);
            }
            Action::CancelClearUnsaved => {
                self.confirm_clear_unsaved = false;
                self.pending_launch_after_clear = false;
                self.invalidate();
            }
            Action::LaunchActive(name) => {
                self.launch_overwatch_with_message(format!("Launching Overwatch as \"{name}\""));
            }
            Action::SwitchProfile { id, launch } => self.switch_to_profile(id, launch),
            Action::RefreshProfile(id) => self.refresh_profile_token(id),
            Action::EditProfile(id) => self.open_edit_modal(id),
            Action::RequestDelete(id) => {
                if self.confirm_delete_id == Some(id) {
                    self.confirm_delete_id = None;
                } else {
                    self.confirm_delete_id = Some(id);
                }
                self.invalidate();
            }
            Action::ConfirmDelete(id) => self.delete_profile(id),
            Action::CancelDelete => {
                self.confirm_delete_id = None;
                self.invalidate();
            }
            Action::BrowseExe => self.pick_overwatch_exe(),
            Action::ToggleAutoCapture => {
                self.settings.auto_capture = !self.settings.auto_capture;
                if self.settings.auto_capture {
                    self.suppressed_auto_capture_hash = None;
                }
                self.persist_settings();
                if self.settings.auto_capture {
                    self.maybe_auto_capture();
                }
                self.invalidate();
            }
            Action::ToggleMinimizeToTray => {
                self.settings.minimize_to_tray = !self.settings.minimize_to_tray;
                self.persist_settings();
                self.invalidate();
            }
            Action::ToggleStartWithWindows => {
                let next = !self.start_with_windows;
                match registry::set_start_with_windows(next) {
                    Ok(()) => self.start_with_windows = next,
                    Err(err) => self.show_toast(err, ToastKind::Error),
                }
                self.invalidate();
            }
            Action::ToggleLaunchOnSwitch => {
                self.settings.launch_on_switch = !self.settings.launch_on_switch;
                self.persist_settings();
                self.invalidate();
            }
            Action::ToggleForceCloseOnSwitch => {
                self.settings.force_close_on_switch = !self.settings.force_close_on_switch;
                self.persist_settings();
                self.invalidate();
            }
            Action::ToggleCloseAfterLaunch => {
                self.settings.close_after_launch = !self.settings.close_after_launch;
                self.persist_settings();
                self.invalidate();
            }
            Action::ToggleSnapshotIdentity => {
                self.settings.snapshot_identity = !self.settings.snapshot_identity;
                self.persist_settings();
                self.invalidate();
            }
            Action::OpenDataFolder => {
                if let Ok(store) = &self.storage {
                    let p = store.root_dir().to_owned();
                    if let Err(err) = process::open_folder_in_explorer(&p) {
                        self.show_toast(err, ToastKind::Error);
                    }
                }
            }
            Action::ModalCancel => self.close_modal(),
            Action::ModalSubmit => self.submit_modal(),
            Action::ModalOverwriteDup(id) => self.refresh_profile_token(id),
            Action::DismissToast => {
                self.toast = None;
                self.invalidate();
            }
        }
    }

    fn show_row_context_menu(&mut self, row: &RowHit) {
        let has_live = matches!(
            self.live_status,
            LiveStatus::Matched { .. } | LiveStatus::Unsaved(_)
        );
        let total = self.profiles.len();
        let blocked_by_ow = self.overwatch_running && !self.settings.force_close_on_switch;

        const C_SW_LAUNCH: u32 = 1;
        const C_SW_ONLY: u32 = 2;
        const C_UP: u32 = 3;
        const C_DOWN: u32 = 4;
        const C_EDIT: u32 = 5;
        const C_REFRESH: u32 = 6;
        const C_DELETE: u32 = 7;

        let cmd = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let disabled = if blocked_by_ow { MF_GRAYED } else { 0 };
            if !row.is_active {
                let s1 = to_wide("Switch & Launch");
                AppendMenuW(menu, MF_STRING | disabled, C_SW_LAUNCH as usize, s1.as_ptr());
                let s2 = to_wide("Switch token only");
                AppendMenuW(menu, MF_STRING | disabled, C_SW_ONLY as usize, s2.as_ptr());
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            let up_f = if row.index == 0 { MF_GRAYED } else { 0 };
            let dn_f = if row.index + 1 >= total { MF_GRAYED } else { 0 };
            let s_up = to_wide("Move up");
            AppendMenuW(menu, MF_STRING | up_f, C_UP as usize, s_up.as_ptr());
            let s_dn = to_wide("Move down");
            AppendMenuW(menu, MF_STRING | dn_f, C_DOWN as usize, s_dn.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            let s_ed = to_wide("Edit");
            AppendMenuW(menu, MF_STRING, C_EDIT as usize, s_ed.as_ptr());
            let rf_f = if has_live { 0 } else { MF_GRAYED };
            let s_rf = to_wide("Refresh token");
            AppendMenuW(menu, MF_STRING | rf_f, C_REFRESH as usize, s_rf.as_ptr());
            let s_dl = to_wide("Delete");
            AppendMenuW(menu, MF_STRING, C_DELETE as usize, s_dl.as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.main_hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.main_hwnd,
                null(),
            ) as u32;
            PostMessageW(self.main_hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            chosen
        };

        match cmd {
            C_SW_LAUNCH => self.switch_to_profile(row.profile_id, true),
            C_SW_ONLY => self.switch_to_profile(row.profile_id, false),
            C_UP if row.index > 0 => self.reorder_profile(row.index, row.index - 1),
            C_DOWN => self.reorder_profile(row.index, row.index + 1),
            C_EDIT => self.open_edit_modal(row.profile_id),
            C_REFRESH => self.refresh_profile_token(row.profile_id),
            C_DELETE => {
                self.confirm_delete_id = Some(row.profile_id);
                self.invalidate();
            }
            _ => {}
        }
    }

    fn paint(&mut self, hdc: HDC) {
        let mut client: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.main_hwnd, &mut client);
        }
        let cw = (client.right - client.left).max(1);
        let ch = (client.bottom - client.top).max(1);

        let dpi = self.dpi();
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            self.fonts = Some(FontSet::new(dpi));
        }

        // Off-screen backbuffer (zero flicker)
        let mem_dc = unsafe { CreateCompatibleDC(hdc) };
        let bmp = unsafe { CreateCompatibleBitmap(hdc, cw, ch) };
        let old_bmp = unsafe { SelectObject(mem_dc, bmp as _) };

        self.hitboxes.clear();
        self.row_hits.clear();

        unsafe {
            SetBkMode(mem_dc, TRANSPARENT as i32);
        }

        // Fill window background
        fill_solid(mem_dc, client, COL_BG);

        // Title bar (40px logical)
        let title_h = self.sc(40);
        self.paint_title_bar(mem_dc, cw, title_h);

        // Content region below title bar
        let pad = self.sc(14);
        let content_rect = RECT {
            left: pad,
            top: title_h + pad,
            right: cw - pad,
            bottom: ch - pad,
        };

        match self.view {
            ActiveView::Accounts => self.paint_accounts_view(mem_dc, content_rect),
            ActiveView::Settings => self.paint_settings_view(mem_dc, content_rect),
        }

        // Modal overlay (replaces active hitboxes while open so background isn't clickable)
        if self.modal.is_some() {
            self.paint_modal(mem_dc, cw, ch);
        }

        // Bottom inline toast
        self.paint_toast(mem_dc, cw, ch);

        // Crisp 1px outer border
        draw_rect_border(mem_dc, RECT { left: 0, top: 0, right: cw, bottom: ch }, COL_BORDER_SUBTLE);

        unsafe {
            BitBlt(hdc, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp as _);
            DeleteDC(mem_dc);
        }
    }

    fn is_hovered(&self, rect: RECT) -> bool {
        let Some((x, y)) = self.hover_pos else {
            return false;
        };
        x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
    }

    fn push_hitbox(&mut self, rect: RECT, action: Action, enabled: bool) {
        self.hitboxes.push(HitBox {
            rect,
            action,
            enabled,
            hand_cursor: enabled,
        });
    }

    fn paint_title_bar(&mut self, dc: HDC, cw: i32, h: i32) {
        let Some(fonts) = self.fonts.as_ref() else {
            return;
        };
        let pad = self.sc(14);
        draw_text(
            dc,
            "ow-switch",
            RECT {
                left: pad,
                top: 0,
                right: cw - self.sc(110),
                bottom: h,
            },
            fonts.semibold_13,
            COL_TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let btn_sz = self.sc(26);
        let gap = self.sc(4);
        let top = (h - btn_sz) / 2;
        let close_r = RECT {
            left: cw - self.sc(8) - btn_sz,
            top,
            right: cw - self.sc(8),
            bottom: top + btn_sz,
        };
        let min_r = RECT {
            left: close_r.left - gap - btn_sz,
            top,
            right: close_r.left - gap,
            bottom: top + btn_sz,
        };
        let set_r = RECT {
            left: min_r.left - gap - btn_sz,
            top,
            right: min_r.left - gap,
            bottom: top + btn_sz,
        };
        self.title_buttons_left = set_r.left;

        let in_settings = self.view == ActiveView::Settings;
        self.paint_icon_btn(dc, set_r, IconKind::Settings, in_settings, false, true, Action::ToggleSettings);
        self.paint_icon_btn(dc, min_r, IconKind::Minimize, false, false, true, Action::MinimizeWindow);
        self.paint_icon_btn(dc, close_r, IconKind::Close, false, true, true, Action::CloseWindow);

        draw_hline(dc, 0, cw, h - 1, COL_BORDER_SUBTLE);
    }

    fn paint_accounts_view(&mut self, dc: HDC, area: RECT) {
        let mut y = area.top;

        // Top bar (single clean row: status on left, actions on right)
        let bar_h = self.sc(28);
        self.paint_top_bar(dc, area.left, area.right, y, bar_h);
        y += bar_h;

        // Overwatch running warning banner
        if self.overwatch_running {
            y += self.sc(8);
            let bh = self.sc(38);
            let r = RECT {
                left: area.left,
                top: y,
                right: area.right,
                bottom: y + bh,
            };
            draw_rounded_box(dc, r, self.sc(6), COL_WARN_BG, COL_WARN_BORDER);
            let ic_r = RECT {
                left: r.left + self.sc(10),
                top: r.top + (bh - self.sc(14)) / 2,
                right: r.left + self.sc(24),
                bottom: r.top + (bh + self.sc(14)) / 2,
            };
            paint_icon(dc, ic_r, IconKind::Warning, COL_AMBER);

            let btn_h = self.sc(24);
            let btn_top = r.top + (bh - btn_h) / 2;
            let recheck_w = self.measure_button_w("Recheck", false);
            let recheck_r = RECT {
                left: r.right - self.sc(8) - recheck_w,
                top: btn_top,
                right: r.right - self.sc(8),
                bottom: btn_top + btn_h,
            };
            let kill_w = self.measure_button_w("Force Close", false);
            let kill_r = RECT {
                left: recheck_r.left - self.sc(6) - kill_w,
                top: btn_top,
                right: recheck_r.left - self.sc(6),
                bottom: btn_top + btn_h,
            };
            if let Some(fonts) = self.fonts.as_ref() {
                let banner_msg = if self.settings.force_close_on_switch {
                    "Overwatch.exe is running"
                } else {
                    "Overwatch.exe is running, close it first."
                };
                draw_text(
                    dc,
                    banner_msg,
                    RECT {
                        left: ic_r.right + self.sc(8),
                        top: r.top,
                        right: kill_r.left - self.sc(8),
                        bottom: r.bottom,
                    },
                    fonts.small_12,
                    COL_AMBER,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            self.paint_button(dc, kill_r, "Force Close", None, BtnStyle::Danger, true, Action::ForceCloseOverwatch);
            self.paint_button(dc, recheck_r, "Recheck", None, BtnStyle::Secondary, true, Action::RecheckOverwatch);
            y += bh;
        }

        // Unsaved clear confirmation banner
        if self.confirm_clear_unsaved {
            y += self.sc(8);
            let bh = self.sc(38);
            let r = RECT {
                left: area.left,
                top: y,
                right: area.right,
                bottom: y + bh,
            };
            draw_rounded_box(dc, r, self.sc(6), COL_DANGER_BG, COL_DANGER_BORDER);

            let launch_after = self.pending_launch_after_clear;
            let confirm_lbl = if launch_after { "Clear & Launch" } else { "Clear" };
            let confirm_w = self.measure_button_w(confirm_lbl, false);
            let cancel_w = self.measure_button_w("Cancel", false);
            let btn_h = self.sc(24);
            let bt = r.top + (bh - btn_h) / 2;

            let confirm_r = RECT {
                left: r.right - self.sc(8) - confirm_w,
                top: bt,
                right: r.right - self.sc(8),
                bottom: bt + btn_h,
            };
            let cancel_r = RECT {
                left: confirm_r.left - self.sc(6) - cancel_w,
                top: bt,
                right: confirm_r.left - self.sc(6),
                bottom: bt + btn_h,
            };

            if let Some(fonts) = self.fonts.as_ref() {
                draw_text(
                    dc,
                    "Session isn't saved. Clear anyway?",
                    RECT {
                        left: r.left + self.sc(10),
                        top: r.top,
                        right: cancel_r.left - self.sc(8),
                        bottom: r.bottom,
                    },
                    fonts.small_12,
                    COL_TEXT,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            self.paint_button(dc, cancel_r, "Cancel", None, BtnStyle::Secondary, true, Action::CancelClearUnsaved);
            self.paint_button(dc, confirm_r, confirm_lbl, None, BtnStyle::Danger, true, Action::ConfirmClearUnsaved);
            y += bh;
        }

        y += self.sc(12);

        if self.profiles.is_empty() {
            self.paint_empty_state(dc, area.left, area.right, y);
            self.max_scroll_y = 0;
            self.scroll_y = 0;
            return;
        }

        // Compute total scrollable height
        let row_h = self.sc(52);
        let confirm_extra = self.sc(34);
        let gap = self.sc(6);
        let mut total_h = 0;
        for (i, p) in self.profiles.iter().enumerate() {
            if i > 0 {
                total_h += gap;
            }
            total_h += row_h;
            if self.confirm_delete_id == Some(p.id) {
                total_h += confirm_extra;
            }
        }
        let list_viewport_h = (area.bottom - y).max(1);
        self.max_scroll_y = (total_h - list_viewport_h).max(0);
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll_y);

        // Clip drawing to the list viewport
        let clip_top = y;
        let clip_bot = area.bottom;
        let saved = unsafe { windows_sys::Win32::Graphics::Gdi::SaveDC(dc) };
        unsafe {
            windows_sys::Win32::Graphics::Gdi::IntersectClipRect(
                dc,
                area.left,
                clip_top,
                area.right,
                clip_bot,
            );
        }

        let active_id = match &self.live_status {
            LiveStatus::Matched { profile_id, .. } => Some(*profile_id),
            _ => None,
        };
        let has_live = matches!(
            self.live_status,
            LiveStatus::Matched { .. } | LiveStatus::Unsaved(_)
        );
        let profiles_snapshot = self.profiles.clone();
        let confirm_del = self.confirm_delete_id;

        let mut cur_y = y - self.scroll_y;
        let scrollbar_pad = if self.max_scroll_y > 0 { self.sc(8) } else { 0 };
        let row_right = area.right - scrollbar_pad;

        for (idx, profile) in profiles_snapshot.iter().enumerate() {
            let is_active = active_id == Some(profile.id);
            let is_del = confirm_del == Some(profile.id);
            let h = row_h + if is_del { confirm_extra } else { 0 };
            let r = RECT {
                left: area.left,
                top: cur_y,
                right: row_right,
                bottom: cur_y + h,
            };

            if r.bottom >= clip_top && r.top <= clip_bot {
                let hovered = self.modal.is_none() && self.is_hovered(r);
                let bg = if hovered { COL_ROW_HOVER } else { COL_ROW };
                let border = if is_active { COL_BORDER_HOVER } else { COL_BORDER_SUBTLE };
                draw_rounded_box(dc, r, self.sc(7), bg, border);

                self.row_hits.push(RowHit {
                    rect: r,
                    profile_id: profile.id,
                    index: idx,
                    is_active,
                });

                // Status dot
                let dot_x = r.left + self.sc(14);
                let dot_y = r.top + row_h / 2;
                let dot_rad = if is_active { self.sc(4) } else { self.sc(3) };
                fill_circle(
                    dc,
                    dot_x,
                    dot_y,
                    dot_rad,
                    if is_active { COL_GREEN } else { COL_BORDER },
                );

                // Right-side fixed controls (never jump on hover)
                let btn_h = self.sc(28);
                let btn_top = r.top + (row_h - btn_h) / 2;
                let can_swap = !self.overwatch_running || self.settings.force_close_on_switch;
                let (act_lbl, act_icon, act_style, act_enabled, act_cmd) = if is_active {
                    (
                        "Launch",
                        Some(IconKind::Play),
                        BtnStyle::Primary,
                        true,
                        Action::LaunchActive(profile.name.clone()),
                    )
                } else if self.settings.launch_on_switch {
                    (
                        "Launch",
                        Some(IconKind::Play),
                        BtnStyle::Secondary,
                        can_swap,
                        Action::SwitchProfile {
                            id: profile.id,
                            launch: true,
                        },
                    )
                } else {
                    (
                        "Switch",
                        Some(IconKind::SwitchArrows),
                        BtnStyle::Secondary,
                        can_swap,
                        Action::SwitchProfile {
                            id: profile.id,
                            launch: false,
                        },
                    )
                };

                let act_w = self.measure_button_w(act_lbl, act_icon.is_some());
                let act_r = RECT {
                    left: r.right - self.sc(10) - act_w,
                    top: btn_top,
                    right: r.right - self.sc(10),
                    bottom: btn_top + btn_h,
                };
                self.paint_button(dc, act_r, act_lbl, act_icon, act_style, act_enabled, act_cmd);

                let ic_sz = self.sc(24);
                let ic_top = r.top + (row_h - ic_sz) / 2;
                let ic_gap = self.sc(2);
                let del_r = RECT {
                    left: act_r.left - self.sc(6) - ic_sz,
                    top: ic_top,
                    right: act_r.left - self.sc(6),
                    bottom: ic_top + ic_sz,
                };
                let edit_r = RECT {
                    left: del_r.left - ic_gap - ic_sz,
                    top: ic_top,
                    right: del_r.left - ic_gap,
                    bottom: ic_top + ic_sz,
                };
                let ref_r = RECT {
                    left: edit_r.left - ic_gap - ic_sz,
                    top: ic_top,
                    right: edit_r.left - ic_gap,
                    bottom: ic_top + ic_sz,
                };

                self.paint_icon_btn(
                    dc,
                    ref_r,
                    IconKind::Refresh,
                    false,
                    false,
                    has_live,
                    Action::RefreshProfile(profile.id),
                );
                self.paint_icon_btn(
                    dc,
                    edit_r,
                    IconKind::Edit,
                    false,
                    false,
                    true,
                    Action::EditProfile(profile.id),
                );
                self.paint_icon_btn(
                    dc,
                    del_r,
                    IconKind::Trash,
                    is_del,
                    true,
                    true,
                    Action::RequestDelete(profile.id),
                );

                // Left text (name + note + metadata)
                let text_l = dot_x + self.sc(12);
                let text_r = (ref_r.left - self.sc(8)).max(text_l + self.sc(40));
                if let Some(fonts) = self.fonts.as_ref() {
                    let name_rect = RECT {
                        left: text_l,
                        top: r.top + self.sc(9),
                        right: text_r,
                        bottom: r.top + self.sc(27),
                    };
                    if profile.note.is_empty() {
                        draw_text(
                            dc,
                            &profile.name,
                            name_rect,
                            fonts.semibold_14,
                            COL_TEXT,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                    } else {
                        let name_w = measure_text_w(dc, &profile.name, fonts.semibold_14)
                            .min(text_r - text_l);
                        draw_text(
                            dc,
                            &profile.name,
                            RECT {
                                left: text_l,
                                top: name_rect.top,
                                right: text_l + name_w,
                                bottom: name_rect.bottom,
                            },
                            fonts.semibold_14,
                            COL_TEXT,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                        if text_l + name_w + self.sc(8) < text_r {
                            draw_text(
                                dc,
                                &profile.note,
                                RECT {
                                    left: text_l + name_w + self.sc(7),
                                    top: name_rect.top + self.sc(1),
                                    right: text_r,
                                    bottom: name_rect.bottom,
                                },
                                fonts.small_12,
                                COL_TEXT_MUTED,
                                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                            );
                        }
                    }

                    let meta = format!(
                        "{} · {}",
                        profile.formatted_last_used(),
                        profile.short_hash()
                    );
                    draw_text(
                        dc,
                        &meta,
                        RECT {
                            left: text_l,
                            top: r.top + self.sc(28),
                            right: text_r,
                            bottom: r.top + self.sc(44),
                        },
                        fonts.mono_11,
                        COL_TEXT_MUTED,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }

                // Inline delete confirmation row
                if is_del {
                    let sep_y = r.top + row_h;
                    draw_hline(dc, r.left + self.sc(10), r.right - self.sc(10), sep_y, COL_BORDER_SUBTLE);
                    let cb_h = self.sc(24);
                    let cb_top = sep_y + (confirm_extra - cb_h) / 2;
                    let del_w = self.measure_button_w("Delete", false);
                    let can_w = self.measure_button_w("Cancel", false);
                    let dr = RECT {
                        left: r.right - self.sc(10) - del_w,
                        top: cb_top,
                        right: r.right - self.sc(10),
                        bottom: cb_top + cb_h,
                    };
                    let cr = RECT {
                        left: dr.left - self.sc(6) - can_w,
                        top: cb_top,
                        right: dr.left - self.sc(6),
                        bottom: cb_top + cb_h,
                    };
                    if let Some(fonts) = self.fonts.as_ref() {
                        draw_text(
                            dc,
                            &format!("Delete \"{}\"?", profile.name),
                            RECT {
                                left: r.left + self.sc(12),
                                top: sep_y,
                                right: cr.left - self.sc(8),
                                bottom: r.bottom,
                            },
                            fonts.small_12,
                            COL_TEXT_SEC,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                    }
                    self.paint_button(dc, cr, "Cancel", None, BtnStyle::Secondary, true, Action::CancelDelete);
                    self.paint_button(
                        dc,
                        dr,
                        "Delete",
                        None,
                        BtnStyle::Danger,
                        true,
                        Action::ConfirmDelete(profile.id),
                    );
                }
            }

            cur_y += h + gap;
        }

        unsafe {
            windows_sys::Win32::Graphics::Gdi::RestoreDC(dc, saved);
        }

        // Thin clean scrollbar thumb if list overflows
        if self.max_scroll_y > 0 {
            let track_h = list_viewport_h;
            let thumb_h = ((track_h * track_h) / total_h.max(1)).clamp(self.sc(24), track_h);
            let thumb_y = clip_top + ((track_h - thumb_h) * self.scroll_y) / self.max_scroll_y.max(1);
            let sb_r = RECT {
                left: area.right - self.sc(4),
                top: thumb_y,
                right: area.right,
                bottom: thumb_y + thumb_h,
            };
            draw_rounded_box(dc, sb_r, self.sc(2), COL_BORDER_HOVER, COL_BORDER_HOVER);
        }
    }

    fn paint_top_bar(&mut self, dc: HDC, left: i32, right: i32, top: i32, h: i32) {
        let mut rx = right;
        let gap = self.sc(6);

        if matches!(self.live_status, LiveStatus::Error(_)) {
            let w = self.measure_button_w("Retry", true);
            let r = RECT {
                left: rx - w,
                top,
                right: rx,
                bottom: top + h,
            };
            self.paint_button(dc, r, "Retry", Some(IconKind::Refresh), BtnStyle::Secondary, true, Action::RetryRegistry);
            rx = r.left - gap;
        } else {
            if matches!(self.live_status, LiveStatus::Unsaved(_)) {
                let w = self.measure_button_w("Save", true);
                let r = RECT {
                    left: rx - w,
                    top,
                    right: rx,
                    bottom: top + h,
                };
                self.paint_button(dc, r, "Save", Some(IconKind::Save), BtnStyle::Primary, true, Action::OpenSaveModal);
                rx = r.left - gap;
            }

            let can_swap = !self.overwatch_running || self.settings.force_close_on_switch;
            let ln_w = self.measure_button_w("Login New", true);
            let ln_r = RECT {
                left: rx - ln_w,
                top,
                right: rx,
                bottom: top + h,
            };
            self.paint_button(
                dc,
                ln_r,
                "Login New",
                Some(IconKind::Plus),
                BtnStyle::Secondary,
                can_swap,
                Action::LoginNew,
            );
            rx = ln_r.left - gap;

            let has_live = matches!(
                self.live_status,
                LiveStatus::Matched { .. } | LiveStatus::Unsaved(_)
            );
            if has_live {
                let so_r = RECT {
                    left: rx - h,
                    top,
                    right: rx,
                    bottom: top + h,
                };
                self.paint_icon_btn(dc, so_r, IconKind::SignOut, false, false, can_swap, Action::SignOut);
                rx = so_r.left - gap;
            }
        }

        // Left status indicator
        let dot_x = left + self.sc(5);
        let dot_y = top + h / 2;
        let (dot_col, label, text_col) = match &self.live_status {
            LiveStatus::Matched { profile_id, .. } => {
                let name = self
                    .profiles
                    .iter()
                    .find(|p| p.id == *profile_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "Active".to_owned());
                (COL_GREEN, name, COL_TEXT)
            }
            LiveStatus::Unsaved(_) => (COL_AMBER, "Unsaved session".to_owned(), COL_AMBER),
            LiveStatus::SignedOut => (COL_TEXT_MUTED, "Signed out".to_owned(), COL_TEXT_SEC),
            LiveStatus::Error(_) => (COL_RED, "Registry error".to_owned(), COL_RED),
        };
        fill_circle(dc, dot_x, dot_y, self.sc(4), dot_col);
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                &label,
                RECT {
                    left: dot_x + self.sc(10),
                    top,
                    right: (rx - self.sc(6)).max(dot_x + self.sc(30)),
                    bottom: top + h,
                },
                fonts.semibold_13,
                text_col,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
    }

    fn paint_empty_state(&mut self, dc: HDC, left: i32, right: i32, top: i32) {
        let box_h = self.sc(132);
        let r = RECT {
            left,
            top,
            right,
            bottom: top + box_h,
        };
        draw_rounded_box(dc, r, self.sc(8), COL_ROW, COL_BORDER_SUBTLE);

        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                "No accounts saved",
                RECT {
                    left: r.left + self.sc(16),
                    top: r.top + self.sc(16),
                    right: r.right - self.sc(16),
                    bottom: r.top + self.sc(36),
                },
                fonts.semibold_14,
                COL_TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            draw_text(
                dc,
                "Launch Overwatch from Battle.net once per account to capture it.",
                RECT {
                    left: r.left + self.sc(16),
                    top: r.top + self.sc(40),
                    right: r.right - self.sc(16),
                    bottom: r.top + self.sc(58),
                },
                fonts.small_12,
                COL_TEXT_SEC,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            draw_text(
                dc,
                "After capture, launch or switch directly here without Battle.net.",
                RECT {
                    left: r.left + self.sc(16),
                    top: r.top + self.sc(58),
                    right: r.right - self.sc(16),
                    bottom: r.top + self.sc(76),
                },
                fonts.small_12,
                COL_TEXT_MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        let has_live = matches!(
            self.live_status,
            LiveStatus::Matched { .. } | LiveStatus::Unsaved(_)
        );
        let mut bx = r.left + self.sc(16);
        let by = r.top + self.sc(88);
        let bh = self.sc(28);
        if has_live {
            let sw = self.measure_button_w("Save Current", true);
            self.paint_button(
                dc,
                RECT { left: bx, top: by, right: bx + sw, bottom: by + bh },
                "Save Current",
                Some(IconKind::Save),
                BtnStyle::Primary,
                true,
                Action::OpenSaveModal,
            );
            bx += sw + self.sc(8);
        }
        let lw = self.measure_button_w("Login New", true);
        self.paint_button(
            dc,
            RECT { left: bx, top: by, right: bx + lw, bottom: by + bh },
            "Login New",
            Some(IconKind::Plus),
            if has_live { BtnStyle::Secondary } else { BtnStyle::Primary },
            !self.overwatch_running || self.settings.force_close_on_switch,
            Action::LoginNew,
        );
    }

    fn paint_settings_view(&mut self, dc: HDC, area: RECT) {
        let mut y = area.top;

        // Back button + Settings title
        let back_sz = self.sc(26);
        let back_r = RECT {
            left: area.left,
            top: y,
            right: area.left + back_sz,
            bottom: y + back_sz,
        };
        self.paint_icon_btn(dc, back_r, IconKind::Back, false, false, true, Action::ToggleSettings);
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                "Settings",
                RECT {
                    left: back_r.right + self.sc(8),
                    top: y,
                    right: area.right,
                    bottom: y + back_sz,
                },
                fonts.semibold_14,
                COL_TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        y += back_sz + self.sc(12);

        // Card 1: Overwatch executable
        let c1_h = self.sc(96);
        let c1 = RECT {
            left: area.left,
            top: y,
            right: area.right,
            bottom: y + c1_h,
        };
        draw_rounded_box(dc, c1, self.sc(8), COL_ROW, COL_BORDER_SUBTLE);
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                "Overwatch executable",
                RECT {
                    left: c1.left + self.sc(12),
                    top: c1.top + self.sc(10),
                    right: c1.right - self.sc(12),
                    bottom: c1.top + self.sc(28),
                },
                fonts.semibold_13,
                COL_TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let browse_w = self.measure_button_w("Browse", false);
        let row_y = c1.top + self.sc(34);
        let input_h = self.sc(28);
        let browse_r = RECT {
            left: c1.right - self.sc(12) - browse_w,
            top: row_y,
            right: c1.right - self.sc(12),
            bottom: row_y + input_h,
        };
        let input_box = RECT {
            left: c1.left + self.sc(12),
            top: row_y,
            right: browse_r.left - self.sc(8),
            bottom: row_y + input_h,
        };
        draw_rounded_box(dc, input_box, self.sc(5), COL_INPUT, COL_BORDER);
        if !self.edit_exe_hwnd.is_null() {
            let inset_x = self.sc(6);
            let inset_y = self.sc(6);
            unsafe {
                MoveWindow(
                    self.edit_exe_hwnd,
                    input_box.left + inset_x,
                    input_box.top + inset_y,
                    (input_box.right - input_box.left - inset_x * 2).max(20),
                    (input_box.bottom - input_box.top - inset_y * 2).max(14),
                    1,
                );
            }
        }
        self.paint_button(dc, browse_r, "Browse", None, BtnStyle::Secondary, true, Action::BrowseExe);

        let exists = winfs::is_file(self.settings.overwatch_exe_path.trim().trim_matches('"'));
        let dot_y = c1.top + self.sc(76);
        fill_circle(
            dc,
            c1.left + self.sc(16),
            dot_y,
            self.sc(3),
            if exists { COL_GREEN } else { COL_AMBER },
        );
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                if exists { "Found" } else { "File not found" },
                RECT {
                    left: c1.left + self.sc(26),
                    top: dot_y - self.sc(8),
                    right: c1.right - self.sc(12),
                    bottom: dot_y + self.sc(8),
                },
                fonts.small_12,
                if exists { COL_TEXT_SEC } else { COL_AMBER },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        y += c1_h + self.sc(10);

        // Card 2: Behavior toggles (6 clean rows)
        let toggle_rows = [
            (
                "Auto-capture new sessions",
                "Auto-save new WEB_TOKENs via Battle.net BattleTag cache",
                self.settings.auto_capture,
                Action::ToggleAutoCapture,
            ),
            (
                "Minimize to tray on close",
                "Keep running silently in the system tray",
                self.settings.minimize_to_tray,
                Action::ToggleMinimizeToTray,
            ),
            (
                "Start with Windows",
                "Launch silently in the system tray on sign-in",
                self.start_with_windows,
                Action::ToggleStartWithWindows,
            ),
            (
                "Launch game on switch",
                "Row button switches account and starts Overwatch.exe",
                self.settings.launch_on_switch,
                Action::ToggleLaunchOnSwitch,
            ),
            (
                "Force-close Overwatch on switch",
                "Terminate running Overwatch.exe before swapping accounts",
                self.settings.force_close_on_switch,
                Action::ToggleForceCloseOnSwitch,
            ),
            (
                "Close after launch",
                "Hide/exit ow-switch after launching Overwatch",
                self.settings.close_after_launch,
                Action::ToggleCloseAfterLaunch,
            ),
            (
                "Also snapshot Identity key",
                "Backup & restore Battle.net\\Identity alongside WEB_TOKEN",
                self.settings.snapshot_identity,
                Action::ToggleSnapshotIdentity,
            ),
        ];

        let trow_h = self.sc(42);
        let c2_h = trow_h * (toggle_rows.len() as i32) + self.sc(8);
        let c2 = RECT {
            left: area.left,
            top: y,
            right: area.right,
            bottom: y + c2_h,
        };
        draw_rounded_box(dc, c2, self.sc(8), COL_ROW, COL_BORDER_SUBTLE);

        let mut ty = c2.top + self.sc(4);
        for (i, (title, sub, on, act)) in toggle_rows.into_iter().enumerate() {
            if i > 0 {
                draw_hline(dc, c2.left + self.sc(12), c2.right - self.sc(12), ty, COL_BORDER_SUBTLE);
            }
            let sw_w = self.sc(34);
            let sw_h = self.sc(18);
            let sw_r = RECT {
                left: c2.right - self.sc(12) - sw_w,
                top: ty + (trow_h - sw_h) / 2,
                right: c2.right - self.sc(12),
                bottom: ty + (trow_h + sw_h) / 2,
            };
            if let Some(fonts) = self.fonts.as_ref() {
                draw_text(
                    dc,
                    title,
                    RECT {
                        left: c2.left + self.sc(12),
                        top: ty + self.sc(5),
                        right: sw_r.left - self.sc(10),
                        bottom: ty + self.sc(21),
                    },
                    fonts.semibold_13,
                    COL_TEXT,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                draw_text(
                    dc,
                    sub,
                    RECT {
                        left: c2.left + self.sc(12),
                        top: ty + self.sc(22),
                        right: sw_r.left - self.sc(10),
                        bottom: ty + self.sc(37),
                    },
                    fonts.small_12,
                    COL_TEXT_SEC,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            self.paint_toggle(dc, sw_r, on, act);
            ty += trow_h;
        }
        y += c2_h + self.sc(10);

        // Card 3: Data folder
        let c3_h = self.sc(68);
        let c3 = RECT {
            left: area.left,
            top: y,
            right: area.right,
            bottom: y + c3_h,
        };
        draw_rounded_box(dc, c3, self.sc(8), COL_ROW, COL_BORDER_SUBTLE);
        let path_str = match &self.storage {
            Ok(s) => s.root_dir().to_owned(),
            Err(e) => e.clone(),
        };
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                &path_str,
                RECT {
                    left: c3.left + self.sc(12),
                    top: c3.top + self.sc(10),
                    right: c3.right - self.sc(12),
                    bottom: c3.top + self.sc(26),
                },
                fonts.mono_11,
                COL_TEXT_SEC,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        let open_w = self.measure_button_w("Open Data Folder", true);
        self.paint_button(
            dc,
            RECT {
                left: c3.left + self.sc(12),
                top: c3.top + self.sc(32),
                right: c3.left + self.sc(12) + open_w,
                bottom: c3.top + self.sc(32) + self.sc(26),
            },
            "Open Data Folder",
            Some(IconKind::Folder),
            BtnStyle::Secondary,
            self.storage.is_ok(),
            Action::OpenDataFolder,
        );
    }

    fn paint_modal(&mut self, dc: HDC, cw: i32, ch: i32) {
        let Some(modal) = self.modal.clone() else {
            return;
        };

        // Block background clicks when modal is open
        self.hitboxes.clear();
        self.row_hits.clear();

        // Dim background subtly by drawing a clean border-framed centered dialog
        let mw = (cw - self.sc(44)).clamp(self.sc(290), self.sc(370));
        let has_dup = matches!(
            &modal,
            ModalState::SaveCurrent {
                duplicate_name: Some(_),
                ..
            }
        );
        let mh = match &modal {
            ModalState::SaveCurrent { .. } => self.sc(if has_dup { 256 } else { 222 }),
            ModalState::EditProfile { .. } => self.sc(202),
        };
        let r = RECT {
            left: (cw - mw) / 2,
            top: (ch - mh) / 2,
            right: (cw + mw) / 2,
            bottom: (ch + mh) / 2,
        };

        // Backdrop click outside modal cancels
        self.push_hitbox(RECT { left: 0, top: 0, right: cw, bottom: ch }, Action::ModalCancel, true);
        // Swallow clicks inside modal card
        self.hitboxes.push(HitBox {
            rect: r,
            action: Action::DismissToast,
            enabled: false,
            hand_cursor: false,
        });

        // Subtle outer shadow rim + dialog surface
        let shadow_r = RECT {
            left: r.left - self.sc(2),
            top: r.top - self.sc(2),
            right: r.right + self.sc(2),
            bottom: r.bottom + self.sc(4),
        };
        draw_rounded_box(dc, shadow_r, self.sc(10), rgb(8, 8, 10), rgb(8, 8, 10));
        draw_rounded_box(dc, r, self.sc(8), COL_ROW, COL_BORDER_HOVER);

        let pad = self.sc(16);
        let mut y = r.top + pad;

        let title = match &modal {
            ModalState::SaveCurrent { .. } => "Save Current Session",
            ModalState::EditProfile { .. } => "Edit Account",
        };
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                title,
                RECT {
                    left: r.left + pad,
                    top: y,
                    right: r.right - pad - self.sc(26),
                    bottom: y + self.sc(22),
                },
                fonts.semibold_14,
                COL_TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let close_sz = self.sc(22);
        self.paint_icon_btn(
            dc,
            RECT {
                left: r.right - pad - close_sz,
                top: y,
                right: r.right - pad,
                bottom: y + close_sz,
            },
            IconKind::Close,
            false,
            false,
            true,
            Action::ModalCancel,
        );
        y += self.sc(26);

        if let ModalState::SaveCurrent {
            live_info,
            identity_len,
            duplicate_name,
            ..
        } = &modal
        {
            let id_part = match identity_len {
                Some(len) => format!(" · ID {len} B"),
                None => String::new(),
            };
            if let Some(fonts) = self.fonts.as_ref() {
                draw_text(
                    dc,
                    &format!("{}… · {} B{}", live_info.short_hash(), live_info.byte_len, id_part),
                    RECT {
                        left: r.left + pad,
                        top: y,
                        right: r.right - pad,
                        bottom: y + self.sc(16),
                    },
                    fonts.mono_11,
                    COL_TEXT_MUTED,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            }
            y += self.sc(20);

            if let Some(dup_name) = duplicate_name {
                let wr = RECT {
                    left: r.left + pad,
                    top: y,
                    right: r.right - pad,
                    bottom: y + self.sc(28),
                };
                draw_rounded_box(dc, wr, self.sc(5), COL_WARN_BG, COL_WARN_BORDER);
                if let Some(fonts) = self.fonts.as_ref() {
                    draw_text(
                        dc,
                        &format!("Matches existing account \"{dup_name}\"."),
                        RECT {
                            left: wr.left + self.sc(8),
                            top: wr.top,
                            right: wr.right - self.sc(8),
                            bottom: wr.bottom,
                        },
                        fonts.small_12,
                        COL_AMBER,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                y += self.sc(34);
            }
        }

        // Name field
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                "Name",
                RECT {
                    left: r.left + pad,
                    top: y,
                    right: r.right - pad,
                    bottom: y + self.sc(16),
                },
                fonts.small_12,
                COL_TEXT_SEC,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        y += self.sc(20);
        let in_h = self.sc(28);
        let name_box = RECT {
            left: r.left + pad,
            top: y,
            right: r.right - pad,
            bottom: y + in_h,
        };
        draw_rounded_box(dc, name_box, self.sc(5), COL_INPUT, COL_BORDER);
        if !self.edit_name_hwnd.is_null() {
            let ix = self.sc(6);
            let iy = self.sc(5);
            unsafe {
                MoveWindow(
                    self.edit_name_hwnd,
                    name_box.left + ix,
                    name_box.top + iy,
                    (name_box.right - name_box.left - ix * 2).max(20),
                    (name_box.bottom - name_box.top - iy * 2).max(14),
                    1,
                );
            }
        }
        y += in_h + self.sc(10);

        // Note field
        if let Some(fonts) = self.fonts.as_ref() {
            draw_text(
                dc,
                "Note (optional)",
                RECT {
                    left: r.left + pad,
                    top: y,
                    right: r.right - pad,
                    bottom: y + self.sc(16),
                },
                fonts.small_12,
                COL_TEXT_SEC,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        y += self.sc(20);
        let note_box = RECT {
            left: r.left + pad,
            top: y,
            right: r.right - pad,
            bottom: y + in_h,
        };
        draw_rounded_box(dc, note_box, self.sc(5), COL_INPUT, COL_BORDER);
        if !self.edit_note_hwnd.is_null() {
            let ix = self.sc(6);
            let iy = self.sc(5);
            unsafe {
                MoveWindow(
                    self.edit_note_hwnd,
                    note_box.left + ix,
                    note_box.top + iy,
                    (note_box.right - note_box.left - ix * 2).max(20),
                    (note_box.bottom - note_box.top - iy * 2).max(14),
                    1,
                );
            }
        }
        y += in_h + self.sc(14);

        // Action buttons
        let bh = self.sc(28);
        let mut rx = r.right - pad;
        let save_w = self.measure_button_w("Save", false);
        let save_r = RECT {
            left: rx - save_w,
            top: y,
            right: rx,
            bottom: y + bh,
        };
        self.paint_button(dc, save_r, "Save", None, BtnStyle::Primary, true, Action::ModalSubmit);
        rx = save_r.left - self.sc(6);

        if let ModalState::SaveCurrent {
            duplicate_id: Some(dup_id),
            ..
        } = &modal
        {
            let uw = self.measure_button_w("Update Existing", false);
            let ur = RECT {
                left: rx - uw,
                top: y,
                right: rx,
                bottom: y + bh,
            };
            self.paint_button(
                dc,
                ur,
                "Update Existing",
                None,
                BtnStyle::Secondary,
                true,
                Action::ModalOverwriteDup(*dup_id),
            );
            rx = ur.left - self.sc(6);
        }

        let can_w = self.measure_button_w("Cancel", false);
        let can_r = RECT {
            left: rx - can_w,
            top: y,
            right: rx,
            bottom: y + bh,
        };
        self.paint_button(dc, can_r, "Cancel", None, BtnStyle::Secondary, true, Action::ModalCancel);
    }

    fn paint_toast(&mut self, dc: HDC, cw: i32, ch: i32) {
        let Some(toast) = self.toast.clone() else {
            return;
        };
        if time::now_ticks_ms().saturating_sub(toast.created_at_ms) >= TOAST_DURATION_MS as u64 {
            self.toast = None;
            return;
        }
        let Some(fonts) = self.fonts.as_ref() else {
            return;
        };
        let text_w = measure_text_w(dc, &toast.message, fonts.small_12);
        let tw = (text_w + self.sc(34)).min(cw - self.sc(28));
        let th = self.sc(28);
        let r = RECT {
            left: (cw - tw) / 2,
            top: ch - self.sc(14) - th,
            right: (cw + tw) / 2,
            bottom: ch - self.sc(14),
        };
        draw_rounded_box(dc, r, self.sc(6), COL_CTRL, COL_BORDER_HOVER);
        let dot_col = match toast.kind {
            ToastKind::Success => COL_GREEN,
            ToastKind::Warning => COL_AMBER,
            ToastKind::Error => COL_RED,
        };
        fill_circle(dc, r.left + self.sc(12), r.top + th / 2, self.sc(3), dot_col);
        draw_text(
            dc,
            &toast.message,
            RECT {
                left: r.left + self.sc(22),
                top: r.top,
                right: r.right - self.sc(10),
                bottom: r.bottom,
            },
            fonts.small_12,
            COL_TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        self.push_hitbox(r, Action::DismissToast, true);
    }

    fn measure_button_w(&self, label: &str, has_icon: bool) -> i32 {
        let chars = label.chars().count() as i32;
        let base = chars * 7 + if has_icon { 34 } else { 22 };
        self.sc(base.max(54))
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_button(
        &mut self,
        dc: HDC,
        rect: RECT,
        label: &str,
        icon: Option<IconKind>,
        style: BtnStyle,
        enabled: bool,
        action: Action,
    ) {
        let hovered = enabled && self.is_hovered(rect);
        let (bg, border, fg) = if !enabled {
            (COL_ROW, COL_BORDER_SUBTLE, COL_TEXT_DISABLED)
        } else {
            match style {
                BtnStyle::Primary => (
                    if hovered { COL_BTN_PRI_HOVER } else { COL_BTN_PRI },
                    if hovered { COL_BTN_PRI_HOVER } else { COL_BTN_PRI },
                    COL_BTN_PRI_TEXT,
                ),
                BtnStyle::Secondary => (
                    if hovered { COL_CTRL_HOVER } else { COL_CTRL },
                    if hovered { COL_BORDER_HOVER } else { COL_BORDER },
                    COL_TEXT,
                ),
                BtnStyle::Danger => (
                    if hovered { COL_DANGER_HOVER } else { COL_DANGER_BG },
                    if hovered { COL_RED } else { COL_DANGER_BORDER },
                    COL_RED_LIGHT,
                ),
            }
        };

        draw_rounded_box(dc, rect, self.sc(6), bg, border);

        if let Some(fonts) = self.fonts.as_ref() {
            let text_w = measure_text_w(dc, label, fonts.semibold_12);
            let icon_w = if icon.is_some() { self.sc(14) } else { 0 };
            let total_w = text_w + icon_w;
            let start_x = rect.left + ((rect.right - rect.left) - total_w) / 2;
            let cy = (rect.top + rect.bottom) / 2;

            let text_x = if let Some(ic) = icon {
                let isz = self.sc(10);
                paint_icon(
                    dc,
                    RECT {
                        left: start_x,
                        top: cy - isz / 2,
                        right: start_x + isz,
                        bottom: cy + isz / 2,
                    },
                    ic,
                    fg,
                );
                start_x + icon_w
            } else {
                start_x
            };

            draw_text(
                dc,
                label,
                RECT {
                    left: text_x,
                    top: rect.top,
                    right: rect.right - self.sc(4),
                    bottom: rect.bottom,
                },
                fonts.semibold_12,
                fg,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }

        self.push_hitbox(rect, action, enabled);
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_icon_btn(
        &mut self,
        dc: HDC,
        rect: RECT,
        icon: IconKind,
        active: bool,
        danger_hover: bool,
        enabled: bool,
        action: Action,
    ) {
        let hovered = enabled && self.is_hovered(rect);
        let bg = if !enabled {
            None
        } else if active {
            Some(COL_CTRL_HOVER)
        } else if hovered && danger_hover {
            Some(COL_DANGER_BG)
        } else if hovered {
            Some(COL_CTRL)
        } else {
            None
        };
        let fg = if !enabled {
            COL_TEXT_DISABLED
        } else if active {
            COL_TEXT
        } else if hovered && danger_hover {
            COL_RED
        } else if hovered {
            COL_TEXT
        } else {
            COL_TEXT_MUTED
        };

        if let Some(fill) = bg {
            draw_rounded_box(dc, rect, self.sc(5), fill, fill);
        }
        let inset = ((rect.right - rect.left) / 4).max(3);
        paint_icon(
            dc,
            RECT {
                left: rect.left + inset,
                top: rect.top + inset,
                right: rect.right - inset,
                bottom: rect.bottom - inset,
            },
            icon,
            fg,
        );
        self.push_hitbox(rect, action, enabled);
    }

    fn paint_toggle(&mut self, dc: HDC, rect: RECT, on: bool, action: Action) {
        let h = rect.bottom - rect.top;
        let bg = if on { COL_TEXT } else { COL_CTRL };
        let border = if on { COL_TEXT } else { COL_BORDER_HOVER };
        draw_rounded_box(dc, rect, h / 2, bg, border);

        let pad = self.sc(3);
        let knob_r = ((h - pad * 2) / 2).max(3);
        let kx = if on {
            rect.right - pad - knob_r
        } else {
            rect.left + pad + knob_r
        };
        fill_circle(
            dc,
            kx,
            (rect.top + rect.bottom) / 2,
            knob_r,
            if on { COL_BG } else { COL_TEXT_SEC },
        );
        self.push_hitbox(rect, action, true);
    }
}

#[derive(Clone, Copy)]
enum BtnStyle {
    Primary,
    Secondary,
    Danger,
}

fn fill_solid(dc: HDC, rect: RECT, color: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(color);
        FillRect(dc, &rect, br);
        DeleteObject(br as _);
    }
}

fn draw_rect_border(dc: HDC, rect: RECT, color: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_p = SelectObject(dc, pen as _);
        let old_b = SelectObject(dc, GetStockObject(NULL_BRUSH));
        windows_sys::Win32::Graphics::Gdi::Rectangle(dc, rect.left, rect.top, rect.right, rect.bottom);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(pen as _);
    }
}

fn draw_rounded_box(dc: HDC, rect: RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    let diam = (radius * 2).max(2);
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, border);
        let br = CreateSolidBrush(fill);
        let old_p = SelectObject(dc, pen as _);
        let old_b = SelectObject(dc, br as _);
        RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, diam, diam);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(pen as _);
        DeleteObject(br as _);
    }
}

fn draw_hline(dc: HDC, x1: i32, x2: i32, y: i32, color: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_p = SelectObject(dc, pen as _);
        MoveToEx(dc, x1, y, null_mut());
        LineTo(dc, x2, y);
        SelectObject(dc, old_p);
        DeleteObject(pen as _);
    }
}

fn fill_circle(dc: HDC, cx: i32, cy: i32, r: i32, color: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(color);
        let old_p = SelectObject(dc, GetStockObject(NULL_PEN));
        let old_b = SelectObject(dc, br as _);
        Ellipse(dc, cx - r, cy - r, cx + r + 1, cy + r + 1);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(br as _);
    }
}

fn draw_text(dc: HDC, text: &str, mut rect: RECT, font: HFONT, color: COLORREF, flags: u32) {
    let w = to_wide(text);
    let len = (w.len().saturating_sub(1)) as i32;
    unsafe {
        let old_f = SelectObject(dc, font as _);
        SetTextColor(dc, color);
        DrawTextW(dc, w.as_ptr(), len, &mut rect, flags | DT_NOPREFIX);
        SelectObject(dc, old_f);
    }
}

fn measure_text_w(dc: HDC, text: &str, font: HFONT) -> i32 {
    let w = to_wide(text);
    let len = (w.len().saturating_sub(1)) as i32;
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        let old_f = SelectObject(dc, font as _);
        DrawTextW(dc, w.as_ptr(), len, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old_f);
    }
    r.right - r.left
}

fn line(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32) {
    unsafe {
        MoveToEx(dc, x1, y1, null_mut());
        LineTo(dc, x2, y2);
    }
}

fn paint_icon(dc: HDC, rect: RECT, icon: IconKind, color: COLORREF) {
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    let r = ((rect.right - rect.left).min(rect.bottom - rect.top) / 2).max(3);

    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_p = SelectObject(dc, pen as _);
        let old_b = SelectObject(dc, GetStockObject(NULL_BRUSH));

        match icon {
            IconKind::Play => {
                let br = CreateSolidBrush(color);
                SelectObject(dc, br as _);
                let pts = [
                    POINT { x: cx - r * 2 / 5, y: cy - r * 3 / 5 },
                    POINT { x: cx + r * 3 / 5, y: cy },
                    POINT { x: cx - r * 2 / 5, y: cy + r * 3 / 5 },
                ];
                Polygon(dc, pts.as_ptr(), 3);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                DeleteObject(br as _);
            }
            IconKind::SwitchArrows => {
                let y1 = cy - r / 3;
                let y2 = cy + r / 3;
                line(dc, cx - r / 2, y1, cx + r / 2, y1);
                line(dc, cx + r / 5, y1 - r / 3, cx + r / 2, y1);
                line(dc, cx + r / 2, y2, cx - r / 2, y2);
                line(dc, cx - r / 5, y2 + r / 3, cx - r / 2, y2);
            }
            IconKind::Plus => {
                let d = (r * 3 / 5).max(3);
                line(dc, cx - d, cy, cx + d + 1, cy);
                line(dc, cx, cy - d, cx, cy + d + 1);
            }
            IconKind::Save => {
                // Downward arrow into tray
                let d = (r * 3 / 5).max(3);
                line(dc, cx, cy - d, cx, cy + d / 2);
                line(dc, cx - d / 2, cy, cx, cy + d / 2);
                line(dc, cx + d / 2, cy, cx, cy + d / 2);
                let yb = cy + d;
                line(dc, cx - d, yb - 2, cx - d, yb);
                line(dc, cx - d, yb, cx + d, yb);
                line(dc, cx + d, yb, cx + d, yb - 3);
            }
            IconKind::Minimize => {
                let d = (r * 3 / 5).max(3);
                line(dc, cx - d, cy + 1, cx + d + 1, cy + 1);
            }
            IconKind::Close => {
                let d = (r / 2).max(3);
                line(dc, cx - d, cy - d, cx + d + 1, cy + d + 1);
                line(dc, cx + d, cy - d, cx - d - 1, cy + d + 1);
            }
            IconKind::Back => {
                let d = (r * 3 / 5).max(3);
                line(dc, cx - d, cy, cx + d + 1, cy);
                line(dc, cx - d, cy, cx - d + r / 2, cy - r / 2);
                line(dc, cx - d, cy, cx - d + r / 2, cy + r / 2);
            }
            IconKind::Settings => {
                // 8-tooth cog wheel (cardinal + diagonal teeth outside outer ring)
                let or = (r * 3 / 5).max(3);
                let ir = (r / 4).max(2);
                Ellipse(dc, cx - or, cy - or, cx + or + 1, cy + or + 1);
                Ellipse(dc, cx - ir, cy - ir, cx + ir + 1, cy + ir + 1);
                let tooth = 2;
                // Cardinal teeth (N, S, W, E)
                line(dc, cx, cy - or, cx, cy - or - tooth - 1);
                line(dc, cx, cy + or, cx, cy + or + tooth + 1);
                line(dc, cx - or, cy, cx - or - tooth - 1, cy);
                line(dc, cx + or, cy, cx + or + tooth + 1, cy);
                // Diagonal teeth (NE, SE, SW, NW)
                let d1 = (or * 7 / 10).max(2);
                let d2 = d1 + tooth;
                line(dc, cx + d1, cy - d1, cx + d2, cy - d2);
                line(dc, cx + d1, cy + d1, cx + d2, cy + d2);
                line(dc, cx - d1, cy + d1, cx - d2, cy + d2);
                line(dc, cx - d1, cy - d1, cx - d2, cy - d2);
            }
            IconKind::SignOut => {
                let xl = cx - r * 3 / 5;
                let xm = cx;
                let yt = cy - r * 3 / 5;
                let yb = cy + r * 3 / 5;
                line(dc, xm, yt, xl, yt);
                line(dc, xl, yt, xl, yb);
                line(dc, xl, yb, xm + 1, yb);
                let xr = cx + r * 3 / 5;
                line(dc, cx - 1, cy, xr, cy);
                line(dc, xr - r / 3, cy - r / 3, xr, cy);
                line(dc, xr - r / 3, cy + r / 3, xr, cy);
            }
            IconKind::Refresh => {
                // Open clockwise circular arrow (~290 deg arc + arrowhead)
                let or = (r * 2 / 3).max(4);
                Arc(
                    dc,
                    cx - or,
                    cy - or,
                    cx + or + 1,
                    cy + or + 1,
                    cx + or,
                    cy - or,
                    cx + or,
                    cy + or / 2,
                );
                let ax = cx + (or * 7 / 10).max(2);
                let ay = cy - (or * 7 / 10).max(2);
                line(dc, ax, ay, ax, ay - 3);
                line(dc, ax, ay, ax - 3, ay);
            }
            IconKind::Edit => {
                // Classic edit square with diagonal pen
                let d = (r * 3 / 5).max(4);
                let l = cx - d;
                let b = cy + d;
                let t = cy - d;
                let ri = cx + d;
                line(dc, cx, t, l, t);
                line(dc, l, t, l, b);
                line(dc, l, b, ri, b);
                line(dc, ri, b, ri, cy);
                // Pen stroke from top-right into center
                line(dc, ri, t, cx - 1, cy + 1);
                line(dc, ri, t + 1, cx, cy + 2);
            }
            IconKind::Trash => {
                let ty = cy - r / 2;
                let by = cy + r * 2 / 3;
                let bx = (r / 2).max(3);
                line(dc, cx - r * 2 / 3, ty, cx + r * 2 / 3 + 1, ty);
                line(dc, cx - r / 4, ty - 2, cx + r / 4 + 1, ty - 2);
                windows_sys::Win32::Graphics::Gdi::Rectangle(dc, cx - bx, ty, cx + bx + 1, by + 1);
                if bx >= 4 {
                    line(dc, cx - 1, ty + 2, cx - 1, by - 1);
                    line(dc, cx + 2, ty + 2, cx + 2, by - 1);
                }
            }
            IconKind::Folder => {
                let l = cx - r * 2 / 3;
                let ri = cx + r * 2 / 3;
                let t = cy - r / 2;
                let b = cy + r / 2;
                line(dc, l, b, l, t);
                line(dc, l, t, cx - 1, t);
                line(dc, cx - 1, t, cx + 1, t + 2);
                line(dc, cx + 1, t + 2, ri, t + 2);
                line(dc, ri, t + 2, ri, b);
                line(dc, ri, b, l, b);
            }
            IconKind::Warning => {
                let pts = [
                    POINT { x: cx, y: cy - r * 2 / 3 },
                    POINT { x: cx + r * 2 / 3, y: cy + r * 2 / 3 },
                    POINT { x: cx - r * 2 / 3, y: cy + r * 2 / 3 },
                    POINT { x: cx, y: cy - r * 2 / 3 },
                ];
                windows_sys::Win32::Graphics::Gdi::Polyline(dc, pts.as_ptr(), 4);
                line(dc, cx, cy - r / 5, cx, cy + r / 4);
                line(dc, cx, cy + r * 2 / 5, cx, cy + r * 2 / 5 + 1);
            }
        }

        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(pen as _);
    }
}

unsafe extern "system" fn tray_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppController;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };

    if app.taskbar_created_msg != 0 && msg == app.taskbar_created_msg {
        tray::add_or_update_tray_icon(hwnd, app.hicon, "ow-switch", true);
        app.sync_tray_tooltip();
        return 0;
    }

    match msg {
        WM_TIMER => {
            if wparam == REG_COALESCE_TIMER_ID {
                unsafe {
                    KillTimer(hwnd, REG_COALESCE_TIMER_ID);
                }
                app.refresh_live_state(true);
            }
            0
        }
        WM_TRAY_SHOW_EXISTING => {
            app.show_or_create_window();
            0
        }
        WM_TRAY_CALLBACK => {
            let ev = (lparam as u32) & 0xFFFF;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => app.show_or_create_window(),
                WM_RBUTTONUP => {
                    let accounts = app.tray_accounts();
                    let has_live = matches!(
                        app.live_status,
                        LiveStatus::Matched { .. } | LiveStatus::Unsaved(_)
                    );
                    if let Some(action) = tray::show_tray_context_menu(hwnd, &accounts, has_live) {
                        app.handle_tray_action(action);
                    }
                }
                _ => {}
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle non-client frame suppression before GWLP_USERDATA check so Windows never paints
    // the classic white WS_THICKFRAME border on creation, deactivation, or teardown.
    match msg {
        WM_NCCALCSIZE => {
            if wparam != 0 {
                return 0;
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_NCACTIVATE => {
            if unsafe { IsIconic(hwnd) } != 0 {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            // Return TRUE to allow activation/deactivation without painting the legacy white border.
            return 1;
        }
        WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => {
            return 0;
        }
        _ => {}
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppController;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };

    match msg {
        WM_NCHITTEST => {
            let sx = (lparam as i32 & 0xFFFF) as i16 as i32;
            let sy = ((lparam as i32 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr: RECT = unsafe { zeroed() };
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr);
            }
            let x = sx - wr.left;
            let y = sy - wr.top;
            let w = wr.right - wr.left;
            let h = wr.bottom - wr.top;
            let edge = app.sc(6);
            let corner = app.sc(10);

            let left = x < edge;
            let right = x >= w - edge;
            let top = y < edge;
            let bottom = y >= h - edge;

            if (x < corner && top) || (left && y < corner) {
                return HTTOPLEFT as LRESULT;
            }
            if (x >= w - corner && top) || (right && y < corner) {
                return HTTOPRIGHT as LRESULT;
            }
            if (x < corner && bottom) || (left && y >= h - corner) {
                return HTBOTTOMLEFT as LRESULT;
            }
            if (x >= w - corner && bottom) || (right && y >= h - corner) {
                return HTBOTTOMRIGHT as LRESULT;
            }
            if left {
                return HTLEFT as LRESULT;
            }
            if right {
                return HTRIGHT as LRESULT;
            }
            if top {
                return HTTOP as LRESULT;
            }
            if bottom {
                return HTBOTTOM as LRESULT;
            }
            if y < app.sc(40) && x < app.title_buttons_left && app.modal.is_none() {
                return HTCAPTION as LRESULT;
            }
            HTCLIENT as LRESULT
        }
        WM_GETMINMAXINFO => {
            let info = lparam as *mut MINMAXINFO;
            if !info.is_null() {
                unsafe {
                    (*info).ptMinTrackSize.x = app.sc(400);
                    (*info).ptMinTrackSize.y = app.sc(440);
                }
            }
            0
        }
        WM_DPICHANGED => {
            let suggested = lparam as *const RECT;
            if !suggested.is_null() {
                let r = unsafe { *suggested };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER,
                    );
                }
            }
            app.fonts = Some(FontSet::new(app.dpi()));
            app.destroy_native_edits();
            app.sync_native_edits();
            app.invalidate();
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) != 0 {
                app.refresh_live_state(true);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            app.invalidate();
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            app.paint(hdc);
            unsafe {
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam as i32 & 0xFFFF) as i16 as i32;
            let y = ((lparam as i32 >> 16) & 0xFFFF) as i16 as i32;
            let prev_hit = app.hover_pos.and_then(|(px, py)| {
                app.hitboxes
                    .iter()
                    .rposition(|h| px >= h.rect.left && px < h.rect.right && py >= h.rect.top && py < h.rect.bottom)
            });
            let prev_row = app.hover_pos.and_then(|(px, py)| {
                app.row_hits
                    .iter()
                    .position(|r| px >= r.rect.left && px < r.rect.right && py >= r.rect.top && py < r.rect.bottom)
            });
            app.hover_pos = Some((x, y));
            if !app.tracking_mouse {
                app.tracking_mouse = true;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    TrackMouseEvent(&mut tme);
                }
            }
            let new_hit = app.hitboxes.iter().rposition(|h| {
                x >= h.rect.left && x < h.rect.right && y >= h.rect.top && y < h.rect.bottom
            });
            let new_row = app.row_hits.iter().position(|r| {
                x >= r.rect.left && x < r.rect.right && y >= r.rect.top && y < r.rect.bottom
            });
            if prev_hit != new_hit || prev_row != new_row {
                app.invalidate();
            }
            0
        }
        WM_MOUSELEAVE => {
            app.tracking_mouse = false;
            if app.hover_pos.take().is_some() {
                app.invalidate();
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam as u32 & 0xFFFF) == HTCLIENT {
                let is_hand = app.hover_pos.is_some_and(|(x, y)| {
                    app.hitboxes
                        .iter()
                        .rev()
                        .find(|h| x >= h.rect.left && x < h.rect.right && y >= h.rect.top && y < h.rect.bottom)
                        .is_some_and(|h| h.hand_cursor)
                });
                let cur = unsafe { LoadCursorW(null_mut(), if is_hand { IDC_HAND } else { IDC_ARROW }) };
                unsafe {
                    SetCursor(cur);
                }
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONUP => {
            let x = (lparam as i32 & 0xFFFF) as i16 as i32;
            let y = ((lparam as i32 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) = app
                .hitboxes
                .iter()
                .rev()
                .find(|h| x >= h.rect.left && x < h.rect.right && y >= h.rect.top && y < h.rect.bottom)
                .filter(|h| h.enabled)
                .map(|h| h.action.clone())
            {
                app.execute_action(action);
            }
            0
        }
        WM_RBUTTONUP => {
            if app.modal.is_none() && app.view == ActiveView::Accounts {
                let x = (lparam as i32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as i32 >> 16) & 0xFFFF) as i16 as i32;
                if let Some(row) = app
                    .row_hits
                    .iter()
                    .find(|r| x >= r.rect.left && x < r.rect.right && y >= r.rect.top && y < r.rect.bottom)
                    .cloned()
                {
                    app.show_row_context_menu(&row);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if app.modal.is_none() && app.view == ActiveView::Accounts && app.max_scroll_y > 0 {
                let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
                let step = app.sc(36);
                let next = (app.scroll_y - (delta * step) / 120).clamp(0, app.max_scroll_y);
                if next != app.scroll_y {
                    app.scroll_y = next;
                    app.invalidate();
                }
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let edit_dc = wparam as HDC;
            unsafe {
                SetTextColor(edit_dc, COL_TEXT);
                SetBkColor(edit_dc, COL_INPUT);
            }
            app.fonts
                .as_ref()
                .map(|f| f.input_brush as LRESULT)
                .unwrap_or(0)
        }
        WM_COMMAND => {
            let ctrl_id = wparam & 0xFFFF;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if ctrl_id == ID_EDIT_EXE
                && code == EN_CHANGE_CODE
                && !app.suppress_edit_change
                && !app.edit_exe_hwnd.is_null()
                && (lparam as HWND) == app.edit_exe_hwnd
            {
                app.settings.overwatch_exe_path = AppController::read_edit_text(app.edit_exe_hwnd);
                app.persist_settings();
                app.invalidate();
            }
            0
        }
        WM_TIMER => {
            if wparam == TOAST_TIMER_ID {
                unsafe {
                    KillTimer(hwnd, TOAST_TIMER_ID);
                }
                app.toast = None;
                app.invalidate();
            }
            0
        }
        WM_DESTROY => {
            if !app.main_hwnd.is_null() && app.main_hwnd == hwnd {
                // Triggered externally (e.g. Alt+F4)
                app.main_hwnd = null_mut();
                app.fonts = None;
                app.edit_exe_hwnd = null_mut();
                app.edit_name_hwnd = null_mut();
                app.edit_note_hwnd = null_mut();
                if app.settings.minimize_to_tray {
                    trim_working_set();
                } else {
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
