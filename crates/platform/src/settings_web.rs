//! Modern HTML Settings UI served on loopback (`127.0.0.1:0`, zero external network).
//!
//! Opens in Edge/Chrome `--app=` mode when available so it feels like a native dark-mode
//! desktop window, embedding the approved HTML UI and `babbles_logo.ico` directly into
//! the binary. Zero extra WebView2/Tauri crate bloat.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use babbles_core::Config;
use serde::Serialize;

const SETTINGS_HTML: &str = include_str!("../../app/settings-prototype/index.html");
const LOGO_ICO: &[u8] = include_bytes!("../../../babbles_logo.ico");

#[derive(Serialize)]
struct UiState<'a> {
    config: &'a Config,
    mics: &'a [String],
}

/// Open the modern HTML Settings UI on an ephemeral loopback port.
/// Returns a receiver yielding updated `Config` values whenever the user clicks Save & Apply.
pub fn open_settings_web(initial: Config, available_mics: Vec<String>) -> mpsc::Receiver<Config> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("babbles-settings-ui".to_string())
        .spawn(move || run_server(initial, available_mics, tx));
    rx
}

fn run_server(mut cfg: Config, mics: Vec<String>, tx: mpsc::Sender<Config>) {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    let url = format!("http://127.0.0.1:{}/", addr.port());
    launch_app_window(&url);

    for stream in listener.incoming().flatten() {
        let should_stop = handle_connection(stream, &mut cfg, &mics, &tx);
        if should_stop {
            break;
        }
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

fn launch_app_window(url: &str) {
    let edge_paths = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    for exe in edge_paths {
        if Path::new(exe).exists()
            && std::process::Command::new(exe)
                .arg(format!("--app={url}"))
                .arg("--window-size=1020,720")
                .spawn()
                .is_ok()
        {
            return;
        }
    }
    #[cfg(windows)]
    {
        let _ = crate::win::open_url(url);
    }
}
