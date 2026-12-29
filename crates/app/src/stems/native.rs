//! The built-in stems engine: Demucs (htdemucs) networks run in the app
//! itself (see [`super::demucs`]), on Meta's published weights, no Python
//! needed.
//!
//! A network takes a piece of exactly one segment and its spectrogram, and
//! gives each stem's spectrogram and each stem's waveform from its time
//! branch; a stem is the sum of the two. Around that, this does what Demucs
//! does around its network: the spectrograms, the piece's level, and
//! cutting a track into overlapping segments that are blended back
//! together.

use crate::lang::{Text, data, keep, tr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Result, anyhow, bail};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Deserialize;

use super::demucs::Demucs;

/// A model folder's `networks` entry: a network file and how much it
/// counts for each stem (a bag like htdemucs_ft has one per stem).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NetworkFile {
    pub file: String,
    #[serde(default)]
    pub weights: Vec<f32>,
}

/// The engine for the networks in `dir`, making `sources`: the one
/// already loaded while something still uses it (live stems keep theirs),
/// else loaded now.
pub fn engine(dir: &Path, files: &[NetworkFile], sources: &[String]) -> Result<Arc<Engine>> {
    type Loaded = Option<(PathBuf, Vec<NetworkFile>, bool, Weak<Engine>)>;
    static LOADED: Mutex<Loaded> = Mutex::new(None);
    let mut loaded = LOADED.lock().map_err(|_| anyhow!(keep!("engine lock")))?;
    // A switch to or from the GPU loads it again.
    let gpu = super::demucs::gpu_wanted();
    if let Some((d, f, g, engine)) = loaded.as_ref()
        && d == dir
        && f == files
        && *g == gpu
        && let Some(engine) = engine.upgrade()
    {
        return Ok(engine);
    }
    let engine = Arc::new(Engine::load(dir, files, sources)?);
    *loaded = Some((dir.to_path_buf(), files.to_vec(), gpu, Arc::downgrade(&engine)));
    Ok(engine)
}

