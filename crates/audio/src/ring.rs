//! Lock-free single-producer single-consumer ring buffer for audio capture.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rtrb::{Consumer, Producer, RingBuffer};

/// Minimum ring capacity in seconds per TRD.
pub const MIN_RING_SECONDS: usize = 10;

/// Producer handle owned by the real-time audio callback.
///
/// Operations on this type never lock, allocate, log, or perform I/O.
pub struct AudioProducer {
    producer: Producer<f32>,
    dropped: Arc<AtomicU64>,
}

impl AudioProducer {
    /// Push one mono sample. Increments the dropped counter if full.
    #[inline]
    pub fn push_sample(&mut self, sample: f32) {
        if self.producer.push(sample).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Total number of dropped samples observed so far.
    #[inline]
    pub fn dropped_samples(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Consumer handle owned by the engine thread.
pub struct AudioConsumer {
    consumer: Consumer<f32>,
    dropped: Arc<AtomicU64>,
}

impl AudioConsumer {
    /// Drain up to `out.len()` available samples into `out` and return how many were read.
    pub fn pop_into(&mut self, out: &mut [f32]) -> usize {
        let mut read = 0;
        for slot in out.iter_mut() {
            match self.consumer.pop() {
                Ok(sample) => {
                    *slot = sample;
                    read += 1;
                }
                Err(_) => break,
            }
        }
        read
    }

    /// Total number of dropped samples reported by the producer.
    pub fn dropped_samples(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Discard all currently buffered samples.
    pub fn clear(&mut self) {
        while self.consumer.pop().is_ok() {}
    }
}

/// Create a lock-free ring buffer holding at least `MIN_RING_SECONDS` at `sample_rate`.
pub fn create_ring(sample_rate: u32) -> (AudioProducer, AudioConsumer) {
    let capacity = (sample_rate as usize * MIN_RING_SECONDS).max(16_000);
    create_ring_with_capacity(capacity)
}

/// Create a lock-free ring buffer with an explicit capacity (useful for tests).
pub fn create_ring_with_capacity(capacity: usize) -> (AudioProducer, AudioConsumer) {
    let (producer, consumer) = RingBuffer::new(capacity);
    let dropped = Arc::new(AtomicU64::new(0));
    (
        AudioProducer {
            producer,
            dropped: Arc::clone(&dropped),
        },
        AudioConsumer { consumer, dropped },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_increments_dropped_counter() {
        let (mut prod, mut cons) = create_ring_with_capacity(4);
        for i in 0..6 {
            prod.push_sample(i as f32);
        }
        assert_eq!(prod.dropped_samples(), 2);
        assert_eq!(cons.dropped_samples(), 2);

        let mut out = [0.0_f32; 4];
        let n = cons.pop_into(&mut out);
        assert_eq!(n, 4);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
    }
}
