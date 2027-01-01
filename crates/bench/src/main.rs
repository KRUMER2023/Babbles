//! M0 benchmark CLI: runs WAV files through `babbles-engine` and reports
//! WER, glossary hit rate, realtime factor (RTF), latency (p50/p95), and peak memory.
//!
//! Usage:
//!   babbles-bench --models-dir models --manifest data/manifest.tsv
//!   babbles-bench --models-dir models --wav clip.wav --ref "hello world"

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use babbles_engine::{EngineEvent, EngineModels, SAMPLE_RATE, join_words};

struct SampleItem {
    wav_path: PathBuf,
    reference: String,
    glossary: Vec<String>,
}

struct RunSummary {
    model: String,
    threads: usize,
    beam: usize,
    wer: f64,
    glossary_hit: Option<f64>,
    rtf: f64,
    first_partial_p50_ms: f64,
    first_partial_p95_ms: f64,
    finish_p50_ms: f64,
    finish_p95_ms: f64,
    peak_rss_mb: Option<f64>,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut models_dir = PathBuf::from("models");
    let mut manifest: Option<PathBuf> = None;
    let mut single_wav: Option<PathBuf> = None;
    let mut single_ref = String::new();
    let mut glossary_file: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--models-dir" if i + 1 < args.len() => {
                models_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--manifest" if i + 1 < args.len() => {
                manifest = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--wav" if i + 1 < args.len() => {
                single_wav = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--ref" if i + 1 < args.len() => {
                single_ref = args[i + 1].clone();
                i += 2;
            }
            "--glossary" if i + 1 < args.len() => {
                glossary_file = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let global_glossary = glossary_file
        .as_deref()
        .map(load_glossary)
        .unwrap_or_default();

    let items = if let Some(path) = manifest {
        load_manifest(&path, &global_glossary)
    } else if let Some(wav) = single_wav {
        vec![SampleItem {
            wav_path: wav,
            reference: single_ref,
            glossary: global_glossary,
        }]
    } else {
        eprintln!(
            "Usage:\n  babbles-bench --models-dir models --manifest data/manifest.tsv [--glossary glossary.txt]\n  babbles-bench --models-dir models --wav clip.wav --ref \"expected text\""
        );
        std::process::exit(2);
    };

    if items.is_empty() {
        eprintln!("No WAV items to benchmark.");
        std::process::exit(1);
    }

    let vad_path = models_dir.join("silero_vad.onnx");
    let model_names = ["en-es-it-pt", "en-ru-uk"];
    let thread_counts = [1_usize, 2, 4];
    let beam_widths = [1_usize, 4];

    let mut summaries = Vec::new();
    for model_name in model_names {
        let asr_path = models_dir.join(format!("{model_name}.tzf"));
        if !asr_path.exists() {
            eprintln!("Skipping missing model: {}", asr_path.display());
            continue;
        }
        for threads in thread_counts {
            for beam in beam_widths {
                let summary = run_config(model_name, &asr_path, &vad_path, threads, beam, &items);
                summaries.push(summary);
            }
        }
    }

    println!(
        "| Model | Threads | Beam | WER (%) | Glossary (%) | RTF | 1st Partial p50/p95 (ms) | Finish p50/p95 (ms) | Peak RSS (MB) |"
    );
    println!("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for s in summaries {
        let g = s
            .glossary_hit
            .map_or_else(|| "n/a".to_string(), |v| format!("{v:.1}"));
        let rss = s
            .peak_rss_mb
            .map_or_else(|| "n/a".to_string(), |v| format!("{v:.1}"));
        println!(
            "| {} | {} | {} | {:.2} | {} | {:.3} | {:.0} / {:.0} | {:.0} / {:.0} | {} |",
            s.model,
            s.threads,
            s.beam,
            s.wer * 100.0,
            g,
            s.rtf,
            s.first_partial_p50_ms,
            s.first_partial_p95_ms,
            s.finish_p50_ms,
            s.finish_p95_ms,
            rss
        );
    }
}

