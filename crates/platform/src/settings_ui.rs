//! Native Windows Settings window with a Custom Commands table
//! (`Phrase` | `Action` | `Target`) supporting Add, Update, and Delete.
//!
//! Zero WebView2 or extra crate overhead; opens directly from the tray menu.
//! All `unsafe` code is confined to this module with `SAFETY:` comments.

use std::sync::mpsc;
use std::thread;

use babbles_core::{CommandEntry, Config};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET, DEFAULT_GUI_FONT, DEFAULT_PITCH, DEFAULT_QUALITY,
    FF_DONTCARE, FONT_CLIP_PRECISION, FW_NORMAL, GetStockObject, HBRUSH, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LVCF_FMT, LVCF_TEXT,
    LVCF_WIDTH, LVCFMT_LEFT, LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS, LVM_GETITEMCOUNT,
    LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETITEMTEXTW, LVNI_SELECTED, LVS_EX_FULLROWSELECT, LVS_EX_GRIDLINES, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR, WC_LISTVIEWW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN, GetMessageW,
    GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW, LoadCursorW, PostQuitMessage,
    RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow, SetWindowTextW, ShowWindow,
    TranslateMessage, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_NOTIFY, WM_SETFONT, WNDCLASSW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

const ID_PTT: usize = 201;
const ID_TOGGLE: usize = 202;
const ID_CMD_HK: usize = 203;
const ID_THREADS: usize = 204;
const ID_BEAM: usize = 205;
const ID_PREROLL: usize = 206;
const ID_SHOW_PILL: usize = 207;
const ID_REDUCED_MOTION: usize = 208;
const ID_GLOSSARY: usize = 209;

const ID_CMD_LIST: usize = 220;
const ID_CMD_PHRASE: usize = 221;
const ID_CMD_ACTION: usize = 222;
const ID_CMD_TARGET: usize = 223;
const ID_CMD_ADD: usize = 224;
const ID_CMD_UPDATE: usize = 225;
const ID_CMD_DELETE: usize = 226;

const ID_SAVE: usize = 240;
const ID_CANCEL: usize = 241;
const ID_MIC: usize = 242;

const BST_CHECKED: usize = 1;
const LVN_FIRST: u32 = 0u32.wrapping_sub(100);
const LVN_ITEMCHANGED: u32 = LVN_FIRST.wrapping_sub(1);

const ACTIONS: [&str; 3] = ["open_app", "open_url", "keys"];

struct SettingsState {
    cfg: Config,
    commands: Vec<CommandEntry>,
    selected_idx: Option<usize>,
    tx: mpsc::Sender<Config>,
    hwnd_ptt: HWND,
    hwnd_toggle: HWND,
    hwnd_cmd_hk: HWND,
    hwnd_threads: HWND,
    hwnd_beam: HWND,
    hwnd_preroll: HWND,
    hwnd_mic: HWND,
    mics: Vec<String>,
    hwnd_show_pill: HWND,
    hwnd_reduced: HWND,
    hwnd_glossary: HWND,
    hwnd_list: HWND,
    hwnd_phrase: HWND,
    hwnd_action: HWND,
    hwnd_target: HWND,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<SettingsState>> = const { std::cell::RefCell::new(None) };
    static FONT: std::cell::RefCell<HFONT> = const { std::cell::RefCell::new(HFONT(std::ptr::null_mut())) };
}

/// Open the native Settings window on a background thread.
/// Returns a receiver that yields the updated `Config` when the user clicks Save & Apply.
pub fn open_settings_window(
    initial: Config,
    available_mics: Vec<String>,
) -> mpsc::Receiver<Config> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("babbles-settings".to_string())
        .spawn(move || run_settings_window(initial, available_mics, tx));
    rx
}

