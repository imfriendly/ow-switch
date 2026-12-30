#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

#[cfg(not(test))]
mod runtime;

#[cfg(not(test))]
use windows_sys::Win32::System::Threading::ExitProcess;

/// Custom CRT-free Windows entry point (`/NODEFAULTLIB /ENTRY:WinMainCRTStartup`).
///
/// # Safety
/// Invoked directly by the Windows PE loader as the process entry point.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn WinMainCRTStartup() -> ! {
    let start_in_tray = ow_switch::winfs::command_line_has_arg("--tray");
    ow_switch::ui::run_app(start_in_tray);
    unsafe {
        ExitProcess(0);
    }
}

#[cfg(test)]
fn main() {}