fn run_config(
    model_name: &str,
    asr_path: &Path,
    vad_path: &Path,
    threads: usize,
    beam: usize,
    items: &[SampleItem],
) -> RunSummary {
    let mut models = EngineModels::load_file(asr_path, vad_path)
        .unwrap_or_else(|e| panic!("failed to load {model_name}: {e}"));
    models.set_threads(threads);
    models
        .warmup("en", beam)
        .unwrap_or_else(|e| panic!("warmup failed for {model_name}: {e}"));

    let chunk_samples = (models.chunk_ms() as usize * SAMPLE_RATE as usize / 1000).max(1600);
    let mut total_errors = 0_usize;
    let mut total_ref_words = 0_usize;
    let mut total_glossary_hits = 0_usize;
    let mut total_glossary_terms = 0_usize;
    let mut total_audio_s = 0.0_f64;
    let mut total_decode_s = 0.0_f64;
    let mut first_partial_ms = Vec::new();
    let mut finish_ms = Vec::new();

    for item in items {
        let pcm = read_wav_16k_mono(&item.wav_path);
        let audio_s = pcm.len() as f64 / SAMPLE_RATE as f64;
        total_audio_s += audio_s;

        let mut session = models
            .start_session("en", beam, &item.glossary)
            .unwrap_or_else(|e| panic!("session start failed: {e}"));

        let t_start = Instant::now();
        let mut t_first_partial: Option<f64> = None;
        let mut committed = Vec::new();

        for chunk in pcm.chunks(chunk_samples) {
            for ev in session.push(chunk) {
                match ev {
                    EngineEvent::Partial { open, tail }
                        if t_first_partial.is_none() && (!open.is_empty() || !tail.is_empty()) =>
                    {
                        t_first_partial = Some(t_start.elapsed().as_secs_f64() * 1000.0);
                    }
                    EngineEvent::Commit(words) => committed.extend(words),
                    _ => {}
                }
            }
        }

        let t_finish = Instant::now();
        for ev in session.finish() {
            if let EngineEvent::Commit(words) = ev {
                committed.extend(words);
            }
        }
        let fin_ms = t_finish.elapsed().as_secs_f64() * 1000.0;
        let decode_s = t_start.elapsed().as_secs_f64();

        total_decode_s += decode_s;
        finish_ms.push(fin_ms);
        if let Some(fp) = t_first_partial {
            first_partial_ms.push(fp);
        }

        let hyp = join_words(&committed);
        let (errs, ref_len) = word_errors(&item.reference, &hyp);
        total_errors += errs;
        total_ref_words += ref_len;

        let (hits, total) = glossary_hits(&item.reference, &hyp, &item.glossary);
        total_glossary_hits += hits;
        total_glossary_terms += total;
    }

    let wer = if total_ref_words > 0 {
        total_errors as f64 / total_ref_words as f64
    } else {
        0.0
    };
    let glossary_hit = (total_glossary_terms > 0)
        .then_some((total_glossary_hits as f64 / total_glossary_terms as f64) * 100.0);
    let rtf = if total_audio_s > 0.0 {
        total_decode_s / total_audio_s
    } else {
        0.0
    };

    RunSummary {
        model: model_name.to_string(),
        threads,
        beam,
        wer,
        glossary_hit,
        rtf,
        first_partial_p50_ms: percentile(&mut first_partial_ms, 0.50),
        first_partial_p95_ms: percentile(&mut first_partial_ms, 0.95),
        finish_p50_ms: percentile(&mut finish_ms, 0.50),
        finish_p95_ms: percentile(&mut finish_ms, 0.95),
        peak_rss_mb: None,
    }
}

fn load_glossary(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read glossary {}: {e}", path.display()))
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn load_manifest(path: &Path, global_glossary: &[String]) -> Vec<SampleItem> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read manifest {}: {e}", path.display()))
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let mut parts = line.split('\t');
            let rel = parts.next().unwrap_or("").trim();
            let reference = parts.next().unwrap_or("").trim().to_string();
            let wav_path = if Path::new(rel).is_absolute() {
                PathBuf::from(rel)
            } else {
                base.join(rel)
            };
            SampleItem {
                wav_path,
                reference,
                glossary: global_glossary.to_vec(),
            }
        })
        .collect()
}

fn read_wav_16k_mono(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path)
        .unwrap_or_else(|e| panic!("cannot open wav {}: {e}", path.display()));
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => {
            let max = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.unwrap_or(0) as f32 / max)
                .collect()
        }
    };

    let mono: Vec<f32> = if channels > 1 {
        samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    } else {
        samples
    };

    if spec.sample_rate == SAMPLE_RATE {
        mono
    } else {
        linear_resample(&mono, spec.sample_rate, SAMPLE_RATE)
    }
}

fn linear_resample(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 {
        return Vec::new();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = (input.len() as f64 / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = input[idx];
        let s1 = input.get(idx + 1).copied().unwrap_or(s0);
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

fn normalize_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn word_errors(reference: &str, hypothesis: &str) -> (usize, usize) {
    let r = normalize_words(reference);
    let h = normalize_words(hypothesis);
    let m = r.len();
    let n = h.len();
    if m == 0 {
        return (n, 0);
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0_usize; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(r[i - 1] != h[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    (prev[n], m)
}

fn glossary_hits(reference: &str, hypothesis: &str, glossary: &[String]) -> (usize, usize) {
    let ref_norm = format!(" {} ", normalize_words(reference).join(" "));
    let hyp_norm = format!(" {} ", normalize_words(hypothesis).join(" "));
    let mut hits = 0_usize;
    let mut total = 0_usize;
    for phrase in glossary {
        let p = format!(" {} ", normalize_words(phrase).join(" "));
        if p.trim().is_empty() {
            continue;
        }
        if ref_norm.contains(&p) {
            total += 1;
            if hyp_norm.contains(&p) {
                hits += 1;
            }
        }
    }
    (hits, total)
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let idx = ((values.len() - 1) as f64 * p).round() as usize;
    values[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_exact_and_single_substitution() {
        assert_eq!(word_errors("Hello, world!", "hello world"), (0, 2));
        assert_eq!(word_errors("one two three", "one four three"), (1, 3));
    }

    #[test]
    fn glossary_hit_counts_matching_phrases() {
        let glossary = vec!["TinyASR".to_string(), "Silero VAD".to_string()];
        let (hits, total) = glossary_hits(
            "Testing TinyASR with Silero VAD today.",
            "testing tinyasr with silero bad today",
            &glossary,
        );
        assert_eq!((hits, total), (1, 2));
    }
}