fn run_settings_window(cfg: Config, available_mics: Vec<String>, tx: mpsc::Sender<Config>) {
    // SAFETY: Initializes common controls, creates a Win32 window and child controls on this thread.
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let app_icon = crate::overlay::load_tray_icon();
        let class_name = w!("BabblesSettingsWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(settings_proc),
            hInstance: HINSTANCE(hinst.0),
            lpszClassName: class_name,
            hIcon: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut core::ffi::c_void),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("Babbles Settings"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            240,
            120,
            640,
            600,
            None,
            None,
            Some(HINSTANCE(hinst.0)),
            None,
        );
        let Ok(hwnd) = hwnd else {
            return;
        };
        // Set both small (title bar) and big (Alt+Tab/taskbar) icons explicitly.
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
            Some(WPARAM(0)),
            Some(LPARAM(app_icon.0 as isize)),
        );
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
            Some(WPARAM(1)),
            Some(LPARAM(app_icon.0 as isize)),
        );

        let font = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            FONT_CLIP_PRECISION(0),
            DEFAULT_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        );
        let font = if font.is_invalid() {
            HFONT(GetStockObject(DEFAULT_GUI_FONT).0)
        } else {
            font
        };
        FONT.with(|f| *f.borrow_mut() = font);

        let h = HINSTANCE(hinst.0);

        // Hotkeys row
        make_label(hwnd, h, w!("Push-to-talk:"), 16, 16, 95, 22, font);
        let hwnd_ptt = make_edit(
            hwnd,
            h,
            &cfg.hotkeys.push_to_talk,
            112,
            14,
            105,
            24,
            ID_PTT,
            font,
        );
        make_label(hwnd, h, w!("Toggle:"), 228, 16, 52, 22, font);
        let hwnd_toggle = make_edit(
            hwnd,
            h,
            &cfg.hotkeys.toggle,
            280,
            14,
            115,
            24,
            ID_TOGGLE,
            font,
        );
        make_label(hwnd, h, w!("Command:"), 406, 16, 70, 22, font);
        let hwnd_cmd_hk = make_edit(
            hwnd,
            h,
            &cfg.hotkeys.command,
            478,
            14,
            130,
            24,
            ID_CMD_HK,
            font,
        );

        // Engine & audio row
        make_label(hwnd, h, w!("Threads:"), 16, 52, 60, 22, font);
        let hwnd_threads = make_edit(
            hwnd,
            h,
            &cfg.engine.threads.to_string(),
            80,
            50,
            48,
            24,
            ID_THREADS,
            font,
        );
        make_label(hwnd, h, w!("Beam:"), 142, 52, 46, 22, font);
        let hwnd_beam = make_edit(
            hwnd,
            h,
            &cfg.engine.beam.to_string(),
            190,
            50,
            48,
            24,
            ID_BEAM,
            font,
        );
        make_label(hwnd, h, w!("Pre-roll (ms):"), 254, 52, 86, 22, font);
        let hwnd_preroll = make_edit(
            hwnd,
            h,
            &cfg.audio.preroll_ms.to_string(),
            342,
            50,
            62,
            24,
            ID_PREROLL,
            font,
        );
        make_label(hwnd, h, w!("Mic:"), 414, 52, 34, 22, font);
        let hwnd_mic = CreateWindowExW(
            Default::default(),
            w!("COMBOBOX"),
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            448,
            50,
            160,
            160,
            Some(hwnd),
            Some(HMENU(ID_MIC as *mut core::ffi::c_void)),
            Some(h),
            None,
        )
        .unwrap_or_default();
        apply_font(hwnd_mic, font);
        let mut mic_choices = vec!["default".to_string()];
        for m in available_mics {
            if m != "default" && !mic_choices.contains(&m) {
                mic_choices.push(m);
            }
        }
        for m in &mic_choices {
            let wm = to_wide(m);
            SendMessageW(
                hwnd_mic,
                CB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(wm.as_ptr() as isize)),
            );
        }
        let mic_idx = mic_choices
            .iter()
            .position(|m| m == &cfg.audio.device)
            .unwrap_or(0);
        SendMessageW(
            hwnd_mic,
            CB_SETCURSEL,
            Some(WPARAM(mic_idx)),
            Some(LPARAM(0)),
        );

        // UI checkboxes
        let hwnd_show_pill = make_checkbox(
            hwnd,
            h,
            w!("Show floating pill"),
            16,
            86,
            160,
            22,
            ID_SHOW_PILL,
            cfg.ui.show_pill,
            font,
        );
        let hwnd_reduced = make_checkbox(
            hwnd,
            h,
            w!("Reduced motion (single steady bar)"),
            190,
            86,
            260,
            22,
            ID_REDUCED_MOTION,
            cfg.ui.reduced_motion,
            font,
        );

        // Glossary
        make_label(
            hwnd,
            h,
            w!("Glossary (one phrase per line):"),
            16,
            118,
            280,
            20,
            font,
        );
        let glossary_text = cfg.glossary.phrases.join("\r\n");
        let hwnd_glossary = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR(to_wide(&glossary_text).as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ),
            16,
            140,
            592,
            72,
            Some(hwnd),
            Some(HMENU(ID_GLOSSARY as *mut core::ffi::c_void)),
            Some(h),
            None,
        )
        .unwrap_or_default();
        apply_font(hwnd_glossary, font);

        // Custom Commands table
        make_label(
            hwnd,
            h,
            w!("Custom Commands (click a row to edit or delete):"),
            16,
            224,
            380,
            20,
            font,
        );
        let hwnd_list = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            WC_LISTVIEWW,
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
                ),
            16,
            246,
            592,
            195,
            Some(hwnd),
            Some(HMENU(ID_CMD_LIST as *mut core::ffi::c_void)),
            Some(h),
            None,
        )
        .unwrap_or_default();
        apply_font(hwnd_list, font);
        SendMessageW(
            hwnd_list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            Some(WPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES) as usize)),
            Some(LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES) as isize)),
        );
        insert_column(hwnd_list, 0, "Phrase", 170);
        insert_column(hwnd_list, 1, "Action", 100);
        insert_column(hwnd_list, 2, "Target", 300);

        // Row editor controls
        make_label(hwnd, h, w!("Phrase:"), 16, 452, 52, 20, font);
        let hwnd_phrase = make_edit(hwnd, h, "", 70, 450, 150, 24, ID_CMD_PHRASE, font);

        make_label(hwnd, h, w!("Action:"), 228, 452, 48, 20, font);
        let hwnd_action = CreateWindowExW(
            Default::default(),
            w!("COMBOBOX"),
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            278,
            450,
            102,
            120,
            Some(hwnd),
            Some(HMENU(ID_CMD_ACTION as *mut core::ffi::c_void)),
            Some(h),
            None,
        )
        .unwrap_or_default();
        apply_font(hwnd_action, font);
        for act in ACTIONS {
            let wact = to_wide(act);
            SendMessageW(
                hwnd_action,
                CB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(wact.as_ptr() as isize)),
            );
        }
        SendMessageW(hwnd_action, CB_SETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)));

        make_label(hwnd, h, w!("Target:"), 388, 452, 46, 20, font);
        let hwnd_target = make_edit(hwnd, h, "", 436, 450, 172, 24, ID_CMD_TARGET, font);

        make_button(hwnd, h, w!("Add"), 16, 484, 80, 28, ID_CMD_ADD, font);
        make_button(hwnd, h, w!("Update"), 104, 484, 80, 28, ID_CMD_UPDATE, font);
        make_button(hwnd, h, w!("Delete"), 192, 484, 80, 28, ID_CMD_DELETE, font);

        make_button(
            hwnd,
            h,
            w!("Save & Apply"),
            428,
            520,
            100,
            30,
            ID_SAVE,
            font,
        );
        make_button(hwnd, h, w!("Cancel"), 536, 520, 72, 30, ID_CANCEL, font);

        let initial_cmds = cfg.commands.clone();
        STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsState {
                cfg,
                commands: initial_cmds,
                selected_idx: None,
                tx,
                hwnd_ptt,
                hwnd_toggle,
                hwnd_cmd_hk,
                hwnd_threads,
                hwnd_beam,
                hwnd_preroll,
                hwnd_mic,
                mics: mic_choices,
                hwnd_show_pill,
                hwnd_reduced,
                hwnd_glossary,
                hwnd_list,
                hwnd_phrase,
                hwnd_action,
                hwnd_target,
            });
        });
        refresh_list();

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        STATE.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_CMD_ADD => on_add_command(),
                ID_CMD_UPDATE => on_update_command(),
                ID_CMD_DELETE => on_delete_command(),
                ID_SAVE => {
                    if let Some(cfg) = collect_config() {
                        STATE.with(|cell| {
                            if let Some(st) = cell.borrow().as_ref() {
                                let _ = st.tx.send(cfg);
                            }
                        });
                    }
                    // SAFETY: Closes this settings window.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                ID_CANCEL => {
                    // SAFETY: Closes this settings window without saving.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            // SAFETY: lparam points to a valid NMHDR for WM_NOTIFY.
            let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
            if hdr.idFrom == ID_CMD_LIST && hdr.code == LVN_ITEMCHANGED {
                on_list_selection_changed();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: Destroys the window on close.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Exits the settings window thread message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => {
            // SAFETY: Default window procedure fallback.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn on_list_selection_changed() {
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        // SAFETY: Queries selected item index in this thread's ListView.
        let sel = unsafe {
            SendMessageW(
                st.hwnd_list,
                LVM_GETNEXTITEM,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(LVNI_SELECTED as isize)),
            )
        };
        if sel.0 >= 0 {
            let idx = sel.0 as usize;
            if let Some(cmd) = st.commands.get(idx) {
                st.selected_idx = Some(idx);
                set_text(st.hwnd_phrase, &cmd.phrase);
                set_text(st.hwnd_target, &cmd.target);
                let act_idx = ACTIONS.iter().position(|&a| a == cmd.action).unwrap_or(0);
                // SAFETY: Valid ComboBox handle on this thread.
                unsafe {
                    SendMessageW(
                        st.hwnd_action,
                        CB_SETCURSEL,
                        Some(WPARAM(act_idx)),
                        Some(LPARAM(0)),
                    );
                }
            }
        }
    });
}

