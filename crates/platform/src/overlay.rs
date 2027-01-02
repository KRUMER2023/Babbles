//! Native Windows floating recording pill (`WS_EX_NOACTIVATE | WS_EX_LAYERED`)
//! and system tray icon (`Shell_NotifyIconW`).
//!
//! Optimized for low CPU and zero per-frame GDI allocations:
//! - Reuses a single persistent `CreateDIBSection` + compatible DC across all frames.
//! - Skips repaints while idle & settled (near 0% idle CPU).
//! - Supports hiding the pill completely via `set_visible(false)` (`SW_HIDE`).
//!
//! All `unsafe` code is confined to this module with `SAFETY:` comments.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, GetSystemMetrics, HICON, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON,
    KillTimer, LR_DEFAULTSIZE, LR_LOADFROMFILE, LoadCursorW, LoadIconW, LoadImageW, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SW_HIDE,
    SW_SHOWNOACTIVATE, SetForegroundWindow, SetTimer, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP,
    WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;

const MENU_PAUSE: u32 = 1001;
const MENU_COPY_LAST: u32 = 1002;
const MENU_SETTINGS: u32 = 1003;
const MENU_REDUCED_MOTION: u32 = 1004;
const MENU_SHOW_PILL: u32 = 1005;
const MENU_QUIT: u32 = 1006;

const CANVAS_W: i32 = 212;
const CANVAS_H: i32 = 44;

/// Pill visual states matching the approved prototype.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PillState {
    Idle = 0,
    Silent = 1,
    Recording = 2,
    Processing = 3,
    Failure = 4,
    Success = 5,
}

impl PillState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Silent,
            2 => Self::Recording,
            3 => Self::Processing,
            4 => Self::Failure,
            5 => Self::Success,
            _ => Self::Idle,
        }
    }
}

/// User actions originating from the pill or system tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAction {
    ToggleListen,
    Cancel,
    CopyLast,
    OpenSettings,
    TogglePause,
    ToggleReducedMotion,
    ToggleShowPill,
    Quit,
}

struct SharedUi {
    state: AtomicU8,
    level_bits: AtomicU32,
    reduced_motion: AtomicBool,
    show_pill: AtomicBool,
    paused: AtomicBool,
    dirty: AtomicBool,
}

static SHARED: SharedUi = SharedUi {
    state: AtomicU8::new(PillState::Idle as u8),
    level_bits: AtomicU32::new(0),
    reduced_motion: AtomicBool::new(false),
    show_pill: AtomicBool::new(true),
    paused: AtomicBool::new(false),
    dirty: AtomicBool::new(true),
};

/// Handle controlling the native floating pill overlay and tray icon.
pub struct PillOverlay {
    _thread: thread::JoinHandle<()>,
}

impl PillOverlay {
    /// Spawn the floating pill and system tray icon on a dedicated UI thread.
    pub fn spawn(
        reduced_motion: bool,
        show_pill: bool,
    ) -> Result<(Self, mpsc::Receiver<UiAction>), String> {
        SHARED
            .reduced_motion
            .store(reduced_motion, Ordering::Relaxed);
        SHARED.show_pill.store(show_pill, Ordering::Relaxed);
        SHARED.state.store(PillState::Idle as u8, Ordering::Relaxed);
        SHARED
            .level_bits
            .store(0.0_f32.to_bits(), Ordering::Relaxed);
        SHARED.dirty.store(true, Ordering::Relaxed);

        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("babbles-ui".to_string())
            .spawn(move || run_ui_thread(tx))
            .map_err(|e| format!("failed to spawn UI thread: {e}"))?;

        Ok((Self { _thread: handle }, rx))
    }

