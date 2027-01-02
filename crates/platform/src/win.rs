//! Windows implementation of global hotkeys (`WH_KEYBOARD_LL`), focus checks,
//! elevation detection, Unicode `SendInput`, and clipboard-paste fallback.
//!
//! All `unsafe` blocks are confined to this module with `SAFETY:` comments.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::shortcut::{Modifiers, Shortcut};
use crate::{HotkeyEvent, InsertResult};

const CF_UNICODETEXT: u32 = 13;
const MAX_DIRECT_SEND_CHARS: usize = 500;

static ACTIVE_SESSION: AtomicBool = AtomicBool::new(false);
static HOOK_STATE: Mutex<Option<HookState>> = Mutex::new(None);

struct HookState {
    ptt: Shortcut,
    toggle: Shortcut,
    command: Shortcut,
    mods: Modifiers,
    ptt_held: bool,
    tx: mpsc::Sender<HotkeyEvent>,
}

/// Handle to the running Windows low-level keyboard hook thread.
pub struct WindowsHotkey {
    _thread: thread::JoinHandle<()>,
}

impl WindowsHotkey {
    /// Start the `WH_KEYBOARD_LL` hook on a dedicated message-loop thread.
    pub fn start(
        ptt: Shortcut,
        toggle: Shortcut,
        command: Shortcut,
    ) -> Result<(Self, mpsc::Receiver<HotkeyEvent>), String> {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut guard) = HOOK_STATE.lock() {
            *guard = Some(HookState {
                ptt,
                toggle,
                command,
                mods: Modifiers::default(),
                ptt_held: false,
                tx,
            });
        }

