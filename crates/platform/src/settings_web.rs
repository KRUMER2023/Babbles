//! Modern HTML Settings UI served on loopback (`127.0.0.1:0`, zero external network).
//!
//! Opens in Edge/Chrome `--app=` mode when available so it feels like a native dark-mode
//! desktop window, embedding the approved HTML UI and `babbles_logo.ico` directly into
//! the binary. Zero extra WebView2/Tauri crate bloat.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use babbles_core::Config;
use serde::Serialize;

const SETTINGS_HTML: &str = include_str!("../../app/settings-prototype/index.html");
const LOGO_ICO: &[u8] = include_bytes!("../../../babbles_logo.ico");

#[derive(Serialize)]
struct UiState<'a> {
    config: &'a Config,
    mics: &'a [String],
}

/// Handle to the open modern Settings UI window and loopback server thread.
/// Closing or dropping this handle terminates the Edge app window and stops the thread.
pub struct SettingsHandle {
    pub rx: mpsc::Receiver<Config>,
    shutdown: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl SettingsHandle {
    /// Immediately close the Settings window (entire Edge process tree) and stop the server thread.
    pub fn close(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut proc_handle) = guard.take()
        {
            kill_process_tree(&mut proc_handle);
        }
    }
}

fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let pid = child.id().to_string();
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid, "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for SettingsHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Open the modern HTML Settings UI on an ephemeral loopback port.
pub fn open_settings_web(initial: Config, available_mics: Vec<String>) -> SettingsHandle {
    let (tx, rx) = mpsc::channel();
    let shutdown = Arc::new(AtomicBool::new(false));
    let child = Arc::new(Mutex::new(None));

    let shutdown_bg = Arc::clone(&shutdown);
    let child_bg = Arc::clone(&child);
    let _ = thread::Builder::new()
        .name("babbles-settings-ui".to_string())
        .spawn(move || run_server(initial, available_mics, tx, shutdown_bg, child_bg));

    SettingsHandle {
        rx,
        shutdown,
        child,
    }
}

fn run_server(
    mut cfg: Config,
    mics: Vec<String>,
    tx: mpsc::Sender<Config>,
    shutdown: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
) {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let _ = listener.set_nonblocking(true);
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    let url = format!("http://127.0.0.1:{}/", addr.port());
    if let Some(proc_handle) = launch_app_window(&url)
        && let Ok(mut guard) = child.lock()
    {
        *guard = Some(proc_handle);
    }

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                if handle_connection(stream, &mut cfg, &mics, &tx) {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }

    if let Ok(mut guard) = child.lock()
        && let Some(mut proc_handle) = guard.take()
    {
        kill_process_tree(&mut proc_handle);
    }
}

fn handle_connection(
    mut stream: TcpStream,
    cfg: &mut Config,
    mics: &[String],
    tx: &mpsc::Sender<Config>,
) -> bool {
    let mut buf = [0_u8; 65_536];
    let Ok(n) = stream.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            send_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                SETTINGS_HTML.as_bytes(),
            );
        }
        ("GET", "/logo.ico") | ("GET", "/favicon.ico") => {
            send_response(&mut stream, "200 OK", "image/x-icon", LOGO_ICO);
        }
        ("GET", "/api/state") => {
            let state = UiState { config: cfg, mics };
            let body = serde_json::to_vec(&state).unwrap_or_else(|_| b"{}".to_vec());
            send_response(&mut stream, "200 OK", "application/json", &body);
        }
        ("POST", "/api/save") => {
            let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("").trim();
            match serde_json::from_str::<Config>(body_str) {
                Ok(new_cfg) => {
                    *cfg = new_cfg.clone();
                    let _ = tx.send(new_cfg);
                    send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
                }
                Err(err) => {
                    let msg = format!(r#"{{"ok":false,"error":"{err}"}}"#);
                    send_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json",
                        msg.as_bytes(),
                    );
                }
            }
        }
        ("POST", "/api/close") => {
            send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
            return true;
        }
        _ => {
            send_response(&mut stream, "404 Not Found", "text/plain", b"not found");
        }
    }
    false
}

fn send_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn launch_app_window(url: &str) -> Option<Child> {
    let edge_paths = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    let profile_dir =
        std::env::temp_dir().join(format!("babbles-settings-profile-{}", std::process::id()));
    for exe in edge_paths {
        if Path::new(exe).exists()
            && let Ok(child) = std::process::Command::new(exe)
                .arg(format!("--user-data-dir={}", profile_dir.display()))
                .arg(format!("--app={url}"))
                .arg("--window-size=1020,720")
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .spawn()
        {
            return Some(child);
        }
    }
    #[cfg(windows)]
    {
        let _ = crate::win::open_url(url);
    }
    None
}