    pub fn set_state(&self, state: PillState) {
        if SHARED.state.swap(state as u8, Ordering::Relaxed) != state as u8 {
            SHARED.dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn set_level(&self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        SHARED
            .level_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        SHARED.dirty.store(true, Ordering::Relaxed);
    }

    pub fn set_reduced_motion(&self, enabled: bool) {
        SHARED.reduced_motion.store(enabled, Ordering::Relaxed);
        SHARED.dirty.store(true, Ordering::Relaxed);
    }

    pub fn set_show_pill(&self, show: bool) {
        SHARED.show_pill.store(show, Ordering::Relaxed);
        SHARED.dirty.store(true, Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        SHARED.paused.store(paused, Ordering::Relaxed);
        SHARED.dirty.store(true, Ordering::Relaxed);
    }
}

/// Persistent GDI resources reused across frames (zero per-frame alloc/free).
struct GdiSurface {
    screen_dc: HDC,
    mem_dc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
}

impl GdiSurface {
    unsafe fn new() -> Option<Self> {
        // SAFETY: Allocates one top-down 32-bit BGRA DIB section owned until Drop.
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: CANVAS_W,
                    biHeight: -CANVAS_H,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut raw_bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut raw_bits, None, 0)
                .ok()?;
            if raw_bits.is_null() {
                let _ = DeleteObject(hbmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, hbmp.into());
            Some(Self {
                screen_dc,
                mem_dc,
                hbmp,
                old_obj,
                bits: raw_bits as *mut u32,
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u32] {
        // SAFETY: `self.bits` points to `CANVAS_W * CANVAS_H` initialized u32 pixels
        // for the entire lifetime of `GdiSurface`.
        unsafe { std::slice::from_raw_parts_mut(self.bits, (CANVAS_W * CANVAS_H) as usize) }
    }

    unsafe fn present(&self, hwnd: HWND) {
        let size = SIZE {
            cx: CANVAS_W,
            cy: CANVAS_H,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: Valid layered HWND and persistent compatible DC/DIB owned by self.
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                Some(self.screen_dc),
                None,
                Some(&size),
                Some(self.mem_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for GdiSurface {
    fn drop(&mut self) {
        // SAFETY: Releases GDI handles allocated in `GdiSurface::new`.
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.hbmp.into());
            let _ = DeleteDC(self.mem_dc);
            let _ = ReleaseDC(None, self.screen_dc);
        }
    }
}

struct RenderAnim {
    start: Instant,
    cur_w: f32,
    cur_h: f32,
    bars: [f32; 9],
    tx: mpsc::Sender<UiAction>,
    hovered: bool,
    visible: bool,
    last_reduced: bool,
    surface: Option<GdiSurface>,
    win_x: i32,
    win_y: i32,
}

const BAR_WEIGHTS: [f32; 9] = [0.35, 0.58, 0.85, 0.96, 1.0, 0.82, 0.65, 0.45, 0.30];

thread_local! {
    static ANIM: std::cell::RefCell<Option<RenderAnim>> = const { std::cell::RefCell::new(None) };
}

fn run_ui_thread(tx: mpsc::Sender<UiAction>) {
    // SAFETY: Standard Win32 window creation and message pump on its own UI thread.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("BabblesPillWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: HINSTANCE(hinst.0),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let win_x = (screen_w - CANVAS_W) / 2;
        let win_y = 10;

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("Babbles"),
            WS_POPUP,
            win_x,
            win_y,
            CANVAS_W,
            CANVAS_H,
            None,
            None,
            Some(HINSTANCE(hinst.0)),
            None,
        );
        let Ok(hwnd) = hwnd else {
            return;
        };

        let show = SHARED.show_pill.load(Ordering::Relaxed);
        let surface = GdiSurface::new();
        ANIM.with(|cell| {
            *cell.borrow_mut() = Some(RenderAnim {
                start: Instant::now(),
                cur_w: 68.0,
                cur_h: 14.0,
                bars: [4.5; 9],
                tx,
                hovered: false,
                visible: show,
                last_reduced: SHARED.reduced_motion.load(Ordering::Relaxed),
                surface,
                win_x,
                win_y,
            });
        });

        let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        let _ = SetTimer(Some(hwnd), TIMER_ID, 16, None);
        add_tray_icon(hwnd);
        if show {
            paint_layered(hwnd);
        }

        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(Some(hwnd), TIMER_ID);
        remove_tray_icon(hwnd);
        // Drop GdiSurface on the UI thread where it was created.
        ANIM.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

unsafe fn add_tray_icon(hwnd: HWND) {
    // SAFETY: Loads babbles_logo.ico if present, otherwise falls back to IDI_APPLICATION.
    let custom_icon = unsafe { load_tray_icon() };
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: custom_icon,
        ..Default::default()
    };
    let tip = "Babbles — Offline Dictation";
    for (i, u) in tip.encode_utf16().take(127).enumerate() {
        nid.szTip[i] = u;
    }
    // SAFETY: Valid NOTIFYICONDATAW registered to this thread's HWND.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

pub(crate) unsafe fn load_tray_icon() -> HICON {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("babbles_logo.ico"));
    }
    candidates.push(std::path::PathBuf::from("babbles_logo.ico"));

    for path in candidates {
        if path.exists() {
            let wide: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `wide` is null-terminated UTF-16 path to an existing `.ico` file.
            if let Ok(handle) = unsafe {
                LoadImageW(
                    None,
                    PCWSTR(wide.as_ptr()),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                )
            } && !handle.is_invalid()
            {
                return HICON(handle.0);
            }
        }
    }

    // SAFETY: Fallback to standard system application icon.
    unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: Removes the tray icon added by `add_tray_icon`.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            // SAFETY: Repaints only when visible and state/hover/animation requires it.
            unsafe { paint_layered(hwnd) };
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let state = PillState::from_u8(SHARED.state.load(Ordering::Relaxed));
            ANIM.with(|cell| {
                if let Some(anim) = cell.borrow().as_ref() {
                    let action = match state {
                        PillState::Processing => {
                            if x > (CANVAS_W as f32) * 0.65 {
                                UiAction::Cancel
                            } else {
                                return;
                            }
                        }
                        PillState::Failure => {
                            if x > (CANVAS_W as f32) * 0.55 {
                                UiAction::CopyLast
                            } else {
                                return;
                            }
                        }
                        _ => UiAction::ToggleListen,
                    };
                    let _ = anim.tx.send(action);
                }
            });
            LRESULT(0)
        }
        WM_TRAY => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP {
                // SAFETY: Shows the tray context menu at the cursor position.
                unsafe { show_tray_menu(hwnd) };
            } else if mouse_msg == WM_LBUTTONUP {
                ANIM.with(|cell| {
                    if let Some(anim) = cell.borrow().as_ref() {
                        let _ = anim.tx.send(UiAction::ToggleListen);
                    }
                });
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Exits this UI thread's message loop cleanly.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => {
            // SAFETY: Standard fallback window procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    // SAFETY: Creates, displays, and destroys a Win32 popup menu on the UI thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let paused = SHARED.paused.load(Ordering::Relaxed);
        let reduced = SHARED.reduced_motion.load(Ordering::Relaxed);
        let show_pill = SHARED.show_pill.load(Ordering::Relaxed);

        let pause_label = if paused {
            w!("Resume Listening")
        } else {
            w!("Pause Listening")
        };
        let _ = AppendMenuW(menu, MF_STRING, MENU_PAUSE as usize, pause_label);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_COPY_LAST as usize,
            w!("Copy Last Dictation"),
        );
        let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS as usize, w!("Settings..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        let show_flags = if show_pill {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(
            menu,
            show_flags,
            MENU_SHOW_PILL as usize,
            w!("Show Floating Pill"),
        );

        let rm_flags = if reduced {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(
            menu,
            rm_flags,
            MENU_REDUCED_MOTION as usize,
            w!("Reduced Motion (Single Bar)"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, w!("Quit Babbles"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);

        let action = match cmd.0 as u32 {
            MENU_PAUSE => Some(UiAction::TogglePause),
            MENU_COPY_LAST => Some(UiAction::CopyLast),
            MENU_SETTINGS => Some(UiAction::OpenSettings),
            MENU_SHOW_PILL => Some(UiAction::ToggleShowPill),
            MENU_REDUCED_MOTION => Some(UiAction::ToggleReducedMotion),
            MENU_QUIT => Some(UiAction::Quit),
            _ => None,
        };
        if let Some(act) = action {
            ANIM.with(|cell| {
                if let Some(anim) = cell.borrow().as_ref() {
                    let _ = anim.tx.send(act);
                }
            });
            if act == UiAction::Quit {
                PostQuitMessage(0);
            }
        }
    }
}

unsafe fn paint_layered(hwnd: HWND) {
    let show_pill = SHARED.show_pill.load(Ordering::Relaxed);
    let state = PillState::from_u8(SHARED.state.load(Ordering::Relaxed));
    let level = f32::from_bits(SHARED.level_bits.load(Ordering::Relaxed));
    let reduced = SHARED.reduced_motion.load(Ordering::Relaxed);

    ANIM.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(anim) = borrow.as_mut() else {
            return;
        };

        // Handle Show / Hide Pill toggle cleanly with zero wasted CPU.
        if show_pill != anim.visible {
            anim.visible = show_pill;
            // SAFETY: Valid HWND owned by this thread.
            unsafe {
                let _ = ShowWindow(
                    hwnd,
                    if show_pill {
                        SW_SHOWNOACTIVATE
                    } else {
                        SW_HIDE
                    },
                );
            }
            if show_pill {
                SHARED.dirty.store(true, Ordering::Relaxed);
            }
        }
        if !anim.visible {
            return;
        }

        // Detect reduced_motion toggle immediately and reset bar state cleanly.
        if reduced != anim.last_reduced {
            anim.last_reduced = reduced;
            if !reduced {
                anim.bars = [4.5; 9];
            }
            SHARED.dirty.store(true, Ordering::Relaxed);
        }

        // Check cursor hover over the centered pill.
        let mut pt = POINT::default();
        // SAFETY: Reads global cursor coordinates.
        let hovered = unsafe {
            let _ = GetCursorPos(&mut pt);
            pt.x >= anim.win_x
                && pt.x <= anim.win_x + CANVAS_W
                && pt.y >= anim.win_y
                && pt.y <= anim.win_y + CANVAS_H
        };
        let hover_changed = hovered != anim.hovered;
        anim.hovered = hovered;

        let (target_w, target_h) = match state {
            PillState::Idle if hovered => (146.0, 36.0),
            PillState::Idle => (68.0, 14.0),
            PillState::Failure => (196.0, 36.0),
            _ => (146.0, 36.0),
        };

        let animating_size =
            (target_w - anim.cur_w).abs() > 0.35 || (target_h - anim.cur_h).abs() > 0.35;
        let active_motion = matches!(state, PillState::Recording | PillState::Processing);
        let dirty = SHARED.dirty.swap(false, Ordering::Relaxed);

        if !dirty && !hover_changed && !animating_size && !active_motion {
            return;
        }

        if animating_size {
            anim.cur_w += (target_w - anim.cur_w) * 0.34;
            anim.cur_h += (target_h - anim.cur_h) * 0.34;
        } else {
            anim.cur_w = target_w;
            anim.cur_h = target_h;
        }

        let t = anim.start.elapsed().as_secs_f32();
        if let Some(surface) = anim.surface.as_mut() {
            render_pill_pixels(
                surface.pixels_mut(),
                anim.cur_w,
                anim.cur_h,
                state,
                hovered,
                level,
                reduced,
                t,
                &mut anim.bars,
            );
            // SAFETY: Valid HWND and persistent GdiSurface.
            unsafe { surface.present(hwnd) };
        }
    });
}

#[derive(Clone, Copy)]
struct Rgba(f32, f32, f32, f32);

#[allow(clippy::too_many_arguments)]
fn render_pill_pixels(
    buf: &mut [u32],
    w: f32,
    h: f32,
    state: PillState,
    hovered: bool,
    level: f32,
    reduced: bool,
    t: f32,
    bars: &mut [f32; 9],
) {
    buf.fill(0);
    let cx = CANVAS_W as f32 / 2.0;
    let cy = CANVAS_H as f32 / 2.0;
    let hw = w / 2.0;
    let hh = h / 2.0;
    let radius = hh;

    // Bounding box to avoid touching transparent pixels outside the pill.
    let x0 = ((cx - hw - 1.5).floor() as i32).max(0);
    let x1 = ((cx + hw + 1.5).ceil() as i32).min(CANVAS_W - 1);
    let y0 = ((cy - hh - 1.5).floor() as i32).max(0);
    let y1 = ((cy + hh + 1.5).ceil() as i32).min(CANVAS_H - 1);

    // 1. Dark capsule background + hairline border.
    for py in y0..=y1 {
        for px in x0..=x1 {
            let x = px as f32 + 0.5 - cx;
            let y = py as f32 + 0.5 - cy;
            let d = sd_round_rect(x, y, hw, hh, radius);
            if d < 1.0 {
                let cov = (1.0 - d).clamp(0.0, 1.0);
                let is_border = d > -1.1;
                let (r, g, b, a) = if is_border {
                    (255.0, 255.0, 255.0, cov * 0.18)
                } else {
                    (18.0, 19.0, 22.0, cov * 0.94)
                };
                blend_px(buf, px, py, r, g, b, a);
            }
        }
    }

    if w <= 100.0 {
        return;
    }

    let left_badge_x = cx - hw + 20.0;

    // 2. Left status badge.
    match state {
        PillState::Silent | PillState::Recording => {
            draw_circle(buf, left_badge_x, cy, 6.0, Rgba(255.0, 59.0, 48.0, 1.0));
        }
        PillState::Processing => {
            draw_spinner(buf, left_badge_x, cy, 7.0, t * 6.0);
        }
        PillState::Failure => {
            draw_circle(buf, left_badge_x, cy, 7.0, Rgba(250.0, 204.0, 21.0, 1.0));
        }
        PillState::Success => {
            draw_circle(buf, left_badge_x, cy, 7.5, Rgba(34.0, 197.0, 94.0, 1.0));
        }
        PillState::Idle => {}
    }

    // 3. Center bars (still equal-height on hover & silent; animated on recording).
    if reduced && matches!(state, PillState::Recording | PillState::Processing) {
        let bar_w = (20.0 + level * 66.0).min(76.0);
        draw_round_rect_fill(
            buf,
            cx,
            cy,
            bar_w / 2.0,
            2.8,
            2.8,
            Rgba(248.0, 250.0, 252.0, 0.95),
        );
    } else {
        let bar_spacing = 7.5;
        let start_x = cx - 4.0 * bar_spacing
            + if matches!(state, PillState::Idle) && hovered {
                0.0
            } else {
                4.0
            };
        for (i, bh) in bars.iter_mut().enumerate() {
            let (target_h, alpha) = match state {
                PillState::Recording => {
                    let wave = 0.5 + 0.5 * (t * 8.5 - i as f32 * 0.65).sin();
                    let amp = level.max(0.22) * 18.0 * BAR_WEIGHTS[i];
                    (4.5 + wave * amp, 0.96)
                }
                PillState::Silent => (4.5, 0.85),
                PillState::Idle if hovered => (4.5, 0.85),
                PillState::Processing | PillState::Failure | PillState::Success => (3.5, 0.38),
                PillState::Idle => (0.0, 0.0),
            };
            let coeff = if target_h > *bh { 0.48 } else { 0.25 };
            *bh += (target_h - *bh) * coeff;
            if *bh > 0.5 && alpha > 0.01 {
                draw_round_rect_fill(
                    buf,
                    start_x + i as f32 * bar_spacing,
                    cy,
                    1.6,
                    *bh / 2.0,
                    1.6,
                    Rgba(255.0, 255.0, 255.0, alpha),
                );
            }
        }
    }

    // 4. Right button indicator (cancel X during processing, Copy badge on failure).
    if state == PillState::Processing {
        let rx = cx + hw - 18.0;
        draw_circle(buf, rx, cy, 8.5, Rgba(255.0, 255.0, 255.0, 0.14));
        draw_x_mark(buf, rx, cy, 3.2, Rgba(235.0, 238.0, 244.0, 0.95));
    } else if state == PillState::Failure {
        let rx = cx + hw - 26.0;
        draw_round_rect_fill(buf, rx, cy, 18.0, 9.5, 9.5, Rgba(255.0, 255.0, 255.0, 0.18));
    }
}

fn sd_round_rect(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn draw_round_rect_fill(buf: &mut [u32], cx: f32, cy: f32, hw: f32, hh: f32, r: f32, c: Rgba) {
    let x0 = ((cx - hw - 1.5).floor() as i32).max(0);
    let x1 = ((cx + hw + 1.5).ceil() as i32).min(CANVAS_W - 1);
    let y0 = ((cy - hh - 1.5).floor() as i32).max(0);
    let y1 = ((cy + hh + 1.5).ceil() as i32).min(CANVAS_H - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let d = sd_round_rect(px as f32 + 0.5 - cx, py as f32 + 0.5 - cy, hw, hh, r);
            if d < 1.0 {
                let cov = (1.0 - d).clamp(0.0, 1.0);
                blend_px(buf, px, py, c.0, c.1, c.2, c.3 * cov);
            }
        }
    }
}

fn draw_circle(buf: &mut [u32], cx: f32, cy: f32, r: f32, c: Rgba) {
    let x0 = ((cx - r - 1.5).floor() as i32).max(0);
    let x1 = ((cx + r + 1.5).ceil() as i32).min(CANVAS_W - 1);
    let y0 = ((cy - r - 1.5).floor() as i32).max(0);
    let y1 = ((cy + r + 1.5).ceil() as i32).min(CANVAS_H - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt() - r;
            if d < 1.0 {
                let cov = (1.0 - d).clamp(0.0, 1.0);
                blend_px(buf, px, py, c.0, c.1, c.2, c.3 * cov);
            }
        }
    }
}

fn draw_spinner(buf: &mut [u32], cx: f32, cy: f32, r: f32, angle: f32) {
    let x0 = ((cx - r - 2.5).floor() as i32).max(0);
    let x1 = ((cx + r + 2.5).ceil() as i32).min(CANVAS_W - 1);
    let y0 = ((cy - r - 2.5).floor() as i32).max(0);
    let y1 = ((cy + r + 2.5).ceil() as i32).min(CANVAS_H - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring_d = (dist - r).abs() - 1.2;
            if ring_d < 1.0 {
                let cov = (1.0 - ring_d).clamp(0.0, 1.0);
                let mut a = dy.atan2(dx) - angle;
                while a < 0.0 {
                    a += std::f32::consts::TAU;
                }
                let arc = if a < 2.2 { 1.0 } else { 0.25 };
                blend_px(buf, px, py, 59.0, 130.0, 246.0, cov * arc);
            }
        }
    }
}

fn draw_x_mark(buf: &mut [u32], cx: f32, cy: f32, half: f32, c: Rgba) {
    let x0 = ((cx - half - 1.5).floor() as i32).max(0);
    let x1 = ((cx + half + 1.5).ceil() as i32).min(CANVAS_W - 1);
    let y0 = ((cy - half - 1.5).floor() as i32).max(0);
    let y1 = ((cy + half + 1.5).ceil() as i32).min(CANVAS_H - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d1 = (dx - dy).abs() / std::f32::consts::SQRT_2 - 0.7;
            let d2 = (dx + dy).abs() / std::f32::consts::SQRT_2 - 0.7;
            let d = d1.min(d2);
            if d < 1.0 {
                let cov = (1.0 - d).clamp(0.0, 1.0);
                blend_px(buf, px, py, c.0, c.1, c.2, c.3 * cov);
            }
        }
    }
}

#[inline]
fn blend_px(buf: &mut [u32], x: i32, y: i32, sr: f32, sg: f32, sb: f32, sa: f32) {
    if !(0..CANVAS_W).contains(&x) || !(0..CANVAS_H).contains(&y) {
        return;
    }
    let idx = (y * CANVAS_W + x) as usize;
    let dst = buf[idx];
    let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
    let dr = ((dst >> 16) & 0xFF) as f32;
    let dg = ((dst >> 8) & 0xFF) as f32;
    let db = (dst & 0xFF) as f32;

    let out_a = sa + da * (1.0 - sa);
    let out_r = (sr * sa + dr * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let out_g = (sg * sa + dg * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let out_b = (sb * sa + db * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let out_a_u = (out_a * 255.0).clamp(0.0, 255.0) as u32;

    buf[idx] = (out_a_u << 24) | (out_r << 16) | (out_g << 8) | out_b;
}
