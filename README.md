# ow-switch

Minimal native Windows account switcher for Overwatch. Swaps the Battle.net `WEB_TOKEN` registry value and launches `Overwatch.exe` directly without opening the Battle.net launcher.

![ow-switch](assets/screenshot.png) ![Settings](assets/settings.png)

## How to use

1. Grab `ow-switch.exe` from the [Releases](https://github.com/imfriendly/ow-switch/releases) page (or build from source) and run it.
2. Open Settings (gear icon) and verify your `Overwatch.exe` path (auto-detected from your Battle.net install if found).
3. If you already have an active `WEB_TOKEN` from Battle.net, `ow-switch` captures it automatically.
4. To add another account, sign into it in the Battle.net launcher and launch Overwatch once (Battle.net writes `WEB_TOKEN` on launch). `ow-switch` detects the registry write and saves the account automatically; after that, you don't need Battle.net to switch to it.
5. Click **Launch** on any saved account (or right-click the tray icon and pick an account) to swap tokens and start Overwatch directly. **Login New** clears `WEB_TOKEN` and opens Overwatch signed out for a manual one-off login.
6. Closing the window hides it to the system tray. Pass `--tray` (or enable **Start with Windows** in Settings) to start directly in the tray. Right-click a row for reorder/edit/refresh/delete options.

If `Overwatch.exe` is running when you switch accounts, `ow-switch` terminates it via `TerminateProcess`, waits for exit, swaps `WEB_TOKEN`, and relaunches. You can toggle this off in Settings to block switches while the game is open.

## How to compile

Requires the Windows MSVC Rust toolchain (`x86_64-pc-windows-msvc`).

```powershell
cargo build --release
```

Output binary: `target\release\ow-switch.exe`.

Run unit tests:

```powershell
cargo test
```

## How it works

- **Registry swap:** Overwatch reads its auto-login session from `HKCU\Software\Blizzard Entertainment\Battle.net\Launch Options\Pro\WEB_TOKEN` (`REG_BINARY`, DPAPI-encrypted to your Windows user). `ow-switch` copies and restores the raw bytes as-is without attempting decryption. Optionally also snapshots `HKCU\Software\Blizzard Entertainment\Battle.net\Identity\Identity` when enabled in Settings. Nothing in game memory or the Overwatch install directory is touched.
- **Zero-polling watcher:** Uses `RegNotifyChangeKeyValue` waited on the UI thread via `MsgWaitForMultipleObjects` (`QS_ALLINPUT`), so idle CPU is 0% with no timers and no background thread.
- **BattleTag detection:** When an unrecognized `WEB_TOKEN` appears, `ow-switch` scans `%LOCALAPPDATA%\Battle.net\CachedData.db` (`login_cache` table, read-only, skipping email columns) and matches `account_id_lo` against `%LOCALAPPDATA%\Battle.net\Account\<id>\account.db` mtimes to name the profile. Falls back to `Account N` if the Battle.net cache wasn't updated.
- **Storage:** Everything (settings, profile metadata, raw token blobs) is stored in a single binary file at `%LOCALAPPDATA%\ow-switch\store.bin`, written atomically via `store.bin.tmp` + `FlushFileBuffers` + `MoveFileExW`. Keep this file local; do not commit or cloud-sync it.
- **Implementation:** CRT-free `#![no_std]` Rust + Win32/GDI ClearType (`/NODEFAULTLIB`, `HeapAlloc`). Statically imports only `kernel32`, `user32`, `gdi32`, `advapi32`, and `shell32` (`comdlg32` and `dwmapi` are loaded on demand and freed). When hidden to tray, the window and GDI objects are destroyed and the working set is trimmed (~0.4 MB RAM idle).