thread_local! {
    static STOP: std::cell::RefCell<Option<Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// Makes `stop` what stops runs on this thread (see [`stopped`]).
pub fn set_stop(stop: Arc<AtomicBool>) {
    STOP.with(|s| *s.borrow_mut() = Some(stop));
}

/// Whether this thread's run should give up (a thread without a stop
/// flag runs to the end).
pub fn stopped() -> bool {
    STOP.with(|s| s.borrow().as_ref().is_some_and(|s| s.load(Ordering::Relaxed)))
}

/// Whether the networks run in our own compute shaders (wgpu) when the GPU
/// is wanted: everywhere but on a Mac (its Metal graph is faster) and in a
/// CUDA build; on a Mac too with `ROFLOXBOX_STEMS_WGPU` set, for testing.
fn wgpu_wanted() -> bool {
    if cfg!(target_os = "macos") {
        std::env::var_os("ROFLOXBOX_STEMS_WGPU").is_some()
    } else {
        !cfg!(feature = "cuda")
    }
}

/// Opens the network at `path`: with the GPU wanted, in our compute shaders
/// (see [`wgpu_wanted`]) or on a Mac as a Metal Performance Shaders graph
/// (or, should that fail, on the processor); else with candle on `device`.
fn open(
    path: &Path,
    sources: usize,
    device: &candle_core::Device,
    (segment, bins, frames): (usize, usize, usize),
) -> Result<Model> {
    if super::demucs::gpu_wanted() && wgpu_wanted() {
        match super::gpu::Gpu::load(path, sources, segment, bins, frames) {
            Ok(gpu) => {
                let name = super::gpu::adapter_name().unwrap_or_default();
                crate::deck::note(crate::lang::fill(tr("Stems: on the GPU, {}"), &[&data(name)]));
                return Ok(Model::Gpu(gpu));
            }
            Err(err) => crate::deck::note(crate::lang::fill(
                tr("Stems: no GPU to run on ({}); on the processor"),
                &[&crate::lang::why(&err)],
            )),
        }
    } else {
        #[cfg(target_os = "macos")]
        if super::demucs::gpu_wanted() {
            match super::mps::Mps::load(path, sources, segment, bins, frames) {
                Ok(mps) => return Ok(Model::Mps(mps)),
                Err(err) => {
                    eprintln!("stems: the GPU graph would not build ({err:#}); on the processor")
                }
            }
        }
    }
    Ok(Model::Candle(Demucs::load(path, sources, device)?))
}

/// Threads the network gets on the processor (Preferences; two by
/// default: they spread the work over time instead of heating up the
/// machine).
static CPU_THREADS: AtomicUsize = AtomicUsize::new(2);
/// The most of the GPU or processor the networks may use, in percent of
/// the time: separating for the decks, and making stems.
static LIVE_SHARE: AtomicUsize = AtomicUsize::new(30);
static MAKE_SHARE: AtomicUsize = AtomicUsize::new(100);

thread_local! {
    /// This thread separates for the decks (see [`set_live`]).
    static LIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Preferences: the share of the time separating may take for the decks
/// and when making stems (percent), and the processor threads.
pub fn set_limits(live: u8, make: u8, threads: u8) {
    LIVE_SHARE.store(usize::from(live.clamp(10, 100)), Ordering::Relaxed);
    MAKE_SHARE.store(usize::from(make.clamp(10, 100)), Ordering::Relaxed);
    CPU_THREADS.store(usize::from(threads.max(1)), Ordering::Relaxed);
}

/// Runs on this thread separate for the decks: they keep to that share.
pub fn set_live() {
    LIVE.with(|l| l.set(true));
}

/// The share of the time this thread's separating may take, 0.1 to 1.
pub fn share() -> f64 {
    let percent = if LIVE.with(std::cell::Cell::get) { &LIVE_SHARE } else { &MAKE_SHARE };
    percent.load(Ordering::Relaxed) as f64 / 100.0
}

/// After `busy` of work, rests as long as keeps this thread to its share
/// (giving up early when its run is stopped).
pub fn rest_after(busy: std::time::Duration) {
    let share = share();
    if share >= 1.0 {
        return;
    }
    let rest = busy.mul_f64(1.0 / share - 1.0).min(std::time::Duration::from_secs(10));
    let until = std::time::Instant::now() + rest;
    while !stopped() {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(20)));
    }
}

/// The thread pool the network runs on when on the processor, apart from
/// the app's other work: one per thread count asked for.
fn cpu_pool() -> Result<Arc<rayon::ThreadPool>> {
    static POOLS: Mutex<Vec<Arc<rayon::ThreadPool>>> = Mutex::new(Vec::new());
    let threads = CPU_THREADS.load(Ordering::Relaxed);
    let mut pools = POOLS.lock().map_err(|_| anyhow!(keep!("stems threads lock")))?;
    if let Some(pool) = pools.iter().find(|p| p.current_num_threads() == threads) {
        return Ok(pool.clone());
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("stems {i}"))
        .build()
        .map_err(|e| anyhow!(keep!("starting the stems threads: {e}")))?;
    let pool = Arc::new(pool);
    pools.push(pool.clone());
    Ok(pool)
}

/// What every htdemucs network works with.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    sources: Vec<String>,
    rate: u32,
    /// Samples in a segment: a piece the network takes (7.8 s).
    segment: usize,
    nfft: usize,
    hop: usize,
}

impl Shape {
    fn bins(&self) -> usize {
        self.nfft / 2
    }

    fn frames(&self) -> usize {
        self.segment.div_ceil(self.hop)
    }
}

/// A network, on the device it runs on.
enum Model {
    /// The Mac's GPU, as one Metal Performance Shaders graph.
    #[cfg(target_os = "macos")]
    Mps(super::mps::Mps),
    /// Any GPU, in our own compute shaders.
    Gpu(super::gpu::Gpu),
    /// candle: an NVIDIA GPU in a CUDA build, else the processor.
    Candle(Demucs),
}

