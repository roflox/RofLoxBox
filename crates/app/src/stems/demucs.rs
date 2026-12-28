//! The Hybrid Transformer Demucs network (htdemucs and its variants),
//! written with candle after Demucs's own PyTorch code (MIT), so it runs
//! the weights Meta publishes as they come: a PyTorch checkpoint, read
//! directly. On a Mac it runs on the GPU (Metal), elsewhere on the
//! processor.
//!
//! Only the network: it takes a piece of exactly one segment and its
//! spectrogram, and gives each stem's spectrogram and each stem's waveform
//! from its time branch (see [`super::native`] for what goes around it).
//!
//! Tensors are kept channels last — the frequency branch as [F, T, C], the
//! time branch as [T, 1, C] — and every convolution is done as a few large
//! matrix products over shifted slices: the shape GPUs and matrix units
//! work fastest on, and no copies to switch layouts between layers.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use candle_core::{D, DType, Device, Tensor};

/// Queries attended to at a time: the whole score table (8 heads by ~2700
/// by ~2700) is over 200 MB at once; half of it at a time is enough.
const ATTENTION_SLICE: usize = 1344;
/// The settings every htdemucs model has.
const KERNEL: usize = 8;
const STRIDE: usize = 4;
const DEPTH: usize = 4;
const HEADS: usize = 8;
const LAYERS: usize = 5;
const FREQ_EMB_SCALE: f64 = 0.2;
const EMB_SCALE: f64 = 10.0;
const MAX_PERIOD: f64 = 10_000.0;
const EPS: f64 = 1e-5;

/// A convolution as matrix products: one [Cin, Cout] matrix per tap.
struct Conv {
    taps: Vec<Tensor>,
    bias: Tensor,
}

impl Conv {
    /// From PyTorch's [Cout, Cin, K] or [Cout, Cin, Kh, Kw] weight (taps in
    /// row-major order), keeping output channels `from..from + count`.
    fn new(weight: &Tensor, bias: &Tensor, from: usize, count: usize) -> Result<Self> {
        let dims = weight.dims();
        let (co, ci) = (dims[0], dims[1]);
        let taps: usize = dims[2..].iter().product();
        let w = weight.reshape((co, ci, taps))?.narrow(0, from, count)?;
        let taps = (0..taps)
            .map(|k| Ok(w.narrow(2, k, 1)?.squeeze(2)?.t()?.contiguous()?))
            .collect::<Result<_>>()?;
        Ok(Self { taps, bias: bias.narrow(0, from, count)?.contiguous()? })
    }

    /// The product of `slices` (each [N, Cin], one per tap) with the taps.
    fn apply(&self, slices: impl IntoIterator<Item = Result<Tensor>>) -> Result<Tensor> {
        let mut out: Option<Tensor> = None;
        for (slice, tap) in slices.into_iter().zip(&self.taps) {
            let y = slice?.matmul(tap)?;
            out = Some(match out {
                Some(sum) => (sum + y)?,
                None => y,
            });
        }
        Ok(out.context("no taps")?.broadcast_add(&self.bias)?)
    }
}

/// A convolution followed by a GLU: its two halves as separate products, so
/// neither has to be cut out of the other.
struct Glu {
    a: Conv,
    b: Conv,
}

/// A transposed convolution (kernel 8, stride 4) as one product with
/// [Cin, 8 * Cout] and an overlap-add.
struct ConvTr {
    all: Tensor,
    bias: Tensor,
    out: usize,
}

/// A loaded network.
pub struct Demucs {
    weights: HashMap<String, Tensor>,
    convs: HashMap<String, Conv>,
    glus: HashMap<String, Glu>,
    convs_tr: HashMap<String, ConvTr>,
    device: Device,
    /// The precision it computes in (weights and activations).
    dtype: DType,
    sources: usize,
    /// Channels around the transformer, when they are changed for it.
    bottom: bool,
}

