//! Platform-independent TinyASR wrapper.
//!
//! No Windows or Tauri dependencies are allowed in this crate.
//! `tinypar` is intentionally never loaded in v1.

use std::path::Path;
use std::time::Instant;

pub use tinyasr::{DEFAULT_BEAM, SAMPLE_RATE, Word};

/// Recognition events emitted by a live session.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    /// Final words; safe to buffer or insert.
    Commit(Vec<Word>),
    /// Live preview only; never insert.
    Partial { open: Vec<Word>, tail: Vec<Word> },
    /// End-of-turn probability diagnostics.
    Eou { at: f32, p: f32 },
}

/// Loaded TinyASR models (read-only across sessions).
pub struct EngineModels {
    inner: tinyasr::Models,
}

impl EngineModels {
    /// Load `.tzf` recognizer and `silero_vad.onnx` from disk.
    /// Does not load `tinypar`.
    pub fn load_file(
        asr_path: impl AsRef<Path>,
        vad_path: impl AsRef<Path>,
    ) -> Result<Self, String> {
        let inner = tinyasr::Models::load_file(asr_path, vad_path).map_err(|e| e.to_string())?;
        Ok(Self { inner })
    }

    /// Configure worker threads before creating any session.
    pub fn set_threads(&mut self, threads: usize) {
        self.inner.set_threads(threads);
    }

    /// Model streaming chunk size in milliseconds.
    pub fn chunk_ms(&self) -> u32 {
        self.inner.chunk_ms()
    }

    /// Supported language codes in this recognizer pack.
    pub fn langs(&self) -> Vec<&str> {
        self.inner.langs()
    }

    /// Warm up the model with 1 second of silence through a throwaway session.
    pub fn warmup(&self, lang: &str, beam: usize) -> Result<(), String> {
        let mut session = self.start_session(lang, beam, &[])?;
        let silence = vec![0.0_f32; SAMPLE_RATE as usize];
        let _ = session.push(&silence);
        let _ = session.finish();
        Ok(())
    }

    /// Start a single-use recognition session for one language.
    pub fn start_session(
        &self,
        lang: &str,
        beam: usize,
        glossary: &[String],
    ) -> Result<EngineSession<'_>, String> {
        let t0 = Instant::now();
        let opt = tinyasr::Options {
            clock: Some(Box::new(move || t0.elapsed().as_secs_f64())),
            beam,
            ..tinyasr::Options::default()
        };
        let mut inner = tinyasr::Session::new(&self.inner, lang, opt)?;
        if !glossary.is_empty() {
            let refs: Vec<&str> = glossary.iter().map(String::as_str).collect();
            inner.set_context_phrases(&refs, 0.0);
        }
        Ok(EngineSession { inner })
    }
}

/// Single-use streaming recognition session.
pub struct EngineSession<'a> {
    inner: tinyasr::Session<'a>,
}

impl EngineSession<'_> {
    /// Feed 16 kHz mono `f32` PCM samples and return resulting events.
    /// Decoding runs on the calling thread; never call from the UI or audio thread.
    pub fn push(&mut self, pcm16k: &[f32]) -> Vec<EngineEvent> {
        self.inner
            .push(pcm16k)
            .into_iter()
            .filter_map(map_event)
            .collect()
    }

    /// End the session and flush remaining words.
    pub fn finish(mut self) -> Vec<EngineEvent> {
        self.inner
            .finish()
            .into_iter()
            .filter_map(map_event)
            .collect()
    }
}

fn map_event(ev: tinyasr::Event) -> Option<EngineEvent> {
    match ev {
        tinyasr::Event::Commit(words) => Some(EngineEvent::Commit(words)),
        tinyasr::Event::Partial { open, tail } => Some(EngineEvent::Partial { open, tail }),
        tinyasr::Event::Eou { at, p } => Some(EngineEvent::Eou { at, p }),
        // `tinypar` is never loaded, so Replace must not occur.
        tinyasr::Event::Replace(_) => None,
    }
}

/// Join recognized words with spaces unless `join` is set.
/// Strips any CR/LF characters so output never contains newlines, and
/// collapses runaway repeated punctuation (e.g. `.....` or `?????`).
pub fn join_words(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        let cleaned = w.text.replace(['\r', '\n'], " ");
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    collapse_runaway_punctuation(&out)
}

fn collapse_runaway_punctuation(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev: Option<char> = None;
    let mut run = 0_usize;
    for ch in s.chars() {
        let is_repeat_punct = matches!(ch, '.' | '?' | '!' | ',');
        if is_repeat_punct && prev == Some(ch) {
            run += 1;
            let limit = if ch == '.' { 3 } else { 1 };
            if run >= limit {
                continue;
            }
        } else {
            prev = Some(ch);
            run = 0;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> Word {
        Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.1,
            join,
        }
    }

    #[test]
    fn joins_words_respecting_join_flag_and_stripping_newlines() {
        let words = vec![
            word("Hello", false),
            word("world", false),
            word("!\n", true),
            word("Test\r\nok", false),
        ];
        assert_eq!(join_words(&words), "Hello world! Test  ok");
    }

    #[test]
    fn skips_empty_words() {
        let words = vec![word("   ", false), word("Rust", false), word("", true)];
        assert_eq!(join_words(&words), "Rust");
    }

    #[test]
    fn collapses_runaway_punctuation() {
        let words = vec![
            word("Hello,?????????????", false),
            word("We", false),
            word("....................", false),
        ];
        assert_eq!(join_words(&words), "Hello,? We ...");
    }
}