struct Network {
    /// One piece at a time.
    model: Mutex<Model>,
    /// Per stem, in the shape's order.
    weights: Vec<f32>,
}

/// A loaded model: its networks and what they share.
pub struct Engine {
    networks: Vec<Network>,
    shape: Shape,
    spectra: Spectra,
}

impl Engine {
    /// Loads the networks in `dir`, making `sources` (the stems, as the
    /// model's description names them).
    pub fn load(dir: &Path, files: &[NetworkFile], sources: &[String]) -> Result<Self> {
        if files.is_empty() {
            bail!(keep!("no networks listed"));
        }
        let device = super::demucs::device();
        let mut networks = Vec::new();
        let (segment, bins, frames) = (343_980, 2048, 343_980usize.div_ceil(1024));
        for file in files {
            let path = dir.join(&file.file);
            let model = open(&path, sources.len(), &device, (segment, bins, frames))?;
            let weights = if file.weights.is_empty() {
                vec![1.0; sources.len()]
            } else if file.weights.len() == sources.len() {
                file.weights.clone()
            } else {
                bail!(keep!("{}: {} weights for {} stems", file.file, file.weights.len(), sources.len()));
            };
            networks.push(Network { model: Mutex::new(model), weights });
        }
        let shape = Shape {
            sources: sources.to_vec(),
            rate: 44_100,
            segment: 343_980,
            nfft: 4096,
            hop: 1024,
        };
        let spectra = Spectra::new(shape.nfft, shape.hop);
        Ok(Self { networks, shape, spectra })
    }

    pub fn sources(&self) -> &[String] {
        &self.shape.sources
    }

    pub fn sample_rate(&self) -> u32 {
        self.shape.rate
    }

    /// Where the networks run, for the log.
    pub fn device_name(&self) -> Text {
        let Some(network) = self.networks.first() else { return data(String::new()) };
        match network.model.lock().as_deref() {
            #[cfg(target_os = "macos")]
            Ok(Model::Mps(_)) => tr("the GPU (Metal graph)"),
            Ok(Model::Gpu(_)) => {
                crate::lang::fill(tr("the GPU, {}"), &[&data(super::gpu::adapter_name().unwrap_or_default())])
            }
            Ok(Model::Candle(model)) if model.device().is_cpu() => {
                crate::lang::fill(tr("the processor ({} threads)"), &[&CPU_THREADS.load(Ordering::Relaxed)])
            }
            Ok(Model::Candle(_)) => tr("the GPU (CUDA)"),
            Err(_) => data(String::new()),
        }
    }

    /// Runs a silent segment through the first network, so the GPU has its
    /// programs ready before the first real piece.
    pub fn warm(&self) -> Result<()> {
        let network = self.networks.first().ok_or_else(|| anyhow!(keep!("no networks")))?;
        let silence = vec![0.0; self.shape.segment];
        self.run_segment(network, &[silence.clone(), silence]).map(|_| ())
    }