fn on_add_command() {
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        let phrase = get_text(st.hwnd_phrase).trim().to_string();
        let target = get_text(st.hwnd_target).trim().to_string();
        if phrase.is_empty() || target.is_empty() {
            return;
        }
        let action = get_selected_action(st.hwnd_action);
        st.commands.push(CommandEntry {
            phrase,
            action,
            target,
        });
        st.selected_idx = Some(st.commands.len() - 1);
        set_text(st.hwnd_phrase, "");
        set_text(st.hwnd_target, "");
    });
    refresh_list();
}

fn on_update_command() {
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        let Some(idx) = st.selected_idx else {
            return;
        };
        let phrase = get_text(st.hwnd_phrase).trim().to_string();
        let target = get_text(st.hwnd_target).trim().to_string();
        if phrase.is_empty() || target.is_empty() {
            return;
        }
        let action = get_selected_action(st.hwnd_action);
        if let Some(entry) = st.commands.get_mut(idx) {
            entry.phrase = phrase;
            entry.action = action;
            entry.target = target;
        }
    });
    refresh_list();
}

fn on_delete_command() {
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        if let Some(idx) = st.selected_idx
            && idx < st.commands.len()
        {
            st.commands.remove(idx);
            st.selected_idx = None;
            set_text(st.hwnd_phrase, "");
            set_text(st.hwnd_target, "");
        }
    });
    refresh_list();
}

