use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use parking_lot::Mutex;
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::collections::VecDeque;
use std::sync::Arc;

pub const BANDS: usize = 32;
pub const FFT_SIZE: usize = 8192;
pub const HOP_SIZE: usize = 256;

pub struct VisualizationSink {
    inner: Box<dyn Sink>,
    shared_bands: Arc<Mutex<[f32; BANDS]>>,
    enable_flag: Arc<std::sync::atomic::AtomicBool>,

    sample_buffer: VecDeque<f32>,
    hann_window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Each band's first and last FFT bin, inclusive.
    band_bins: [(usize, usize); BANDS],
}

impl VisualizationSink {
    pub fn new(
        inner: Box<dyn Sink>,
        shared_bands: Arc<Mutex<[f32; BANDS]>>,
        enable_flag: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        let hann_window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / (FFT_SIZE as f32 - 1.0)).cos())
            })
            .collect();
        let fft = FftPlanner::new().plan_fft_forward(FFT_SIZE);
        let zero = Complex { re: 0.0, im: 0.0 };

        Self {
            inner,
            shared_bands,
            enable_flag,
            sample_buffer: VecDeque::with_capacity(FFT_SIZE),
            hann_window,
            scratch: vec![zero; fft.get_inplace_scratch_len()],
            spectrum: vec![zero; FFT_SIZE],
            fft,
            band_bins: band_bins(),
        }
    }

    fn process_audio(&mut self, samples: &[f64]) {
        for chunk in samples.chunks_exact(2) {
            let mono = ((chunk[0] + chunk[1]) / 2.0) as f32;
            self.sample_buffer.push_back(mono);

            if self.sample_buffer.len() >= FFT_SIZE {
                self.compute_fft();
                self.sample_buffer.drain(..HOP_SIZE);
            }
        }
    }

    fn compute_fft(&mut self) {
        for ((bin, sample), weight) in self
            .spectrum
            .iter_mut()
            .zip(&self.sample_buffer)
            .zip(&self.hann_window)
        {
            *bin = Complex {
                re: sample * weight,
                im: 0.0,
            };
        }
        self.fft
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);

        let bands = self.band_bins.map(|(start, end)| {
            self.spectrum[start..=end]
                .iter()
                .map(|bin| bin.norm())
                .fold(0.0f32, f32::max)
        });

        let mut shared = self.shared_bands.lock();
        for i in 0..BANDS {
            let mag = bands[i];
            let db = if mag > 0.001 {
                20.0 * mag.log10()
            } else {
                -60.0
            };
            // Map -40dB .. 40dB to 0 .. 100
            let normalized = ((db + 40.0) * (100.0 / 80.0)).clamp(0.0, 100.0);

            // Smooth decay
            shared[i] = (shared[i] * 0.6) + (normalized * 0.4);
        }
    }
}

/// Log-spaced bands from ~21 Hz to ~22 kHz: at 44.1kHz and 8192 points, each bin is ~5.38 Hz.
fn band_bins() -> [(usize, usize); BANDS] {
    let min_freq_idx = 4.0; // ~21 Hz
    let max_freq_idx = (FFT_SIZE / 2) as f32; // ~22 kHz
    std::array::from_fn(|bucket| {
        let p_start = bucket as f32 / BANDS as f32;
        let p_end = (bucket + 1) as f32 / BANDS as f32;

        let ratio = max_freq_idx / min_freq_idx;
        let start_idx = (min_freq_idx * ratio.powf(p_start)) as usize;
        let end_idx = (min_freq_idx * ratio.powf(p_end)) as usize;

        let start_idx = start_idx.clamp(1, max_freq_idx as usize - 1);
        let end_idx = end_idx.clamp(start_idx, max_freq_idx as usize - 1);
        (start_idx, end_idx)
    })
}

impl Sink for VisualizationSink {
    fn start(&mut self) -> SinkResult<()> {
        self.inner.start()
    }

