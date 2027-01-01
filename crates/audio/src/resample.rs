//! Synchronous FFT resampler converting mono `f32` audio to 16 kHz.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// Target sample rate required by TinyASR.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Streaming mono resampler wrapping `rubato::Fft`.
///
/// When `src_rate == TARGET_SAMPLE_RATE`, samples pass through unchanged.
pub struct MonoResampler {
    inner: Option<Fft<f32>>,
    pending: Vec<f32>,
    chunk_in: usize,
    out_buf: Vec<f32>,
}

impl MonoResampler {
    /// Create a resampler from `src_rate` to `TARGET_SAMPLE_RATE`.
    pub fn new(src_rate: u32) -> Result<Self, String> {
        if src_rate == 0 {
            return Err("source sample rate must be > 0".to_string());
        }
        if src_rate == TARGET_SAMPLE_RATE {
            return Ok(Self {
                inner: None,
                pending: Vec::new(),
                chunk_in: 0,
                out_buf: Vec::new(),
            });
        }

        // Target ~20 ms input chunk rounded to a reasonable FFT size.
        let chunk_in = ((src_rate as usize) / 50).max(256);
        let fft = Fft::<f32>::new(
            src_rate as usize,
            TARGET_SAMPLE_RATE as usize,
            chunk_in,
            1,
            FixedSync::Input,
        )
        .map_err(|e| format!("failed to construct resampler: {e}"))?;
        let chunk_in = fft.input_frames_max();
        let max_out = fft.output_frames_max();

        Ok(Self {
            inner: Some(fft),
            pending: Vec::with_capacity(chunk_in * 2),
            chunk_in,
            out_buf: vec![0.0_f32; max_out],
        })
    }

    /// Push mono input samples and return resampled 16 kHz samples.
    pub fn push(&mut self, input: &[f32]) -> Result<Vec<f32>, String> {
        let Some(ref mut fft) = self.inner else {
            return Ok(input.to_vec());
        };

        self.pending.extend_from_slice(input);
        let mut produced = Vec::new();
        while self.pending.len() >= fft.input_frames_next() {
            let need = fft.input_frames_next();
            let in_adapter = InterleavedSlice::new(&self.pending[..need], 1, need)
                .map_err(|e| format!("resampler input adapter error: {e}"))?;
            let out_need = fft.output_frames_next();
            if self.out_buf.len() < out_need {
                self.out_buf.resize(out_need, 0.0);
            }
            let mut out_adapter =
                InterleavedSlice::new_mut(&mut self.out_buf[..out_need], 1, out_need)
                    .map_err(|e| format!("resampler output adapter error: {e}"))?;
            let (_used, written) = fft
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| format!("resampler process error: {e}"))?;
            produced.extend_from_slice(&self.out_buf[..written]);
            self.pending.drain(..need);
        }
        Ok(produced)
    }

    /// Flush remaining buffered samples by zero-padding the final chunk.
    pub fn flush(&mut self) -> Result<Vec<f32>, String> {
        let Some(ref mut fft) = self.inner else {
            return Ok(Vec::new());
        };
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        let valid = self.pending.len();
        let need = fft.input_frames_next();
        if self.pending.len() < need {
            self.pending.resize(need, 0.0);
        }
        let indexing = rubato::Indexing::new().partial_len(valid);
        let in_adapter = InterleavedSlice::new(&self.pending[..need], 1, need)
            .map_err(|e| format!("resampler flush input error: {e}"))?;
        let out_need = fft.output_frames_next();
        if self.out_buf.len() < out_need {
            self.out_buf.resize(out_need, 0.0);
        }
        let mut out_adapter = InterleavedSlice::new_mut(&mut self.out_buf[..out_need], 1, out_need)
            .map_err(|e| format!("resampler flush output error: {e}"))?;
        let (_used, written) = fft
            .process_into_buffer(&in_adapter, &mut out_adapter, Some(&indexing))
            .map_err(|e| format!("resampler flush error: {e}"))?;
        self.pending.clear();
        Ok(self.out_buf[..written].to_vec())
    }

    /// Input chunk size in frames (0 for passthrough).
    pub fn input_chunk_size(&self) -> usize {
        self.chunk_in
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_at_16khz() {
        let mut r = MonoResampler::new(16_000).expect("should succeed");
        let input = vec![0.1_f32, -0.2, 0.3];
        assert_eq!(r.push(&input).expect("push ok"), input);
    }

    #[test]
    fn downsamples_48khz_to_16khz_ratio() {
        let mut r = MonoResampler::new(48_000).expect("should succeed");
        let input = vec![0.0_f32; 48_000]; // 1 second at 48 kHz
        let mut out = r.push(&input).expect("push ok");
        out.extend(r.flush().expect("flush ok"));
        // Allow small FFT overlap rounding tolerance around 16,000 samples.
        assert!(
            (15_000..=17_000).contains(&out.len()),
            "expected ~16000 samples, got {}",
            out.len()
        );
    }
}