fn refresh_list() {
    STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        // SAFETY: Valid ListView handle owned by this thread.
        unsafe {
            SendMessageW(
                st.hwnd_list,
                LVM_DELETEALLITEMS,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
            for (i, cmd) in st.commands.iter().enumerate() {
                let mut wphrase = to_wide(&cmd.phrase);
                let item = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: i as i32,
                    iSubItem: 0,
                    pszText: windows::core::PWSTR(wphrase.as_mut_ptr()),
                    ..Default::default()
                };
                let count = SendMessageW(
                    st.hwnd_list,
                    LVM_GETITEMCOUNT,
                    Some(WPARAM(0)),
                    Some(LPARAM(0)),
                )
                .0 as i32;
                let mut insert_item = item;
                insert_item.iItem = count;
                SendMessageW(
                    st.hwnd_list,
                    LVM_INSERTITEMW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&insert_item as *const LVITEMW as isize)),
                );

                set_subitem(st.hwnd_list, count, 1, &cmd.action);
                set_subitem(st.hwnd_list, count, 2, &cmd.target);
            }
        }
    });
}

unsafe fn set_subitem(hwnd_list: HWND, row: i32, col: i32, text: &str) {
    let mut wide = to_wide(text);
    let item = LVITEMW {
        iSubItem: col,
        pszText: windows::core::PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: Valid ListView handle and null-terminated UTF-16 buffer for the duration of SendMessageW.
    unsafe {
        SendMessageW(
            hwnd_list,
            LVM_SETITEMTEXTW,
            Some(WPARAM(row as usize)),
            Some(LPARAM(&item as *const LVITEMW as isize)),
        );
    }
}

fn collect_config() -> Option<Config> {
    STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref()?;
        let mut cfg = st.cfg.clone();
        cfg.hotkeys.push_to_talk = get_text(st.hwnd_ptt).trim().to_string();
        cfg.hotkeys.toggle = get_text(st.hwnd_toggle).trim().to_string();
        cfg.hotkeys.command = get_text(st.hwnd_cmd_hk).trim().to_string();
        if let Ok(t) = get_text(st.hwnd_threads).trim().parse::<usize>() {
            cfg.engine.threads = t.clamp(1, 8);
        }
        if let Ok(b) = get_text(st.hwnd_beam).trim().parse::<usize>() {
            cfg.engine.beam = b.clamp(1, 8);
        }
        if let Ok(p) = get_text(st.hwnd_preroll).trim().parse::<u32>() {
            cfg.audio.preroll_ms = p.clamp(0, 1000);
        }
        // SAFETY: Queries selected microphone index from ComboBox on this thread.
        let mic_idx =
            unsafe { SendMessageW(st.hwnd_mic, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 };
        if let Some(m) = st.mics.get(mic_idx as usize) {
            cfg.audio.device = m.clone();
        }
        cfg.ui.show_pill = is_checked(st.hwnd_show_pill);
        cfg.ui.reduced_motion = is_checked(st.hwnd_reduced);
        cfg.glossary.phrases = get_text(st.hwnd_glossary)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        cfg.commands = st.commands.clone();
        Some(cfg)
    })
}