    fn stop(&mut self) -> SinkResult<()> {
        self.inner.stop()
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        let enabled = self.enable_flag.load(std::sync::atomic::Ordering::Relaxed);
        let samples = match &packet {
            AudioPacket::Samples(samples) if enabled => Some(samples.clone()),
            _ => None,
        };
        let res = self.inner.write(packet, converter);

        if enabled {
            if let Some(samples) = samples {
                self.process_audio(&samples);
            }
        } else {
            // If disabled, slowly decay existing bars to 0 instead of freezing them high
            let mut shared = self.shared_bands.lock();
            for i in 0..BANDS {
                shared[i] *= 0.8;
            }
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NullSink;

    impl Sink for NullSink {
        fn write(&mut self, _: AudioPacket, _: &mut Converter) -> SinkResult<()> {
            Ok(())
        }
    }

    /// The analysis exactly as first written: a fresh buffer per FFT, band edges recomputed
    /// each time, the window shifted in place. The sink must keep matching it bit for bit.
    fn reference_bands(samples: &[f64]) -> [f32; BANDS] {
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / (FFT_SIZE as f32 - 1.0)).cos())
            })
            .collect();
        let mut planner = FftPlanner::new();
        let mut buffer: Vec<f32> = Vec::new();
        let mut shared = [0.0f32; BANDS];
        for chunk in samples.chunks_exact(2) {
            buffer.push(((chunk[0] + chunk[1]) / 2.0) as f32);
            if buffer.len() < FFT_SIZE {
                continue;
            }
            let fft = planner.plan_fft_forward(FFT_SIZE);
            let mut spectrum: Vec<Complex<f32>> = buffer
                .iter()
                .zip(window.iter())
                .map(|(s, w)| Complex { re: s * w, im: 0.0 })
                .collect();
            fft.process(&mut spectrum);
            let min_freq_idx = 4.0;
            let max_freq_idx = (FFT_SIZE / 2) as f32;
            for (bucket, band) in shared.iter_mut().enumerate() {
                let ratio = max_freq_idx / min_freq_idx;
                let start = (min_freq_idx * ratio.powf(bucket as f32 / BANDS as f32)) as usize;
                let end = (min_freq_idx * ratio.powf((bucket + 1) as f32 / BANDS as f32)) as usize;
                let start = start.clamp(1, max_freq_idx as usize - 1);
                let end = end.clamp(start, max_freq_idx as usize - 1);
                let mag = spectrum[start..=end]
                    .iter()
                    .map(|bin| bin.norm())
                    .fold(0.0f32, f32::max);
                let db = if mag > 0.001 {
                    20.0 * mag.log10()
                } else {
                    -60.0
                };
                let normalized = ((db + 40.0) * (100.0 / 80.0)).clamp(0.0, 100.0);
                *band = (*band * 0.6) + (normalized * 0.4);
            }
            buffer.drain(0..HOP_SIZE);
        }
        shared
    }

    /// Interleaved stereo: two sweeping tones and a little deterministic noise.
    fn synthetic_signal(frames: usize) -> Vec<f64> {
        let mut noise = 0x2545_f491_4f6c_dd1du64;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let t = frame as f64 / 44_100.0;
            noise ^= noise << 13;
            noise ^= noise >> 7;
            noise ^= noise << 17;
            let hiss = (noise >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
            let low = (2.0 * std::f64::consts::PI * (110.0 + 40.0 * t) * t).sin();
            let high = (2.0 * std::f64::consts::PI * (3_000.0 - 500.0 * t) * t).sin();
            samples.push(0.6 * low + 0.05 * hiss);
            samples.push(0.3 * high + 0.05 * hiss);
        }
        samples
    }

    #[test]
    fn bands_match_the_reference_analysis_bit_for_bit() {
        let samples = synthetic_signal(FFT_SIZE + 12 * HOP_SIZE + 77);
        let bands = Arc::new(Mutex::new([0.0f32; BANDS]));
        let mut sink = VisualizationSink::new(
            Box::new(NullSink),
            bands.clone(),
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        );
        // Packets that split frames across hop boundaries in uneven ways.
        for packet in samples.chunks(2 * 333) {
            sink.process_audio(packet);
        }

        let expected = reference_bands(&samples);
        let actual = *bands.lock();
        assert!(expected.iter().any(|band| *band > 0.0));
        assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
    }
}
