//! Fixed-capacity pre-roll buffer keeping the last N milliseconds of audio.

use std::collections::VecDeque;

/// Retains the most recent `capacity` mono samples in memory.
pub struct PreRollBuffer {
    buf: VecDeque<f32>,
    capacity: usize,
}

impl PreRollBuffer {
    /// Create a pre-roll buffer holding `duration_ms` at `sample_rate`.
    pub fn new(sample_rate: u32, duration_ms: u32) -> Self {
        let capacity = (sample_rate as usize) * (duration_ms as usize) / 1000;
        Self {
            buf: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Push samples, discarding oldest ones if capacity is exceeded.
    pub fn push(&mut self, samples: &[f32]) {
        if self.capacity == 0 {
            return;
        }
        if samples.len() >= self.capacity {
            self.buf.clear();
            let start = samples.len() - self.capacity;
            self.buf.extend(&samples[start..]);
            return;
        }
        let overflow = (self.buf.len() + samples.len()).saturating_sub(self.capacity);
        for _ in 0..overflow {
            self.buf.pop_front();
        }
        self.buf.extend(samples);
    }

    /// Drain all retained samples in chronological order.
    pub fn drain(&mut self) -> Vec<f32> {
        self.buf.drain(..).collect()
    }

    /// Clear retained samples without allocating.
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Number of samples currently stored.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Returns `true` if empty.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_most_recent_samples() {
        let mut pre = PreRollBuffer::new(1000, 5); // 5 samples
        pre.push(&[1.0, 2.0, 3.0]);
        pre.push(&[4.0, 5.0, 6.0, 7.0]);
        assert_eq!(pre.len(), 5);
        assert_eq!(pre.drain(), vec![3.0, 4.0, 5.0, 6.0, 7.0]);
        assert!(pre.is_empty());
    }

    #[test]
    fn handles_push_larger_than_capacity() {
        let mut pre = PreRollBuffer::new(1000, 3);
        pre.push(&[1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(pre.drain(), vec![3.0, 4.0, 5.0]);
    }
}
