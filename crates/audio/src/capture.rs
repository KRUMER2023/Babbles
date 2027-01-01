//! Microphone capture via `cpal`.
//!
//! Real-time callback rule: NO locks, NO allocations, NO logging, NO I/O.
//! The callback only converts samples to mono `f32` and pushes into `rtrb`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Error, ErrorKind, Sample, SampleFormat, Stream, StreamConfig};

use crate::ring::{AudioConsumer, AudioProducer, create_ring};

/// Fatal error codes stored atomically by the `cpal` error callback.
/// Avoids locking, allocating, or logging inside the audio callback.
const ERR_NONE: u8 = 0;
const ERR_DEVICE_NOT_AVAILABLE: u8 = 1;
const ERR_STREAM_INVALIDATED: u8 = 2;
const ERR_DEVICE_BUSY: u8 = 3;
const ERR_PERMISSION_DENIED: u8 = 4;
const ERR_HOST_UNAVAILABLE: u8 = 5;
const ERR_BACKEND: u8 = 6;

/// Non-fatal warning codes (stream stays alive, no rebuild).
const WARN_NONE: u8 = 0;
const WARN_REALTIME_DENIED: u8 = 1;
const WARN_XRUN: u8 = 2;
const WARN_DEVICE_CHANGED: u8 = 3;

/// Active microphone capture stream.
pub struct CaptureStream {
    _stream: Stream,
    device_name: String,
    sample_rate: u32,
    channels: u16,
    error_code: Arc<AtomicU8>,
    warn_code: Arc<AtomicU8>,
}

impl CaptureStream {
    /// Open the default (or named) input device in its native format.
    pub fn open(device_name: Option<&str>) -> Result<(Self, AudioConsumer), String> {
        let host = cpal::default_host();
        let device = select_input_device(&host, device_name)?;
        let resolved_name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "unknown device".to_string());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("no default input config for '{resolved_name}': {e}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let sample_rate = config.sample_rate;
        let channels = config.channels;

        let (producer, consumer) = create_ring(sample_rate);
        let error_code = Arc::new(AtomicU8::new(ERR_NONE));
        let warn_code = Arc::new(AtomicU8::new(WARN_NONE));
        let err_flag = Arc::clone(&error_code);
        let warn_flag = Arc::clone(&warn_code);

        let err_fn = move |err: Error| {
            // No logging or allocation in audio callback context.
            match err.kind() {
                // Non-fatal: stream remains active, do not rebuild.
                ErrorKind::DeviceChanged => {
                    warn_flag.store(WARN_DEVICE_CHANGED, Ordering::Relaxed);
                }
                ErrorKind::RealtimeDenied => {
                    warn_flag.store(WARN_REALTIME_DENIED, Ordering::Relaxed);
                }
                ErrorKind::Xrun => {
                    warn_flag.store(WARN_XRUN, Ordering::Relaxed);
                }
                ErrorKind::DeviceNotAvailable => {
                    err_flag.store(ERR_DEVICE_NOT_AVAILABLE, Ordering::Relaxed);
                }
                ErrorKind::StreamInvalidated => {
                    err_flag.store(ERR_STREAM_INVALIDATED, Ordering::Relaxed);
                }
                ErrorKind::DeviceBusy => {
                    err_flag.store(ERR_DEVICE_BUSY, Ordering::Relaxed);
                }
                ErrorKind::PermissionDenied => {
                    err_flag.store(ERR_PERMISSION_DENIED, Ordering::Relaxed);
                }
                ErrorKind::HostUnavailable => {
                    err_flag.store(ERR_HOST_UNAVAILABLE, Ordering::Relaxed);
                }
                _ => {
                    err_flag.store(ERR_BACKEND, Ordering::Relaxed);
                }
            }
        };

        let stream = match sample_format {
            SampleFormat::F32 => build_input_stream::<f32>(&device, &config, producer, err_fn)?,
            SampleFormat::I16 => build_input_stream::<i16>(&device, &config, producer, err_fn)?,
            SampleFormat::U16 => build_input_stream::<u16>(&device, &config, producer, err_fn)?,
            SampleFormat::I32 => build_input_stream::<i32>(&device, &config, producer, err_fn)?,
            other => return Err(format!("unsupported sample format: {other:?}")),
        };

        stream
            .play()
            .map_err(|e| format!("failed to start audio stream: {e}"))?;

        Ok((
            Self {
                _stream: stream,
                device_name: resolved_name,
                sample_rate,
                channels,
                error_code,
                warn_code,
            },
            consumer,
        ))
    }

    /// Name of the opened microphone device.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Native sample rate of the opened microphone.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Native channel count of the opened microphone.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Returns `true` if `cpal` reported a fatal stream/device error.
    pub fn is_device_lost(&self) -> bool {
        self.error_code.load(Ordering::Relaxed) != ERR_NONE
    }

    /// Returns a human-readable description of the recorded fatal stream error, if any.
    pub fn take_error(&self) -> Option<&'static str> {
        match self.error_code.swap(ERR_NONE, Ordering::Relaxed) {
            ERR_NONE => None,
            ERR_DEVICE_NOT_AVAILABLE => Some("device not available"),
            ERR_STREAM_INVALIDATED => Some("stream invalidated"),
            ERR_DEVICE_BUSY => Some("device busy"),
            ERR_PERMISSION_DENIED => Some("microphone permission denied"),
            ERR_HOST_UNAVAILABLE => Some("audio host unavailable"),
            _ => Some("audio backend stream error"),
        }
    }

    /// Returns a non-fatal stream warning (stream stays active), if any.
    pub fn take_warning(&self) -> Option<&'static str> {
        match self.warn_code.swap(WARN_NONE, Ordering::Relaxed) {
            WARN_NONE => None,
            WARN_REALTIME_DENIED => Some("realtime audio priority denied (non-fatal)"),
            WARN_XRUN => Some("audio buffer xrun (non-fatal)"),
            WARN_DEVICE_CHANGED => Some("audio route changed (non-fatal)"),
            _ => None,
        }
    }
}

/// List available input device names.
pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|devs| {
            devs.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn select_input_device(host: &cpal::Host, requested: Option<&str>) -> Result<Device, String> {
    match requested {
        None | Some("") | Some("default") => host
            .default_input_device()
            .ok_or_else(|| "no default input device found".to_string()),
        Some(name) => {
            let devices = host
                .input_devices()
                .map_err(|e| format!("cannot enumerate input devices: {e}"))?;
            for dev in devices {
                if let Ok(desc) = dev.description()
                    && desc.name() == name
                {
                    return Ok(dev);
                }
            }
            Err(format!("input device not found: {name}"))
        }
    }
}

fn build_input_stream<T>(
    device: &Device,
    config: &StreamConfig,
    mut producer: AudioProducer,
    err_fn: impl FnMut(Error) + Send + 'static,
) -> Result<Stream, String>
where
    T: Sample + cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = config.channels as usize;
    let inv_channels = if channels > 0 {
        1.0 / channels as f32
    } else {
        1.0
    };

    device
        .build_input_stream(
            *config,
            move |data: &[T], _info| {
                // Strictly real-time safe: no locks, allocations, logging, or I/O.
                if channels <= 1 {
                    for &s in data {
                        producer.push_sample(f32::from_sample(s));
                    }
                } else {
                    for frame in data.chunks_exact(channels) {
                        let mut sum = 0.0_f32;
                        for &s in frame {
                            sum += f32::from_sample(s);
                        }
                        producer.push_sample(sum * inv_channels);
                    }
                }
            },
            err_fn,
            None,
        )
        .map_err(|e| format!("failed to build input stream: {e}"))
}
