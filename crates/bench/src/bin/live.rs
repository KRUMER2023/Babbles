//! M1 live microphone-to-terminal CLI.
//!
//! Captures audio via `babbles-audio` (strictly lock/alloc-free callback),
//! resamples to 16 kHz on a dedicated engine thread waking every ~20 ms,
//! emits `partial`, `commit`, `eou` events with timings and a dropped-sample counter,
//! and recovers from microphone device loss without crashing.
//!
//! Usage:
//!   cargo run --release -p babbles-bench --bin live -- --model models/en-es-it-pt.tzf --vad models/silero_vad.onnx

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use babbles_audio::{CaptureStream, LevelMeter, MonoResampler, PreRollBuffer};
use babbles_engine::{EngineEvent, EngineModels, join_words};

enum WorkerEvent {
    Partial {
        session_id: u64,
        text: String,
        elapsed_ms: f64,
    },
    Commit {
        session_id: u64,
        text: String,
        elapsed_ms: f64,
    },
    Eou {
        session_id: u64,
        at: f32,
        p: f32,
    },
    Stats {
        dropped_samples: u64,
        level: f32,
        sample_rate: u32,
    },
    DeviceError(String),
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut model_path = PathBuf::from("models/en-es-it-pt.tzf");
    let mut vad_path = PathBuf::from("models/silero_vad.onnx");
    let mut threads: usize = 2;
    let mut beam: usize = 4;
    let mut device_name: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--model" if i + 1 < args.len() => {
                model_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--vad" if i + 1 < args.len() => {
                vad_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--threads" if i + 1 < args.len() => {
                threads = args[i + 1].parse().unwrap_or(2);
                i += 2;
            }
            "--beam" if i + 1 < args.len() => {
                beam = args[i + 1].parse().unwrap_or(4);
                i += 2;
            }
            "--device" if i + 1 < args.len() => {
                device_name = Some(args[i + 1].clone());
                i += 2;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    eprintln!(
        "[m1] loading model={} threads={} beam={}",
        model_path.display(),
        threads,
        beam
    );
    let t_load = Instant::now();
    let mut models = EngineModels::load_file(&model_path, &vad_path)
        .unwrap_or_else(|e| panic!("failed to load models: {e}"));
    models.set_threads(threads);
    models
        .warmup("en", beam)
        .unwrap_or_else(|e| panic!("warmup failed: {e}"));
    eprintln!(
        "[m1] ready in {:.0} ms (chunk={} ms). Press Ctrl+C to stop.",
        t_load.elapsed().as_secs_f64() * 1000.0,
        models.chunk_ms()
    );

    let (tx, rx) = mpsc::channel::<WorkerEvent>();
    thread::Builder::new()
        .name("babbles-engine".to_string())
        .spawn(move || run_engine_loop(models, beam, device_name, tx))
        .expect("failed to spawn engine thread");

    let mut last_partial_len = 0_usize;
    let mut last_level_log = Instant::now();
    while let Ok(ev) = rx.recv() {
        match ev {
            WorkerEvent::Partial {
                session_id,
                text,
                elapsed_ms,
            } => {
                let pad = last_partial_len.saturating_sub(text.len());
                print!(
                    "\r[s{session_id} {elapsed_ms:>6.0}ms] {text}{}",
                    " ".repeat(pad)
                );
                let _ = io::stdout().flush();
                last_partial_len = text.len();
            }
            WorkerEvent::Commit {
                session_id,
                text,
                elapsed_ms,
            } => {
                let pad = last_partial_len.saturating_sub(text.len());
                println!(
                    "\r[s{session_id} COMMIT {elapsed_ms:>6.0}ms] {text}{}",
                    " ".repeat(pad)
                );
                last_partial_len = 0;
            }
            WorkerEvent::Eou { session_id, at, p } => {
                eprintln!("\n[s{session_id} eou] at={at:.2}s p={p:.2}");
            }
            WorkerEvent::Stats {
                dropped_samples,
                level,
                sample_rate,
            } => {
                if dropped_samples > 0 || last_level_log.elapsed() >= Duration::from_secs(5) {
                    eprintln!(
                        "\n[m1 stats] sr={sample_rate}Hz level={level:.2} dropped={dropped_samples}"
                    );
                    last_level_log = Instant::now();
                }
            }
            WorkerEvent::DeviceError(msg) => {
                eprintln!("\n[m1 error] {msg}; retrying default device in 1s");
            }
        }
    }
}