    /// Separates stereo `left`/`right` (at [`Self::sample_rate`]) into each
    /// stem's left and right, the way `demucs` does: at the piece's own
    /// level, in segments overlapping by a quarter. `progress` hears the
    /// share done; `stop` gives up between segments.
    pub fn separate(
        &self,
        left: &[f32],
        right: &[f32],
        progress: &dyn Fn(f32),
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<[Vec<f32>; 2]>> {
        let length = left.len().min(right.len());
        let sources = self.shape.sources.len();
        if length == 0 {
            return Ok(vec![[Vec::new(), Vec::new()]; sources]);
        }
        // The piece at unit level, as the Demucs helper gives it.
        let mono: Vec<f64> = (0..length).map(|i| f64::from(left[i] + right[i]) / 2.0).collect();
        let mean = mono.iter().sum::<f64>() / length as f64;
        let var = mono.iter().map(|m| (m - mean).powi(2)).sum::<f64>() / (length.max(2) - 1) as f64;
        let (mean, std) = (mean as f32, (var.sqrt() + 1e-8) as f32);
        let mix = [
            left[..length].iter().map(|s| (s - mean) / std).collect::<Vec<f32>>(),
            right[..length].iter().map(|s| (s - mean) / std).collect::<Vec<f32>>(),
        ];

        let segment = self.shape.segment;
        let stride = (0.75 * segment as f64) as usize;
        let offsets: Vec<usize> = (0..length).step_by(stride).collect();
        let weight = triangle(segment);
        let steps = (offsets.len() * self.networks.len()) as f32;
        let mut done = 0.0;
        let mut out = vec![[vec![0.0f32; length], vec![0.0f32; length]]; sources];
        let mut totals = vec![0.0f32; sources];
        for network in &self.networks {
            let mut sum = vec![[vec![0.0f32; length], vec![0.0f32; length]]; sources];
            let mut sum_weight = vec![0.0f32; length];
            for &offset in &offsets {
                if stop() {
                    bail!(keep!("stopped"));
                }
                let chunk = segment.min(length - offset);
                let started = std::time::Instant::now();
                let stems = self.run_segment(network, &padded(&mix, offset, chunk, segment))?;
                // Our compute shaders keep to the share themselves, step by
                // step; the others between segments.
                if !matches!(network.model.lock().as_deref(), Ok(Model::Gpu(_))) {
                    rest_after(started.elapsed());
                }
                // The middle `chunk` samples: the padding was split
                // around it.
                let trim = (segment - chunk) / 2;
                for (s, stem) in stems.iter().enumerate() {
                    for c in 0..2 {
                        let to = &mut sum[s][c][offset..offset + chunk];
                        let from = &stem[c][trim..trim + chunk];
                        for ((to, from), w) in to.iter_mut().zip(from).zip(&weight) {
                            *to += w * from;
                        }
                    }
                }
                for (to, w) in sum_weight[offset..offset + chunk].iter_mut().zip(&weight) {
                    *to += w;
                }
                done += 1.0;
                progress(done / steps);
            }
            for (s, stem) in sum.iter().enumerate() {
                let w = network.weights[s];
                totals[s] += w;
                for c in 0..2 {
                    for ((to, from), sw) in out[s][c].iter_mut().zip(&stem[c]).zip(&sum_weight) {
                        *to += w * from / sw;
                    }
                }
            }
        }
        for (stem, total) in out.iter_mut().zip(&totals) {
            for channel in stem.iter_mut() {
                for sample in channel.iter_mut() {
                    *sample = *sample / total * std + mean;
                }
            }
        }
        Ok(out)
    }

    /// The network's outputs (`spec_out`, `wave_out`) for its inputs.
    fn infer(
        &self,
        network: &Network,
        wave: Vec<f32>,
        spec: Vec<f32>,
    ) -> Result<(Vec<f32>, Vec<f32>)> {
        let Shape { segment, .. } = self.shape;
        let (bins, frames) = (self.shape.bins(), self.shape.frames());
        let model = network.model.lock().map_err(|_| anyhow!(keep!("network lock")))?;
        let (spec_out, wave_out) = match &*model {
            #[cfg(target_os = "macos")]
            Model::Mps(mps) => mps.forward(&wave, &spec)?,
            Model::Gpu(gpu) => gpu.forward(&wave, &spec)?,
            Model::Candle(model) => {
                let device = model.device();
                let mix = candle_core::Tensor::from_vec(wave, (1, 2, segment), device)?;
                let spectrum = candle_core::Tensor::from_vec(spec, (1, 4, bins, frames), device)?;
                let (spec_out, wave_out) = if device.is_cpu() {
                    cpu_pool()?.install(|| model.forward(&mix, &spectrum))?
                } else {
                    model.forward(&mix, &spectrum)?
                };
                (
                    spec_out.flatten_all()?.to_vec1::<f32>()?,
                    wave_out.flatten_all()?.to_vec1::<f32>()?,
                )
            }
        };
        if !spec_out.iter().chain(&wave_out).all(|x| x.is_finite()) {
            bail!(keep!("the network gave something other than numbers"));
        }
        Ok((spec_out, wave_out))
    }

    /// One segment through a network: each stem's left and right.
    fn run_segment(&self, network: &Network, mix: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>> {
        let Shape { segment, .. } = self.shape;
        let (bins, frames) = (self.shape.bins(), self.shape.frames());
        let sources = self.shape.sources.len();
        // [1, 4, bins, frames]: left re, left im, right re, right im.
        let mut spec = vec![0.0f32; 4 * bins * frames];
        for (c, channel) in mix.iter().enumerate() {
            let z = self.spectra.forward(channel);
            for f in 0..bins {
                for t in 0..frames {
                    let value = z[f * frames + t];
                    spec[((2 * c) * bins + f) * frames + t] = value.re;
                    spec[((2 * c + 1) * bins + f) * frames + t] = value.im;
                }
            }
        }
        let wave: Vec<f32> = mix.iter().flatten().copied().collect();
        let (spec_out, wave_out) = self.infer(network, wave, spec)?;
        if spec_out.len() != sources * 4 * bins * frames || wave_out.len() != sources * 2 * segment
        {
            bail!(keep!("the network gave the wrong amount of audio"));
        }
        let mut stems = Vec::with_capacity(sources);
        let mut z = vec![Complex32::default(); bins * frames];
        for s in 0..sources {
            let mut stem: [Vec<f32>; 2] = Default::default();
            for (c, out) in stem.iter_mut().enumerate() {
                let re = &spec_out[((s * 4 + 2 * c) * bins) * frames..][..bins * frames];
                let im = &spec_out[((s * 4 + 2 * c + 1) * bins) * frames..][..bins * frames];
                for (i, z) in z.iter_mut().enumerate() {
                    *z = Complex32::new(re[i], im[i]);
                }
                let time = &wave_out[(s * 2 + c) * segment..][..segment];
                *out = self.spectra.inverse(&z, frames, segment);
                for (o, t) in out.iter_mut().zip(time) {
                    *o += t;
                }
            }
            stems.push(stem);
        }
        Ok(stems)
    }
}

/// Demucs's blend between overlapping segments: rising to the middle and
/// falling again, at most 1.
fn triangle(length: usize) -> Vec<f32> {
    let half = length / 2;
    let weight: Vec<f32> = (1..=half).chain((1..=length - half).rev()).map(|w| w as f32).collect();
    let max = weight.iter().copied().fold(0.0, f32::max);
    weight.into_iter().map(|w| w / max).collect()
}

/// `segment` samples of `mix` around `chunk` samples from `offset`: the
/// track on both sides where there is track, silence past its ends.
fn padded(mix: &[Vec<f32>; 2], offset: usize, chunk: usize, segment: usize) -> [Vec<f32>; 2] {
    let length = mix[0].len() as isize;
    let start = offset as isize - ((segment - chunk) / 2) as isize;
    [0, 1].map(|c| {
        (start..start + segment as isize)
            .map(|i| if (0..length).contains(&i) { mix[c][i as usize] } else { 0.0 })
            .collect()
    })
}

/// Demucs's spectrogram and its inverse: a normalised STFT with a periodic
/// Hann window, the signal padded so frame `t` is centred on sample
/// `t * hop` (reflecting at the ends), the top bin left out.
struct Spectra {
    nfft: usize,
    hop: usize,
    window: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
}

impl Spectra {
    fn new(nfft: usize, hop: usize) -> Self {
        let window = (0..nfft)
            .map(|n| {
                let x = std::f64::consts::TAU * n as f64 / nfft as f64;
                (0.5 - 0.5 * x.cos()) as f32
            })
            .collect();
        let mut planner = FftPlanner::new();
        Self {
            nfft,
            hop,
            window,
            forward: planner.plan_fft_forward(nfft),
            inverse: planner.plan_fft_inverse(nfft),
        }
    }

    /// `x`'s spectrogram, `[bin][frame]`, with `ceil(len / hop)` frames.
    fn forward(&self, x: &[f32]) -> Vec<Complex32> {
        let (nfft, hop) = (self.nfft, self.hop);
        let frames = x.len().div_ceil(hop);
        let pad = hop / 2 * 3;
        // Demucs pads by 3/2 hop (and up to whole frames) itself, then
        // the STFT pads by half a window: both reflecting.
        let outer = reflect(x, pad, pad + frames * hop - x.len());
        let signal = reflect(&outer, nfft / 2, nfft / 2);
        let bins = nfft / 2;
        let scale = 1.0 / (nfft as f32).sqrt();
        let mut z = vec![Complex32::default(); bins * frames];
        let mut buffer = vec![Complex32::default(); nfft];
        // The STFT's frames 2.. 2 + frames: the ones Demucs keeps.
        for t in 0..frames {
            let start = (t + 2) * hop;
            for (n, b) in buffer.iter_mut().enumerate() {
                *b = Complex32::new(signal[start + n] * self.window[n], 0.0);
            }
            self.forward.process(&mut buffer);
            for f in 0..bins {
                z[f * frames + t] = buffer[f] * scale;
            }
        }
        z
    }

    /// The `length` samples a spectrogram from [`Self::forward`] (of a
    /// `length`-sample signal, `frames` frames) stands for.
    fn inverse(&self, z: &[Complex32], frames: usize, length: usize) -> Vec<f32> {
        let (nfft, hop) = (self.nfft, self.hop);
        let bins = nfft / 2;
        let pad = hop / 2 * 3;
        // The frames left out on each side are silent; so is the top bin.
        let all = frames + 4;
        let mut y = vec![0.0f32; nfft + hop * (all - 1)];
        let mut envelope = vec![0.0f32; y.len()];
        let scale = 1.0 / (nfft as f32).sqrt();
        let mut buffer = vec![Complex32::default(); nfft];
        for t in 0..all {
            let start = t * hop;
            for (n, w) in self.window.iter().enumerate() {
                envelope[start + n] += w * w;
            }
            if !(2..2 + frames).contains(&t) {
                continue;
            }
            buffer.fill(Complex32::default());
            for f in 0..bins {
                let value = z[f * frames + t - 2];
                buffer[f] = value;
                if f > 0 {
                    buffer[nfft - f] = value.conj();
                }
            }
            self.inverse.process(&mut buffer);
            for (n, b) in buffer.iter().enumerate() {
                y[start + n] += b.re * scale * self.window[n];
            }
        }
        let first = nfft / 2 + pad;
        (first..first + length)
            .map(|i| if envelope[i] > 1e-11 { y[i] / envelope[i] } else { 0.0 })
            .collect()
    }
}

/// `x` with `left` and `right` samples mirrored on (the edge sample itself
/// not repeated); a short `x` gets silence first, as Demucs does.
fn reflect(x: &[f32], left: usize, right: usize) -> Vec<f32> {
    let longest = left.max(right);
    if x.len() <= longest {
        let extra = longest - x.len() + 1;
        let extra_right = right.min(extra);
        let extra_left = extra - extra_right;
        let mut longer = vec![0.0; extra_left];
        longer.extend_from_slice(x);
        longer.resize(longer.len() + extra_right, 0.0);
        return reflect(&longer, left - extra_left, right - extra_right);
    }
    let n = x.len() as isize;
    (-(left as isize)..n + right as isize)
        .map(|i| {
            let j = if i < 0 {
                -i
            } else if i >= n {
                2 * (n - 1) - i
            } else {
                i
            };
            x[j as usize]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn reflect_mirrors_without_repeating_the_edge() {
        assert_eq!(reflect(&[1.0, 2.0, 3.0], 2, 1), vec![3.0, 2.0, 1.0, 2.0, 3.0, 2.0]);
    }

    #[test]
    fn triangle_peaks_in_the_middle() {
        assert_eq!(triangle(4), vec![0.5, 1.0, 1.0, 0.5]);
        assert_eq!(triangle(5), vec![1.0 / 3.0, 2.0 / 3.0, 1.0, 2.0 / 3.0, 1.0 / 3.0]);
    }

    /// Values from Demucs's own `_spec` and `_ispec` (PyTorch), for a
    /// small window.
    #[test]
    fn spectra_match_demucs() {
        let spectra = Spectra::new(64, 16);
        let x: Vec<f32> = (0..300).map(|i| ((i * i) as f64 * 0.37).sin() as f32).collect();
        let z = spectra.forward(&x);
        let frames = 19;
        assert_eq!(z.len(), 32 * frames);
        let close = |a: f32, b: f32| (a - b).abs() < 2e-4;
        for (f, t, re, im) in [
            (0, 0, 0.067603, 0.0),
            (5, 3, 0.287409, -0.071365),
            (31, 18, -0.173691, -0.180745),
            (12, 10, -0.165215, 0.385561),
        ] {
            let v = z[f * frames + t];
            assert!(close(v.re, re) && close(v.im, im), "({f}, {t}): {v}");
        }
        let back = spectra.inverse(&z, frames, x.len());
        for (i, want) in
            [(0, 0.001350), (7, -0.526352), (50, 0.985976), (150, -0.264484), (299, -0.409525)]
        {
            assert!(close(back[i], want), "[{i}]: {} not {want}", back[i]);
        }
    }

    /// Separates `ROFLOXBOX_TEST_WAV` (44.1 kHz) with Meta's checkpoint
    /// `ROFLOXBOX_TEST_NETWORK` (htdemucs) into `rust-<stem>.wav` beside it.
    #[test]
    #[ignore = "needs a checkpoint"]
    fn separates_a_file() -> Result<()> {
        let network = PathBuf::from(std::env::var("ROFLOXBOX_TEST_NETWORK")?);
        let wav = PathBuf::from(std::env::var("ROFLOXBOX_TEST_WAV")?);
        let dir = network.parent().context("its folder")?.to_path_buf();
        let file = network.file_name().context("its name")?.to_string_lossy().into_owned();
        let sources: Vec<String> =
            ["drums", "bass", "other", "vocals"].iter().map(|s| s.to_string()).collect();
        let started = std::time::Instant::now();
        let engine = Engine::load(&dir, &[NetworkFile { file, weights: vec![] }], &sources)?;
        eprintln!("loaded in {:.1} s", started.elapsed().as_secs_f32());
        let audio = rofloxbox_audio::decode_file(&wav)?;
        assert_eq!(audio.sample_rate, engine.sample_rate());
        let samples = audio.to_f32();
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let right: Vec<f32> = samples.iter().skip(1).step_by(2).copied().collect();
        let started = std::time::Instant::now();
        let stems = engine.separate(&left, &right, &|_| {}, &|| false)?;
        eprintln!(
            "{:.1} s for {:.1} s of audio",
            started.elapsed().as_secs_f32(),
            left.len() as f32 / 44_100.0
        );
        for (name, [l, r]) in engine.sources().iter().zip(&stems) {
            let interleaved: Vec<f32> = l.iter().zip(r).flat_map(|(l, r)| [*l, *r]).collect();
            rofloxbox_audio::write_float_wav_file(
                &dir.join(format!("rust-{name}.wav")),
                44_100,
                &interleaved,
            )?;
        }
        Ok(())
    }
}