        let handle = thread::Builder::new()
            .name("babbles-hook".to_string())
            .spawn(move || {
                // SAFETY: Installing a process-wide WH_KEYBOARD_LL hook on a thread
                // that pumps messages via GetMessageW is documented and valid.
                let hook =
                    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) };
                let Ok(hook) = hook else {
                    return;
                };
                let mut msg = MSG::default();
                // SAFETY: Standard Win32 message loop for the hook thread.
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    // SAFETY: Translates/dispatches messages retrieved by GetMessageW.
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                // SAFETY: Unhooks the valid hook installed on this thread.
                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                }
            })
            .map_err(|e| format!("failed to spawn hook thread: {e}"))?;

        Ok((Self { _thread: handle }, rx))
    }

    /// Update whether Esc should be intercepted by the hook.
    pub fn set_session_active(&self, active: bool) {
        ACTIVE_SESSION.store(active, Ordering::Relaxed);
    }

    /// Clear cached modifier state (call after sleep/resume or session lock).
    pub fn reset_modifiers(&self) {
        if let Ok(mut guard) = HOOK_STATE.lock()
            && let Some(st) = guard.as_mut()
        {
            st.mods = Modifiers::default();
            st.ptt_held = false;
        }
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: Passing negative hook codes straight to CallNextHookEx is required by Win32.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    // SAFETY: For WH_KEYBOARD_LL with code >= 0, lparam points to a valid KBDLLHOOKSTRUCT.
    let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    if kb.flags.contains(LLKHF_INJECTED) {
        // SAFETY: Never intercept our own injected SendInput events.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let msg = wparam.0 as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let vk = kb.vkCode;
    let is_extended = kb.flags.contains(LLKHF_EXTENDED);

    let mut swallow = false;
    if let Ok(mut guard) = HOOK_STATE.try_lock()
        && let Some(st) = guard.as_mut()
    {
        update_modifiers(&mut st.mods, vk, is_down, is_up, is_extended);

        if is_down && vk == VK_ESCAPE.0 as u32 && ACTIVE_SESSION.load(Ordering::Relaxed) {
            let _ = st.tx.send(HotkeyEvent::Esc);
            swallow = true;
        } else if st.toggle.matches(vk, st.mods) {
            if is_down {
                let _ = st.tx.send(HotkeyEvent::ToggleDown);
            }
            swallow = true;
        } else if st.command.matches(vk, st.mods) {
            if is_down {
                let _ = st.tx.send(HotkeyEvent::CommandDown);
            }
            swallow = true;
        } else if st.ptt.matches(vk, st.mods) {
            if is_down {
                if !st.ptt_held {
                    st.ptt_held = true;
                    let _ = st.tx.send(HotkeyEvent::PttDown);
                }
                swallow = true;
            } else if is_up && st.ptt_held {
                st.ptt_held = false;
                let _ = st.tx.send(HotkeyEvent::PttUp);
                swallow = true;
            }
        } else if is_up && st.ptt_held && vk == st.ptt.vk {
            st.ptt_held = false;
            let _ = st.tx.send(HotkeyEvent::PttUp);
            swallow = true;
        }
    }

    if swallow {
        LRESULT(1)
    } else {
        // SAFETY: Forwards unhandled key events to the next hook in the chain.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }
}

fn update_modifiers(mods: &mut Modifiers, vk: u32, is_down: bool, is_up: bool, extended: bool) {
    let pressed = if is_down {
        true
    } else if is_up {
        false
    } else {
        return;
    };
    if vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32 || vk == VK_CONTROL.0 as u32 {
        mods.ctrl = pressed;
    } else if vk == VK_LSHIFT.0 as u32 || vk == VK_RSHIFT.0 as u32 || vk == VK_SHIFT.0 as u32 {
        mods.shift = pressed;
    } else if vk == VK_LMENU.0 as u32 {
        mods.alt = pressed;
    } else if vk == VK_RMENU.0 as u32 || (vk == VK_MENU.0 as u32 && extended) {
        mods.alt = pressed;
        mods.alt_gr = pressed;
    } else if vk == VK_MENU.0 as u32 {
        mods.alt = pressed;
    }
}

/// Return the currently focused window handle as `u64`.
pub fn foreground_window() -> u64 {
    // SAFETY: GetForegroundWindow takes no parameters and returns a window handle or null.
    unsafe { GetForegroundWindow().0 as usize as u64 }
}

/// Strip CR/LF characters so we never press Enter in target apps.
pub fn sanitize_text(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

/// Insert text into `target_hwnd` with safety checks and clipboard fallback.
pub fn insert_text(text: &str, target_hwnd: u64, force_paste: bool) -> InsertResult {
    let clean = sanitize_text(text);
    if clean.is_empty() {
        return InsertResult::Inserted;
    }

    wait_for_modifiers_released(Duration::from_millis(500));

    if foreground_window() != target_hwnd {
        return InsertResult::FocusChanged;
    }
    if is_window_elevated(target_hwnd) && !is_current_process_elevated() {
        return InsertResult::TargetElevated;
    }

    if !force_paste && clean.chars().count() <= MAX_DIRECT_SEND_CHARS {
        if send_unicode_string(&clean) {
            InsertResult::Inserted
        } else {
            InsertResult::Failed("SendInput failed".to_string())
        }
    } else {
        paste_via_clipboard(&clean)
    }
}

fn wait_for_modifiers_released(timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        // SAFETY: GetAsyncKeyState queries virtual key state without side effects.
        let held = unsafe {
            (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000 != 0)
                || (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000 != 0)
                || (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0)
        };
        if !held {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn send_unicode_string(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().collect();
    // Send one key-down/key-up pair at a time so Windows 11 apps (e.g. Notepad)
    // do not coalesce bursts or auto-repeat stuck Unicode characters.
    for u in units {
        let pair = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        // SAFETY: `pair` is a fixed-size initialized array of `INPUT` structs.
        let sent = unsafe { SendInput(&pair, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != pair.len() {
            return false;
        }
    }
    true
}

fn send_ctrl_v() -> bool {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_CONTROL,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_V,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_V,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_CONTROL,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    // SAFETY: `inputs` is a fixed-size initialized array of `INPUT`.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

fn paste_via_clipboard(text: &str) -> InsertResult {
    let previous = read_clipboard_text();
    if !write_clipboard_text(text) {
        return InsertResult::Failed("failed to write clipboard".to_string());
    }
    let ok = send_ctrl_v();
    thread::sleep(Duration::from_millis(80));
    if let Some(prev) = previous {
        let _ = write_clipboard_text(&prev);
    }
    if ok {
        InsertResult::Inserted
    } else {
        InsertResult::Failed("Ctrl+V SendInput failed".to_string())
    }
}

fn read_clipboard_text() -> Option<String> {
    // SAFETY: Opens and always closes clipboard before returning.
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Public helper to copy text to the Windows clipboard (used by Copy action).
pub fn copy_to_clipboard(text: &str) -> bool {
    write_clipboard_text(text)
}

/// Allocate/show or hide/free the console log window.
pub fn set_console_visible(show: bool) {
    use windows::Win32::System::Console::{AllocConsole, FreeConsole, GetConsoleWindow};
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};

    // SAFETY: Standard Win32 console allocation/visibility APIs.
    unsafe {
        let hwnd = GetConsoleWindow();
        if show {
            if hwnd.0.is_null() {
                let _ = AllocConsole();
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        } else if !hwnd.0.is_null() {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = FreeConsole();
        }
    }
}

/// Launch an executable directly (never via a shell).
pub fn open_app(path: &str) -> Result<(), String> {
    std::process::Command::new(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch '{path}': {e}"))
}

/// Open an `http://` or `https://` URL using the OS default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("only http:// and https:// URLs are allowed".to_string());
    }
    let wide: Vec<u16> = url
        .trim()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: Calls ShellExecuteW with "open" and a validated http/https URL.
    let res = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            windows::core::PCWSTR(wide.as_ptr()),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) > 32 {
        Ok(())
    } else {
        Err("failed to open URL".to_string())
    }
}

/// Press a named key combination (e.g. `"Ctrl+C"`, `"Ctrl+Shift+T"`).
pub fn press_shortcut(spec: &str) -> Result<(), String> {
    let sc = Shortcut::parse(spec)?;
    let mut inputs = Vec::new();
    let push_key = |list: &mut Vec<INPUT>, vk: VIRTUAL_KEY, up: bool| {
        list.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    };
    if sc.ctrl {
        push_key(&mut inputs, VK_CONTROL, false);
    }
    if sc.alt {
        push_key(&mut inputs, VK_MENU, false);
    }
    if sc.shift {
        push_key(&mut inputs, VK_SHIFT, false);
    }
    push_key(&mut inputs, VIRTUAL_KEY(sc.vk as u16), false);
    push_key(&mut inputs, VIRTUAL_KEY(sc.vk as u16), true);
    if sc.shift {
        push_key(&mut inputs, VK_SHIFT, true);
    }
    if sc.alt {
        push_key(&mut inputs, VK_MENU, true);
    }
    if sc.ctrl {
        push_key(&mut inputs, VK_CONTROL, true);
    }
    // SAFETY: `inputs` is a contiguous slice of initialized `INPUT` structs.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err("SendInput failed for shortcut".to_string())
    }
}

fn write_clipboard_text(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: Allocates moveable global memory, copies UTF-16 null-terminated text,
    // and transfers ownership to the clipboard on SetClipboardData success.
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

fn is_current_process_elevated() -> bool {
    // SAFETY: Queries elevation token on current process handle and closes token handle.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let elevated = token_is_elevated(token);
        let _ = CloseHandle(token);
        elevated
    }
}

fn is_window_elevated(hwnd: u64) -> bool {
    let hwnd = HWND(hwnd as usize as *mut core::ffi::c_void);
    let mut pid = 0_u32;
    // SAFETY: Queries owning process ID for a window handle, then opens limited query token.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let elevated = if OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token).is_ok() {
            let e = token_is_elevated(token);
            let _ = CloseHandle(token);
            e
        } else {
            false
        };
        let _ = CloseHandle(proc_handle);
        elevated
    }
}

unsafe fn token_is_elevated(token: HANDLE) -> bool {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut ret_len = 0_u32;
    // SAFETY: Valid token handle and properly sized output struct pointer.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok()
    };
    ok && elevation.TokenIsElevated != 0
}