fn get_selected_action(hwnd_cb: HWND) -> String {
    // SAFETY: Queries selected index from ComboBox on this thread.
    let idx = unsafe { SendMessageW(hwnd_cb, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 };
    ACTIONS
        .get(idx as usize)
        .copied()
        .unwrap_or("open_app")
        .to_string()
}

fn is_checked(hwnd: HWND) -> bool {
    // SAFETY: Queries checkbox state on this thread.
    unsafe {
        SendMessageW(hwnd, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 as usize == BST_CHECKED
    }
}

fn get_text(hwnd: HWND) -> String {
    // SAFETY: Reads UTF-16 window text into a correctly sized buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0_u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn set_text(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    // SAFETY: `wide` is null-terminated UTF-16 text.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn apply_font(hwnd: HWND, font: HFONT) {
    // SAFETY: Applies a valid HFONT to a child control.
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

unsafe fn insert_column(hwnd_list: HWND, idx: i32, title: &str, width: i32) {
    let mut wtitle = to_wide(title);
    let col = LVCOLUMNW {
        mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
        fmt: LVCFMT_LEFT,
        cx: width,
        pszText: windows::core::PWSTR(wtitle.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: Valid ListView handle and LVCOLUMNW pointer for the duration of SendMessageW.
    unsafe {
        SendMessageW(
            hwnd_list,
            LVM_INSERTCOLUMNW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(&col as *const LVCOLUMNW as isize)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn make_label(
    parent: HWND,
    hinst: HINSTANCE,
    text: PCWSTR,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    // SAFETY: Creates a static label child window.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            text,
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe { apply_font(hwnd, font) };
    hwnd
}

#[allow(clippy::too_many_arguments)]
unsafe fn make_edit(
    parent: HWND,
    hinst: HINSTANCE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: HFONT,
) -> HWND {
    let wide = to_wide(text);
    // SAFETY: Creates a single-line edit child window.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR(wide.as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut core::ffi::c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe { apply_font(hwnd, font) };
    hwnd
}

#[allow(clippy::too_many_arguments)]
unsafe fn make_checkbox(
    parent: HWND,
    hinst: HINSTANCE,
    text: PCWSTR,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    checked: bool,
    font: HFONT,
) -> HWND {
    // SAFETY: Creates an auto-checkbox child control.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("BUTTON"),
            text,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut core::ffi::c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe {
        apply_font(hwnd, font);
        SendMessageW(
            hwnd,
            BM_SETCHECK,
            Some(WPARAM(if checked { BST_CHECKED } else { 0 })),
            Some(LPARAM(0)),
        );
    }
    hwnd
}

#[allow(clippy::too_many_arguments)]
unsafe fn make_button(
    parent: HWND,
    hinst: HINSTANCE,
    text: PCWSTR,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: HFONT,
) -> HWND {
    // SAFETY: Creates a push button child control.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("BUTTON"),
            text,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut core::ffi::c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe { apply_font(hwnd, font) };
    hwnd
}