fn run_engine_loop(
    models: EngineModels,
    beam: usize,
    mut device_name: Option<String>,
    tx: mpsc::Sender<WorkerEvent>,
) {
    let mut session_id = 0_u64;
    let mut read_buf = vec![0.0_f32; 4096];

    loop {
        let (capture, mut consumer) = match CaptureStream::open(device_name.as_deref()) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = tx.send(WorkerEvent::DeviceError(err));
                // Retry default device on recovery.
                device_name = None;
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };

        let sample_rate = capture.sample_rate();
        let mut resampler = match MonoResampler::new(sample_rate) {
            Ok(r) => r,
            Err(err) => {
                let _ = tx.send(WorkerEvent::DeviceError(err));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let mut meter = LevelMeter::new(16_000, -50.0);
        let mut preroll = PreRollBuffer::new(16_000, 300);

        session_id += 1;
        let mut session = match models.start_session("en", beam, &[]) {
            Ok(s) => s,
            Err(err) => {
                let _ = tx.send(WorkerEvent::DeviceError(err));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let t_session = Instant::now();
        let mut last_stats = Instant::now();

        loop {
            if capture.is_device_lost() {
                // Flush remaining recognized text before reconnecting.
                for ev in session.finish() {
                    emit_event(session_id, t_session, ev, &tx);
                }
                let _ = tx.send(WorkerEvent::DeviceError(
                    "microphone disconnected".to_string(),
                ));
                device_name = None;
                thread::sleep(Duration::from_secs(1));
                break;
            }

            let n = consumer.pop_into(&mut read_buf);
            if n > 0 {
                let pcm16k = match resampler.push(&read_buf[..n]) {
                    Ok(v) => v,
                    Err(err) => {
                        let _ = tx.send(WorkerEvent::DeviceError(err));
                        break;
                    }
                };
                if !pcm16k.is_empty() {
                    preroll.push(&pcm16k);
                    let _ = meter.push(&pcm16k);
                    for ev in session.push(&pcm16k) {
                        emit_event(session_id, t_session, ev, &tx);
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(20));
            }

            if last_stats.elapsed() >= Duration::from_secs(1) {
                let _ = tx.send(WorkerEvent::Stats {
                    dropped_samples: consumer.dropped_samples(),
                    level: meter.current(),
                    sample_rate,
                });
                last_stats = Instant::now();
            }
        }
    }
}

fn emit_event(
    session_id: u64,
    t_session: Instant,
    ev: EngineEvent,
    tx: &mpsc::Sender<WorkerEvent>,
) {
    let elapsed_ms = t_session.elapsed().as_secs_f64() * 1000.0;
    match ev {
        EngineEvent::Partial { open, tail } => {
            let mut combined = open;
            combined.extend(tail);
            let text = join_words(&combined);
            if !text.is_empty() {
                let _ = tx.send(WorkerEvent::Partial {
                    session_id,
                    text,
                    elapsed_ms,
                });
            }
        }
        EngineEvent::Commit(words) => {
            let text = join_words(&words);
            if !text.is_empty() {
                let _ = tx.send(WorkerEvent::Commit {
                    session_id,
                    text,
                    elapsed_ms,
                });
            }
        }
        EngineEvent::Eou { at, p } => {
            let _ = tx.send(WorkerEvent::Eou { session_id, at, p });
        }
    }
}