/// The precision the networks compute in: single. Half
/// (`ROFLOXBOX_STEMS_F16`, on the GPU) was measured at only 5–8% faster,
/// its stems 41–57 dB from Demucs's instead of over 100 (single samples off
/// by up to 2% of full scale): the time goes to the number of steps, not
/// the memory moved.
pub fn precision(device: &Device) -> DType {
    if device.is_metal() && std::env::var_os("ROFLOXBOX_STEMS_F16").is_some() {
        DType::F16
    } else {
        DType::F32
    }
}

/// Whether the networks may run on a GPU (Preferences; on by default).
static USE_GPU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_gpu(on: bool) {
    USE_GPU.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a GPU is asked for (Preferences, and `ROFLOXBOX_STEMS_CPU` not
/// set).
pub fn gpu_wanted() -> bool {
    USE_GPU.load(std::sync::atomic::Ordering::Relaxed)
        && std::env::var_os("ROFLOXBOX_STEMS_CPU").is_none()
}

/// Whether this build can run the networks on a GPU: every build can, a
/// Mac's through Metal, others through Vulkan or DirectX 12 (or CUDA in a
/// `cuda` build); without one they run on the processor.
pub fn gpu_built_in() -> bool {
    true
}

/// The device candle runs the networks on: an NVIDIA GPU in a CUDA build
/// when it is wanted, else the processor. (A Mac's GPU runs them as a Metal
/// graph instead, see `super::mps`.)
pub fn device() -> Device {
    #[cfg(feature = "cuda")]
    if gpu_wanted()
        && let Ok(device) = Device::new_cuda(0)
    {
        return device;
    }
    Device::Cpu
}

impl Demucs {
    /// Loads Meta's checkpoint (`.th`) at `path`, for `sources` stems.
    pub fn load(path: &Path, sources: usize, device: &Device) -> Result<Self> {
        let tensors = candle_core::pickle::read_all_with_key(path, Some("state"))
            .with_context(|| format!("reading {}", path.display()))?;
        let mut weights = HashMap::new();
        for (name, tensor) in tensors {
            weights.insert(name, tensor.to_dtype(DType::F32)?.to_device(device)?);
        }
        // Each residual branch ends a · sigmoid(b) · scale: the scale goes
        // into the `a` half of the norm before it, saving a pass.
        let scaled: Vec<String> =
            weights.keys().filter_map(|k| k.strip_suffix(".6.scale")).map(str::to_owned).collect();
        for layer in scaled {
            let scale = weights[&format!("{layer}.6.scale")].clone();
            for part in ["weight", "bias"] {
                let key = format!("{layer}.4.{part}");
                let w = weights.get(&key).with_context(|| format!("no {key}"))?;
                let half = scale.dim(0)?;
                let a = w.narrow(0, 0, half)?.mul(&scale)?;
                let b = w.narrow(0, half, half)?;
                weights.insert(key, Tensor::cat(&[&a, &b], 0)?);
            }
        }
        let first = weights.get("encoder.0.conv.weight").map(|w| w.dims().to_vec());
        let last = weights.get("decoder.3.conv_tr.weight").map(|w| w.dims().to_vec());
        if first.as_deref() != Some(&[48, 4, KERNEL, 1])
            || last.as_ref().and_then(|d| d.get(1)) != Some(&(4 * sources))
        {
            bail!("not an htdemucs network for {sources} stems");
        }
        let dtype = precision(device);
        for weight in weights.values_mut() {
            *weight = weight.to_dtype(dtype)?;
        }
        let (mut convs, mut glus, mut convs_tr) = (HashMap::new(), HashMap::new(), HashMap::new());
        for (name, weight) in &weights {
            let Some(layer) = name.strip_suffix(".weight") else { continue };
            if weight.rank() < 3 {
                continue;
            }
            let bias = weights.get(&format!("{layer}.bias")).context("a bias")?;
            let co = weight.dim(0)?;
            if layer.ends_with("conv_tr") {
                // [Cin, Cout, K(, 1)] → [Cin, K * Cout], tap-major.
                let (ci, out, k) = (co, weight.dim(1)?, weight.dim(2)?);
                let all = weight
                    .reshape((ci, out, k))?
                    .transpose(1, 2)?
                    .contiguous()?
                    .reshape((ci, k * out))?;
                convs_tr.insert(layer.to_owned(), ConvTr { all, bias: bias.clone(), out });
            } else if layer.ends_with(".3") {
                // Normalised over both halves together: one product.
                convs.insert(layer.to_owned(), Conv::new(weight, bias, 0, co)?);
            } else if layer.ends_with("rewrite") {
                let a = Conv::new(weight, bias, 0, co / 2)?;
                let b = Conv::new(weight, bias, co / 2, co / 2)?;
                glus.insert(layer.to_owned(), Glu { a, b });
            } else {
                convs.insert(layer.to_owned(), Conv::new(weight, bias, 0, co)?);
            }
        }
        Ok(Self {
            bottom: weights.contains_key("channel_upsampler.weight"),
            weights,
            convs,
            glus,
            convs_tr,
            device: device.clone(),
            dtype,
            sources,
        })
    }

    /// Where its weights are, and its inputs must be.
    pub fn device(&self) -> &Device {
        &self.device
    }

    fn w(&self, name: &str) -> Result<&Tensor> {
        self.weights.get(name).with_context(|| format!("the network has no {name}"))
    }

    fn conv(&self, name: &str) -> Result<&Conv> {
        self.convs.get(name).with_context(|| format!("the network has no {name}"))
    }

    fn glu(&self, name: &str) -> Result<&Glu> {
        self.glus.get(name).with_context(|| format!("the network has no {name}"))
    }

    /// The network on a piece: `mix` [1, 2, L] and its spectrogram `spec`
    /// [1, 4, F, T] give each stem's spectrogram [1, S, 4, F, T] and its
    /// waveform from the time branch [1, S, 2, L].
    pub fn forward(&self, mix: &Tensor, spec: &Tensor) -> Result<(Tensor, Tensor)> {
        let (_, _, freqs, frames) = spec.dims4()?;
        let length = mix.dim(2)?;
        let (mean, std) = mean_std(spec)?;
        let x = spec.broadcast_sub(&mean)?.broadcast_div(&(&std + EPS)?)?;
        let mut x = x.squeeze(0)?.permute((1, 2, 0))?.contiguous()?.to_dtype(self.dtype)?;
        let (mean_t, std_t) = mean_std(mix)?;
        let xt = mix.broadcast_sub(&mean_t)?.broadcast_div(&(&std_t + EPS)?)?;
        let mut xt = xt.squeeze(0)?.t()?.unsqueeze(1)?.contiguous()?.to_dtype(self.dtype)?;

        let mut saved = Vec::new();
        let mut saved_t = Vec::new();
        let mut lengths_t = Vec::new();
        for i in 0..DEPTH {
            lengths_t.push(xt.dim(0)?);
            xt = self.encode(&format!("tencoder.{i}"), &xt, true)?;
            saved_t.push(xt.clone());
            x = self.encode(&format!("encoder.{i}"), &x, false)?;
            if i == 0 {
                // Where in the spectrum: a learnt embedding per bin.
                let bins = x.dim(0)?;
                let emb = self.w("freq_emb.embedding.weight")?.narrow(0, 0, bins)?;
                let emb = (emb.unsqueeze(1)? * (EMB_SCALE * FREQ_EMB_SCALE))?;
                x = x.broadcast_add(&emb)?;
            }
            saved.push(x.clone());
        }

        let (f, t, _) = x.dims3()?;
        if self.bottom {
            x = self.pointwise("channel_upsampler", &x)?;
            xt = self.pointwise("channel_upsampler_t", &xt)?;
        }
        // Tokens time-major: (t, f).
        let c = x.dim(2)?;
        let tokens = x.permute((1, 0, 2))?.contiguous()?.reshape((1, t * f, c))?;
        let tokens_t = xt.squeeze(1)?.unsqueeze(0)?;
        let (tokens, tokens_t) = self.transformer(&tokens, &tokens_t, f, t)?;
        x = tokens.reshape((t, f, c))?.permute((1, 0, 2))?.contiguous()?;
        xt = tokens_t.squeeze(0)?.unsqueeze(1)?;
        if self.bottom {
            x = self.pointwise("channel_downsampler", &x)?;
            xt = self.pointwise("channel_downsampler_t", &xt)?;
        }

        for i in 0..DEPTH {
            let last = i == DEPTH - 1;
            let skip = saved.pop().context("skips")?;
            x = self.decode(&format!("decoder.{i}"), &x, &skip, None, last)?;
            let skip = saved_t.pop().context("skips")?;
            let length = lengths_t.pop().context("lengths")?;
            xt = self.decode(&format!("tdecoder.{i}"), &xt, &skip, Some(length), last)?;
        }

        let s = self.sources;
        let x = x.to_dtype(DType::F32)?.permute((2, 0, 1))?.contiguous()?;
        let x = x.reshape((1, s, 4, freqs, frames))?;
        let x = x.broadcast_mul(&std.unsqueeze(1)?)?.broadcast_add(&mean.unsqueeze(1)?)?;
        let xt = xt.to_dtype(DType::F32)?.squeeze(1)?.t()?.contiguous()?;
        let xt = xt.reshape((1, s, 2, length))?;
        let xt = xt.broadcast_mul(&std_t.unsqueeze(1)?)?.broadcast_add(&mean_t.unsqueeze(1)?)?;
        Ok((x, xt))
    }

    /// `HEncLayer` on [L, R, C]: a strided convolution along L (the
    /// frequencies, or the time branch's samples), its residual branches
    /// along the frames (or the samples) and a 1×1 rewrite.
    fn encode(&self, name: &str, x: &Tensor, time: bool) -> Result<Tensor> {
        let length = x.dim(0)?;
        let x = if length % STRIDE == 0 {
            x.clone()
        } else {
            x.pad_with_zeros(0, 0, STRIDE - length % STRIDE)?
        };
        let y = self.strided(&format!("{name}.conv"), &x)?.gelu_erf()?;
        let y = self.dconv(&format!("{name}.dconv"), &y, time)?;
        self.glu_along(&format!("{name}.rewrite"), &y, 0, false)
    }

    /// `HDecLayer` on [L, R, C]: back up by the stride along L. The time
    /// branch is cut to `length`; the frequencies lose the padding.
    fn decode(
        &self,
        name: &str,
        x: &Tensor,
        skip: &Tensor,
        length: Option<usize>,
        last: bool,
    ) -> Result<Tensor> {
        let x = (x + skip)?;
        let time = length.is_some();
        let y = if time {
            // 3 wide along the samples.
            self.glu_along(&format!("{name}.rewrite"), &x.transpose(0, 1)?, 1, false)?
                .transpose(0, 1)?
        } else {
            // 3×3 over frequencies and frames.
            self.glu_along(&format!("{name}.rewrite"), &x, 1, true)?
        };
        let y = self.dconv(&format!("{name}.dconv"), &y, time)?;
        let z = self.transposed(&format!("{name}.conv_tr"), &y)?;
        let pad = KERNEL / 4;
        let z = match length {
            Some(length) => z.narrow(0, pad, length)?,
            None => z.narrow(0, pad, z.dim(0)? - 2 * pad)?,
        };
        if last { Ok(z) } else { Ok(z.gelu_erf()?) }
    }

    /// `DConv` on [L, R, C]: residual branches of dilated convolutions along
    /// R, each L row on its own; for the time branch ([T, 1, C]) along T.
    fn dconv(&self, name: &str, x: &Tensor, time: bool) -> Result<Tensor> {
        // As [S, T, C]: rows S, each convolved along its T.
        let mut x = if time { x.transpose(0, 1)?.contiguous()? } else { x.contiguous()? };
        for d in 0..2 {
            let layer = format!("{name}.layers.{d}");
            let dilation = 1 << d;
            let y = self.conv_along_t(&format!("{layer}.0"), &x, dilation)?;
            let y = self.group_norm(&format!("{layer}.1"), &y)?.gelu_erf()?;
            let (s, t, c) = y.dims3()?;
            let rows = y.reshape((s * t, c))?;
            let y = self.conv(&format!("{layer}.3"))?.apply([Ok(rows)])?.reshape((s, t, ()))?;
            let y = self.group_norm(&format!("{layer}.4"), &y)?;
            let y = glu_last(&y)?;
            // (The layer scale is in the norm's weights.)
            x = (x + y)?;
        }
        if time { Ok(x.transpose(0, 1)?.contiguous()?) } else { Ok(x) }
    }

    /// A 3-wide convolution along T of [S, T, C], `dilation` apart.
    fn conv_along_t(&self, name: &str, x: &Tensor, dilation: usize) -> Result<Tensor> {
        let (s, t, _) = x.dims3()?;
        let padded = x.pad_with_zeros(1, dilation, dilation)?;
        let offsets: Vec<usize> = (0..3).map(|k| k * dilation).collect();
        let (rows, width) = shifted(&padded, &offsets, s)?;
        let y = self.conv(name)?.apply(rows.into_iter().map(Ok))?;
        unflatten(&y, s, width, t)
    }

    /// A convolution then GLU on [L, R, C]: 1×1, or 3 wide along R (`pad`
    /// 1), or 3×3 (`square`).
    fn glu_along(&self, name: &str, x: &Tensor, pad: usize, square: bool) -> Result<Tensor> {
        let glu = self.glu(name)?;
        let (l, r, c) = x.dims3()?;
        if !square && pad == 0 {
            let rows = x.contiguous()?.reshape((l * r, c))?;
            let a = glu.a.apply([Ok(rows.clone())])?;
            let b = glu.b.apply([Ok(rows)])?;
            return Ok((a * candle_nn::ops::sigmoid(&b)?)?.reshape((l, r, ()))?);
        }
        let (padded, offsets) = if square {
            let padded = x.pad_with_zeros(0, 1, 1)?.pad_with_zeros(1, 1, 1)?;
            let w = r + 2;
            (padded, (0..9).map(|k| (k / 3) * w + k % 3).collect::<Vec<_>>())
        } else {
            (x.pad_with_zeros(1, pad, pad)?, (0..1 + 2 * pad).collect())
        };
        let (rows, width) = shifted(&padded, &offsets, l)?;
        let a = glu.a.apply(rows.iter().cloned().map(Ok))?;
        let b = glu.b.apply(rows.into_iter().map(Ok))?;
        let y = (a * candle_nn::ops::sigmoid(&b)?)?;
        unflatten(&y, l, width, r)
    }

    /// A 1×1 convolution of [L, R, C].
    fn pointwise(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let (l, r, c) = x.dims3()?;
        let rows = x.contiguous()?.reshape((l * r, c))?;
        Ok(self.conv(name)?.apply([Ok(rows)])?.reshape((l, r, ()))?)
    }

    /// The encoders' convolution along L of [L, R, C]: kernel 8, stride 4,
    /// padding 2 (L a multiple of 4).
    fn strided(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let conv = self.conv(name)?;
        let (l, r, c) = x.dims3()?;
        let out = l / STRIDE;
        // Padded to 4 * (out + 1): output j takes rows 4j + k, which is
        // block j + k / 4, row k % 4.
        let blocks = x.pad_with_zeros(0, 2, 2)?.reshape((out + 1, STRIDE, r, c))?;
        let slices = (0..KERNEL).map(|k| {
            let slice = blocks.narrow(0, k / STRIDE, out)?.narrow(1, k % STRIDE, 1)?;
            Ok(slice.contiguous()?.reshape((out * r, c))?)
        });
        Ok(conv.apply(slices)?.reshape((out, r, ()))?)
    }

    /// The decoders' transposed convolution along L of [L, R, C]: kernel 8,
    /// stride 4, giving 4 * (L + 1) rows (before any cut).
    fn transposed(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let conv = self.convs_tr.get(name).with_context(|| format!("no {name}"))?;
        let (l, r, c) = x.dims3()?;
        let co = conv.out;
        let y = x.contiguous()?.reshape((l * r, c))?.matmul(&conv.all)?;
        // [L, R, 2, 4, Co]: taps 0–3 land in block j, taps 4–7 in block j + 1.
        let y = y.reshape((l, r, 2, STRIDE, co))?;
        let first = y.narrow(2, 0, 1)?.squeeze(2)?.permute((0, 2, 1, 3))?;
        let second = y.narrow(2, 1, 1)?.squeeze(2)?.permute((0, 2, 1, 3))?;
        let first = first.pad_with_zeros(0, 0, 1)?;
        let second = second.pad_with_zeros(0, 1, 0)?;
        let z = (first + second)?.reshape((STRIDE * (l + 1), r, co))?;
        Ok(z.broadcast_add(&conv.bias)?)
    }

    /// `GroupNorm` with one group on [S, T, C]: each S row over all its T
    /// and C, then each channel's scale and shift.
    fn group_norm(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let (s, t, c) = x.dims3()?;
        let w = self.w(&format!("{name}.weight"))?;
        let b = self.w(&format!("{name}.bias"))?;
        let flat = x.contiguous()?.reshape((s, t * c))?;
        if t * c <= 1 << 16 {
            // All in one pass of the fused kernel, the channels' scale and
            // shift repeated along the row.
            let w = w.unsqueeze(0)?.repeat((t, 1))?.flatten_all()?;
            let b = b.unsqueeze(0)?.repeat((t, 1))?.flatten_all()?;
            let y = candle_nn::ops::layer_norm(&flat, &w, &b, EPS as f32)?;
            return Ok(y.reshape((s, t, c))?);
        }
        // Rows too long for it: the statistics (summed in single
        // precision), then one scale and shift per row and channel.
        let flat = flat.to_dtype(DType::F32)?;
        let mean = flat.mean_keepdim(1)?;
        let var = flat.sqr()?.mean_keepdim(1)?.sub(&mean.sqr()?)?;
        let inv = (var + EPS)?.sqrt()?.recip()?;
        let (w, b) = (w.to_dtype(DType::F32)?, b.to_dtype(DType::F32)?);
        let scale = inv.broadcast_mul(&w.unsqueeze(0)?)?; // [S, C]
        let shift = b.unsqueeze(0)?.broadcast_sub(&mean.broadcast_mul(&scale)?)?;
        let (scale, shift) = (scale.to_dtype(self.dtype)?, shift.to_dtype(self.dtype)?);
        Ok(x.broadcast_mul(&scale.unsqueeze(1)?)?.broadcast_add(&shift.unsqueeze(1)?)?)
    }

    /// `CrossTransformerEncoder`: the frequency branch's tokens [1, T * F, C]
    /// (time-major) and the time branch's [1, T2, C] attend to themselves
    /// and each other.
    fn transformer(
        &self,
        x: &Tensor,
        xt: &Tensor,
        f: usize,
        t1: usize,
    ) -> Result<(Tensor, Tensor)> {
        let c = x.dim(2)?;
        let t2 = xt.dim(1)?;
        let pos = sin_embedding_2d(c, f, t1, &self.device)?.to_dtype(self.dtype)?;
        let mut x = self.layer_norm("crosstransformer.norm_in", x)?.broadcast_add(&pos)?;
        let pos = sin_embedding(t2, c, &self.device)?.to_dtype(self.dtype)?;
        let mut xt = self.layer_norm("crosstransformer.norm_in_t", xt)?.broadcast_add(&pos)?;
        for i in 0..LAYERS {
            let (layer, layer_t) =
                (format!("crosstransformer.layers.{i}"), format!("crosstransformer.layers_t.{i}"));
            if i % 2 == 0 {
                x = self.self_layer(&layer, &x)?;
                xt = self.self_layer(&layer_t, &xt)?;
            } else {
                let old = x.clone();
                x = self.cross_layer(&layer, &x, &xt)?;
                xt = self.cross_layer(&layer_t, &xt, &old)?;
            }
        }
        Ok((x, xt))
    }

    /// `MyTransformerEncoderLayer`, normalising first, ending in a group norm.
    fn self_layer(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let q = self.layer_norm(&format!("{name}.norm1"), x)?;
        let a = self.attention(&format!("{name}.self_attn"), &q, &q)?;
        let x = (x + self.layer_scale(&format!("{name}.gamma_1"), &a)?)?;
        let h = self.feed_forward(name, &self.layer_norm(&format!("{name}.norm2"), &x)?)?;
        let x = (x + self.layer_scale(&format!("{name}.gamma_2"), &h)?)?;
        self.group_norm(&format!("{name}.norm_out"), &x)
    }

    /// `CrossTransformerEncoderLayer`: `q` attends to `k`.
    fn cross_layer(&self, name: &str, q: &Tensor, k: &Tensor) -> Result<Tensor> {
        let nq = self.layer_norm(&format!("{name}.norm1"), q)?;
        let nk = self.layer_norm(&format!("{name}.norm2"), k)?;
        let a = self.attention(&format!("{name}.cross_attn"), &nq, &nk)?;
        let x = (q + self.layer_scale(&format!("{name}.gamma_1"), &a)?)?;
        let h = self.feed_forward(name, &self.layer_norm(&format!("{name}.norm3"), &x)?)?;
        let x = (x + self.layer_scale(&format!("{name}.gamma_2"), &h)?)?;
        self.group_norm(&format!("{name}.norm_out"), &x)
    }

    fn feed_forward(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let h = self.linear(&format!("{name}.linear1"), x)?.gelu_erf()?;
        self.linear(&format!("{name}.linear2"), &h)
    }

    fn layer_scale(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        Ok(x.broadcast_mul(self.w(&format!("{name}.scale"))?)?)
    }

    fn layer_norm(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let w = self.w(&format!("{name}.weight"))?;
        let b = self.w(&format!("{name}.bias"))?;
        Ok(candle_nn::ops::layer_norm(&x.contiguous()?, w, b, EPS as f32)?)
    }

    fn linear(&self, name: &str, x: &Tensor) -> Result<Tensor> {
        let w = self.w(&format!("{name}.weight"))?;
        let b = self.w(&format!("{name}.bias"))?;
        Ok(x.broadcast_matmul(&w.t()?)?.broadcast_add(b)?)
    }

    /// `nn.MultiheadAttention` (batch first, no masks): `q` [B, Tq, C]
    /// attends to `k` [B, Tk, C], a slice of queries at a time.
    fn attention(&self, name: &str, q: &Tensor, k: &Tensor) -> Result<Tensor> {
        let w = self.w(&format!("{name}.in_proj_weight"))?;
        let bias = self.w(&format!("{name}.in_proj_bias"))?;
        let (b, tq, c) = q.dims3()?;
        let tk = k.dim(1)?;
        let d = c / HEADS;
        let project = |x: &Tensor, part: usize, len: usize| -> Result<Tensor> {
            let w = w.narrow(0, part * c, c)?;
            let bias = bias.narrow(0, part * c, c)?;
            let y = x.broadcast_matmul(&w.t()?)?.broadcast_add(&bias)?;
            Ok(y.reshape((b, len, HEADS, d))?.transpose(1, 2)?.contiguous()?)
        };
        let qh = (project(q, 0, tq)? * (1.0 / (d as f64).sqrt()))?;
        let kh = project(k, 1, tk)?.transpose(2, 3)?.contiguous()?;
        let vh = project(k, 2, tk)?;
        let mut out = Vec::new();
        for start in (0..tq).step_by(ATTENTION_SLICE) {
            let len = ATTENTION_SLICE.min(tq - start);
            let scores = qh.narrow(2, start, len)?.contiguous()?.matmul(&kh)?;
            let weights = candle_nn::ops::softmax_last_dim(&scores)?;
            out.push(weights.matmul(&vh)?);
        }
        let out = Tensor::cat(&out, 2)?.transpose(1, 2)?.reshape((b, tq, c))?;
        self.linear(&format!("{name}.out_proj"), &out)
    }
}

/// `F.glu` over the last axis.
fn glu_last(x: &Tensor) -> Result<Tensor> {
    let half = x.dim(D::Minus1)? / 2;
    let a = x.narrow(D::Minus1, 0, half)?;
    let b = x.narrow(D::Minus1, half, half)?;
    Ok((a * candle_nn::ops::sigmoid(&b)?)?)
}

/// The rows of `padded` [A, W, C] (contiguous, flattened to [A * W, C])
/// starting at each of `offsets`, `out` * W of them (zero rows added at the
/// end where a tap runs past it): the taps of a convolution over the
/// padded grid, read in place. Returns them and W.
fn shifted(padded: &Tensor, offsets: &[usize], out: usize) -> Result<(Vec<Tensor>, usize)> {
    let (a, w, c) = padded.dims3()?;
    let most = offsets.iter().copied().max().unwrap_or(0);
    let flat = padded.contiguous()?.reshape((a * w, c))?.pad_with_zeros(0, 0, most)?;
    let rows =
        offsets.iter().map(|&o| flat.narrow(0, o, out * w)).collect::<candle_core::Result<_>>()?;
    Ok((rows, w))
}

/// Output rows over a flattened [A, W] grid, as [A, kept, C] (the first
/// `kept` of each W).
fn unflatten(y: &Tensor, a: usize, w: usize, kept: usize) -> Result<Tensor> {
    let c = y.dim(1)?;
    Ok(y.reshape((a, w, c))?.narrow(1, 0, kept)?.contiguous()?)
}

/// Mean and (unbiased) standard deviation over all but the first axis,
/// kept as [B, 1, …].
fn mean_std(x: &Tensor) -> Result<(Tensor, Tensor)> {
    let dims = x.dims().to_vec();
    let n: usize = dims[1..].iter().product();
    let flat = x.reshape((dims[0], n))?;
    let mean = flat.mean_keepdim(1)?;
    let var = (flat.broadcast_sub(&mean)?.sqr()?.sum_keepdim(1)? / (n - 1) as f64)?;
    let mut shape = vec![dims[0]];
    shape.extend(std::iter::repeat_n(1, dims.len() - 1));
    Ok((mean.reshape(shape.clone())?, var.sqrt()?.reshape(shape)?))
}

/// `create_sin_embedding` (no shift) as [1, T, C].
fn sin_embedding(length: usize, dim: usize, device: &Device) -> Result<Tensor> {
    let half = dim / 2;
    let mut data = vec![0f32; length * dim];
    for t in 0..length {
        for i in 0..half {
            let phase = t as f64 / MAX_PERIOD.powf(i as f64 / (half - 1) as f64);
            data[t * dim + i] = phase.cos() as f32;
            data[t * dim + half + i] = phase.sin() as f32;
        }
    }
    Ok(Tensor::from_vec(data, (1, length, dim), device)?)
}

/// `create_2d_sin_embedding` for [C, F, T], laid out as the tokens are:
/// [1, T * F, C].
fn sin_embedding_2d(dim: usize, height: usize, width: usize, device: &Device) -> Result<Tensor> {
    let half = dim / 2;
    let mut data = vec![0f32; width * height * dim];
    for w in 0..width {
        for h in 0..height {
            let token = &mut data[(w * height + h) * dim..][..dim];
            for (j, pair) in (0..half).step_by(2).enumerate() {
                let div = (-(2.0 * j as f64) * MAX_PERIOD.ln() / half as f64).exp();
                token[pair] = (w as f64 * div).sin() as f32;
                token[pair + 1] = (w as f64 * div).cos() as f32;
                token[half + pair] = (h as f64 * div).sin() as f32;
                token[half + pair + 1] = (h as f64 * div).cos() as f32;
            }
        }
    }
    Ok(Tensor::from_vec(data, (1, width * height, dim), device)?)
}
