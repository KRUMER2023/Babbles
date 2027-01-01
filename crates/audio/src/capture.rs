//! Microphone capture via `cpal`.
//!
//! Real-time callback rule: NO locks, NO allocations, NO logging, NO I/O.
//! The callback only converts samples to mono `f32` and pushes into `rtrb`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Error, Sample, SampleFormat, Stream, StreamConfig};

use crate::ring::{AudioConsumer, AudioProducer, create_ring};

/// Active microphone capture stream.
pub struct CaptureStream {
    _stream: Stream,
    sample_rate: u32,
    channels: u16,
    device_lost: Arc<AtomicBool>,
}

impl CaptureStream {
    /// Open the default (or named) input device in its native format.
    pub fn open(device_name: Option<&str>) -> Result<(Self, AudioConsumer), String> {
        let host = cpal::default_host();
        let device = select_input_device(&host, device_name)?;
        let supported = device
            .default_input_config()
            .map_err(|e| format!("no default input config: {e}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let sample_rate = config.sample_rate;
        let channels = config.channels;

        let (producer, consumer) = create_ring(sample_rate);
        let device_lost = Arc::new(AtomicBool::new(false));
        let lost_flag = Arc::clone(&device_lost);

        let err_fn = move |_err| {
            // No logging or allocation in audio callback context.
            lost_flag.store(true, Ordering::Relaxed);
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
                sample_rate,
                channels,
                device_lost,
            },
            consumer,
        ))
    }

    /// Native sample rate of the opened microphone.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Native channel count of the opened microphone.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Returns `true` if `cpal` reported a stream/device error.
    pub fn is_device_lost(&self) -> bool {
        self.device_lost.load(Ordering::Relaxed)
    }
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
