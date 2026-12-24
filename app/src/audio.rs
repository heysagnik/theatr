//! Microphone capture and WAV handling, all as 16 kHz mono.
use std::path::Path;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::models::Result;

pub const RATE: u32 = 16000;

/// Turns audio at any rate into 16 kHz, averaging when it has to drop samples.
pub struct Resampler {
    step: f64,
    position: f64,
    held: Vec<f32>,
}

impl Resampler {
    pub fn new(from: u32) -> Self {
        Resampler { step: from as f64 / RATE as f64, position: 0.0, held: Vec::new() }
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.held.extend_from_slice(input);
        let width = self.step.max(1.0);
        while self.position + width <= self.held.len() as f64 {
            let start = self.position as usize;
            if self.step >= 1.0 {
                let end = ((self.position + self.step) as usize).max(start + 1).min(self.held.len());
                out.push(self.held[start..end].iter().sum::<f32>() / (end - start) as f32);
            } else {
                let next = self.held[(start + 1).min(self.held.len() - 1)];
                let t = (self.position - start as f64) as f32;
                out.push(self.held[start] * (1.0 - t) + next * t);
            }
            self.position += self.step;
        }
        let used = (self.position as usize).min(self.held.len());
        self.held.drain(..used);
        self.position -= used as f64;
    }
}

pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]); // PCM, mono
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// A 16-bit mono WAV file, resampled to 16 kHz.
pub fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path)?;
    let (mut rate, mut at) = (RATE, 12);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " => rate = u32::from_le_bytes(body[4..8].try_into()?),
            b"data" => {
                let samples: Vec<f32> = body
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                    .collect();
                let mut out = Vec::new();
                Resampler::new(rate).push(&samples, &mut out);
                return Ok(out);
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    Err(format!("{} holds no audio", path.display()).into())
}

/// Calls `deliver` with 16 kHz audio until the returned stream is dropped.
pub fn microphone(mut deliver: impl FnMut(&[f32]) + Send + 'static) -> Result<cpal::Stream> {
    let device = cpal::default_host().default_input_device().ok_or("no microphone found")?;
    let supported = device.default_input_config()?;
    let channels = supported.channels() as usize;
    let mut resampler = Resampler::new(supported.sample_rate().0);
    let config: cpal::StreamConfig = supported.clone().into();
    let mut handle = move |input: &mut dyn Iterator<Item = f32>| {
        let all: Vec<f32> = input.collect();
        let mono: Vec<f32> = all.chunks(channels).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
        let mut out = Vec::new();
        resampler.push(&mono, &mut out);
        deliver(&out);
    };
    let failed = |e| eprintln!("microphone: {e}");
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |d: &[f32], _: &_| handle(&mut d.iter().copied()),
            failed,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |d: &[i16], _: &_| handle(&mut d.iter().map(|&s| s as f32 / 32768.0)),
            failed,
            None,
        )?,
        other => return Err(format!("unsupported microphone format {other}").into()),
    };
    stream.play()?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_to_the_right_length_in_any_chunking() {
        for rate in [8000, 16000, 22050, 44100, 48000] {
            let input = vec![0.5; rate as usize];
            let (mut r, mut out) = (Resampler::new(rate), Vec::new());
            input.chunks(441).for_each(|c| r.push(c, &mut out));
            assert!((out.len() as i64 - RATE as i64).abs() <= 2, "{rate}: {}", out.len());
            assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-4));
        }
    }
}

#[cfg(test)]
mod device {
    use cpal::traits::{DeviceTrait, HostTrait};

    /// What the default microphone delivers. Asks only; opens no stream.
    #[test]
    #[ignore]
    fn describe() {
        let device = cpal::default_host().default_input_device().expect("microphone");
        println!("{:?}: {:?}", device.name(), device.default_input_config());
    }
}
