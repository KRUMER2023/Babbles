//! Platform-independent audio capture, lock-free ring buffer, resampling,
//! pre-roll buffer, and RMS level meter.
//!
//! No Windows or Tauri dependencies are allowed in this crate.

pub mod capture;
pub mod meter;
pub mod preroll;
pub mod resample;
pub mod ring;

pub use capture::{CaptureStream, list_input_devices};
pub use meter::LevelMeter;
pub use preroll::PreRollBuffer;
pub use resample::{MonoResampler, TARGET_SAMPLE_RATE};
pub use ring::{AudioConsumer, AudioProducer, MIN_RING_SECONDS, create_ring};
