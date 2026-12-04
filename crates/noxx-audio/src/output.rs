//! cpal output: open a device (by name or the default), feed it from the shared `Renderer`, report
//! stream errors (device unplugged) through a flag the control thread polls.

use crate::render::Renderer;
use anyhow::{Context, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Output {
    _stream: cpal::Stream,
    #[allow(dead_code)]
    pub rate: u32,
    pub name: String,
}

pub fn device_names() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devs) => devs.filter_map(|d| d.name().ok()).collect(),
        Err(e) => {
            log::warn!("listing output devices failed: {e}");
            vec![]
        }
    }
}

pub fn default_device_name() -> Option<String> {
    cpal::default_host().default_output_device().and_then(|d| d.name().ok())
}

fn find_device(name: Option<&str>) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(mut devs) = host.output_devices() {
            if let Some(d) = devs.find(|d| d.name().ok().as_deref() == Some(name)) {
                return Ok(d);
            }
        }
        log::warn!("output device {name:?} not found, using the default");
    }
    host.default_output_device().context("no audio output device")
}

pub fn open(name: Option<&str>, renderer: Arc<Mutex<Renderer>>, failed: Arc<AtomicBool>) -> anyhow::Result<Output> {
    let dev = find_device(name)?;
    let dev_name = dev.name().unwrap_or_else(|_| "unknown".into());
    let supported = dev.default_output_config().context("no default output config")?;
    let format = supported.sample_format();
    let range = supported.buffer_size().clone();
    let mut config: StreamConfig = supported.into();
    let rate = config.sample_rate.0;
    let fixed = buffer_frames(rate, &range);
    if renderer.lock().dev_rate != rate {
        // build the rate-dependent parts off the lock, then swap them in
        let settings = renderer.lock().chain.settings().clone();
        let mut chain = crate::dsp::Chain::new(rate, crate::dsp::convolver::Kernel::reverb(rate as f32));
        chain.set(&settings);
        let mut r = renderer.lock();
        r.chain = chain;
        r.dev_rate = rate;
        let r = &mut *r;
        for v in r.current.iter_mut().chain(r.next.iter_mut()).chain(r.fading.iter_mut()) {
            v.set_dev_rate(rate);
        }
    }
    // Ask for a roomy buffer first; a device that refuses it gets its own default.
    let stream = match fixed {
        Some(n) => {
            config.buffer_size = BufferSize::Fixed(n);
            build_any(&dev, &config, format, renderer.clone(), failed.clone()).or_else(|e| {
                log::warn!("audio output: a {n}-frame buffer was refused ({e:#}), using the device default");
                config.buffer_size = BufferSize::Default;
                build_any(&dev, &config, format, renderer, failed)
            })
        }
        None => build_any(&dev, &config, format, renderer, failed),
    }?;
    stream.play().context("starting the output stream")?;
    let buf = match config.buffer_size {
        BufferSize::Fixed(n) => format!("{n}-frame buffer"),
        BufferSize::Default => "default buffer".into(),
    };
    log::info!("audio output: {dev_name} ({rate} Hz, {} ch, {format:?}, {buf})", config.channels);
    Ok(Output { _stream: stream, rate, name: dev_name })
}

/// How much audio the device holds, in seconds. Windows' shared-mode default is its minimum
/// (~10 ms): any hiccup longer than that (a busy PC, driver latency, a slow effects block) is
/// an audible click. 40 ms leaves room for those and is still unnoticeable on pause or seek.
const BUFFER_SECS: f64 = 0.04;

/// [`BUFFER_SECS`] in frames at `rate`, inside what the device supports. None when it says
/// nothing about its range (then its default is used).
fn buffer_frames(rate: u32, range: &SupportedBufferSize) -> Option<u32> {
    let want = (rate as f64 * BUFFER_SECS).round() as u32;
    match range {
        SupportedBufferSize::Range { min, max } if min <= max && *max > 0 => Some(want.clamp(*min, *max)),
        _ => None,
    }
}

fn build_any(
    dev: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    renderer: Arc<Mutex<Renderer>>,
    failed: Arc<AtomicBool>,
) -> anyhow::Result<cpal::Stream> {
    match format {
        SampleFormat::F32 => build::<f32>(dev, config, renderer, failed),
        SampleFormat::F64 => build::<f64>(dev, config, renderer, failed),
        SampleFormat::I16 => build::<i16>(dev, config, renderer, failed),
        SampleFormat::U16 => build::<u16>(dev, config, renderer, failed),
        SampleFormat::I32 => build::<i32>(dev, config, renderer, failed),
        SampleFormat::U32 => build::<u32>(dev, config, renderer, failed),
        SampleFormat::I8 => build::<i8>(dev, config, renderer, failed),
        SampleFormat::U8 => build::<u8>(dev, config, renderer, failed),
        other => Err(anyhow!("unsupported sample format {other:?}")),
    }
}

fn build<T>(
    dev: &cpal::Device,
    config: &StreamConfig,
    renderer: Arc<Mutex<Renderer>>,
    failed: Arc<AtomicBool>,
) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = (config.channels as usize).max(1);
    // Room for a whole device buffer, so the callback never allocates.
    let cap = match config.buffer_size {
        BufferSize::Fixed(n) => (n as usize * 2).max(8192),
        BufferSize::Default => 8192,
    };
    let mut l = vec![0.0f32; cap];
    let mut r = vec![0.0f32; cap];
    let stream = dev.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let frames = data.len() / channels;
            if l.len() < frames {
                l.resize(frames, 0.0);
                r.resize(frames, 0.0);
            }
            renderer.lock().render(&mut l[..frames], &mut r[..frames]);
            for (i, frame) in data.chunks_exact_mut(channels).enumerate() {
                if channels == 1 {
                    frame[0] = T::from_sample(0.5 * (l[i] + r[i]));
                } else {
                    frame[0] = T::from_sample(l[i]);
                    frame[1] = T::from_sample(r[i]);
                    for s in &mut frame[2..] {
                        *s = T::from_sample(0.0f32);
                    }
                }
            }
        },
        move |err| {
            log::warn!("audio stream error: {err}");
            failed.store(true, Ordering::Relaxed);
        },
        None,
    )?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_about_40ms_inside_the_device_range() {
        assert_eq!(buffer_frames(48_000, &SupportedBufferSize::Range { min: 0, max: u32::MAX }), Some(1920));
        assert_eq!(buffer_frames(44_100, &SupportedBufferSize::Range { min: 0, max: u32::MAX }), Some(1764));
        assert_eq!(buffer_frames(48_000, &SupportedBufferSize::Range { min: 4096, max: 8192 }), Some(4096));
        assert_eq!(buffer_frames(48_000, &SupportedBufferSize::Range { min: 64, max: 512 }), Some(512));
        assert_eq!(buffer_frames(48_000, &SupportedBufferSize::Unknown), None);
        assert_eq!(buffer_frames(48_000, &SupportedBufferSize::Range { min: 0, max: 0 }), None);
    }
}
