//! cpal output: open a device (by name or the default), feed it from the shared `Renderer`, report
//! stream errors (device unplugged) through a flag the control thread polls.

use crate::render::Renderer;
use anyhow::{Context, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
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
    let config: StreamConfig = supported.into();
    let rate = config.sample_rate.0;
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
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&dev, &config, renderer, failed),
        SampleFormat::F64 => build::<f64>(&dev, &config, renderer, failed),
        SampleFormat::I16 => build::<i16>(&dev, &config, renderer, failed),
        SampleFormat::U16 => build::<u16>(&dev, &config, renderer, failed),
        SampleFormat::I32 => build::<i32>(&dev, &config, renderer, failed),
        SampleFormat::U32 => build::<u32>(&dev, &config, renderer, failed),
        SampleFormat::I8 => build::<i8>(&dev, &config, renderer, failed),
        SampleFormat::U8 => build::<u8>(&dev, &config, renderer, failed),
        other => Err(anyhow!("unsupported sample format {other:?}")),
    }?;
    stream.play().context("starting the output stream")?;
    log::info!("audio output: {dev_name} ({rate} Hz, {} ch, {format:?})", config.channels);
    Ok(Output { _stream: stream, rate, name: dev_name })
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
    let mut l = vec![0.0f32; 8192];
    let mut r = vec![0.0f32; 8192];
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
