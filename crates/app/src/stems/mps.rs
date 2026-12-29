//! The htdemucs network on a Mac's GPU as one Metal Performance Shaders
//! graph: built once, for the one segment shape it is always given, then
//! compiled, fused and run by Apple's own kernels (as PyTorch does on a
//! Mac). The same network as [`super::demucs`] (written after Demucs's
//! PyTorch code, MIT), laid out as PyTorch lays it out ([N, C, H, W]), on
//! Meta's weights as they come.

use std::collections::HashMap;
use std::path::Path;
use std::ptr::NonNull;

use anyhow::{Context, Result, bail};
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber};
use objc2_metal::{MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice};
use objc2_metal_performance_shaders::{MPSDataType, MPSShape};
use objc2_metal_performance_shaders_graph::{
    MPSGraph, MPSGraphConvolution2DOpDescriptor, MPSGraphDevice, MPSGraphPaddingMode,
    MPSGraphPaddingStyle, MPSGraphTensor, MPSGraphTensorData, MPSGraphTensorNamedDataLayout,
};

type T = Retained<MPSGraphTensor>;

const KERNEL: usize = 8;
const STRIDE: usize = 4;
const DEPTH: usize = 4;
const HEADS: usize = 8;
const LAYERS: usize = 5;
const EPS: f32 = 1e-5;
const MAX_PERIOD: f64 = 10_000.0;

/// The network, compiled for one segment.
pub struct Mps {
    graph: Retained<MPSGraph>,
    device: Retained<MPSGraphDevice>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    mix: T,
    spec: T,
    spec_out: T,
    wave_out: T,
    mix_shape: Vec<usize>,
    spec_shape: Vec<usize>,
    out_lens: (usize, usize),
}

// The graph is only used by one thread at a time (behind the engine's
// lock); Metal objects may move between threads.
unsafe impl Send for Mps {}
unsafe impl Sync for Mps {}

impl Mps {
    /// Builds the network for Meta's checkpoint at `path` (`sources` stems),
    /// for pieces of `length` samples and spectrograms of `bins` × `frames`.
    pub fn load(
        path: &Path,
        sources: usize,
        length: usize,
        bins: usize,
        frames: usize,
    ) -> Result<Self> {
        let tensors = candle_core::pickle::read_all_with_key(path, Some("state"))
            .with_context(|| format!("reading {}", path.display()))?;
        let mut weights = HashMap::new();
        for (name, tensor) in tensors {
            let dims = tensor.dims().to_vec();
            let data = tensor.to_dtype(candle_core::DType::F32)?.flatten_all()?.to_vec1::<f32>()?;
            weights.insert(name, (dims, data));
        }
        let metal = MTLCreateSystemDefaultDevice().context(crate::lang::tr("no Metal GPU"))?;
        let queue = metal.newCommandQueue().context("no Metal command queue")?;
        let device = unsafe { MPSGraphDevice::deviceWithMTLDevice(&metal) };
        let graph = unsafe { MPSGraph::new() };
        let b = Builder { g: &graph, weights: &weights };
        let mix_shape = vec![1, 2, length];
        let spec_shape = vec![1, 4, bins, frames];
        let mix = b.placeholder(&mix_shape);
        let spec = b.placeholder(&spec_shape);
        let (spec_out, wave_out) = b.network(&mix, &spec, sources, length, bins, frames)?;
        Ok(Self {
            out_lens: (sources * 4 * bins * frames, sources * 2 * length),
            graph,
            device,
            queue,
            mix,
            spec,
            spec_out,
            wave_out,
            mix_shape,
            spec_shape,
        })
    }

    /// One segment: `mix` [1, 2, L] and `spec` [1, 4, F, T], flat, give each
    /// stem's spectrogram [1, S, 4, F, T] and waveform [1, S, 2, L], flat.
    pub fn forward(&self, mix: &[f32], spec: &[f32]) -> Result<(Vec<f32>, Vec<f32>)> {
        // Metal hands its per-run buffers back autoreleased; on a thread of
        // ours nothing would free them, and every segment would keep its
        // results (tens of MB) until the app runs out of memory.
        objc2::rc::autoreleasepool(|_| self.forward_once(mix, spec))
    }

    fn forward_once(&self, mix: &[f32], spec: &[f32]) -> Result<(Vec<f32>, Vec<f32>)> {
        if mix.len() != self.mix_shape.iter().product::<usize>()
            || spec.len() != self.spec_shape.iter().product::<usize>()
        {
            bail!("a piece of the wrong size");
        }
        let feed = |data: &[f32], dims: &[usize]| unsafe {
            let bytes = NSData::with_bytes(bytemuck_f32(data));
            MPSGraphTensorData::initWithDevice_data_shape_dataType(
                MPSGraphTensorData::alloc(),
                &self.device,
                &bytes,
                &shape(dims),
                MPSDataType::Float32,
            )
        };
        let mix_data = feed(mix, &self.mix_shape);
        let spec_data = feed(spec, &self.spec_shape);
        let feeds =
            NSDictionary::from_slices(&[&*self.mix, &*self.spec], &[&*mix_data, &*spec_data]);
        let targets = NSArray::from_slice(&[&*self.spec_out, &*self.wave_out]);
        let results = unsafe {
            self.graph.runWithMTLCommandQueue_feeds_targetTensors_targetOperations(
                &self.queue,
                &feeds,
                &targets,
                None,
            )
        };
        let read = |tensor: &MPSGraphTensor, len: usize| -> Result<Vec<f32>> {
            let data = results.objectForKey(tensor).context("the graph gave no result")?;
            let mut out = vec![0f32; len];
            unsafe {
                let array = data.mpsndarray();
                array.readBytes_strideBytes(
                    NonNull::new(out.as_mut_ptr().cast()).context("a buffer")?,
                    std::ptr::null_mut(),
                );
            }
            Ok(out)
        };
        Ok((read(&self.spec_out, self.out_lens.0)?, read(&self.wave_out, self.out_lens.1)?))
    }
}

fn bytemuck_f32(data: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding and any byte pattern is a valid u8.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data)) }
}

fn shape(dims: &[usize]) -> Retained<MPSShape> {
    let numbers: Vec<Retained<NSNumber>> =
        dims.iter().map(|&d| NSNumber::numberWithUnsignedLong(d as _)).collect();
    NSArray::from_retained_slice(&numbers)
}

fn axes(list: &[isize]) -> Retained<NSArray<NSNumber>> {
    let numbers: Vec<Retained<NSNumber>> =
        list.iter().map(|&d| NSNumber::numberWithLong(d as _)).collect();
    NSArray::from_retained_slice(&numbers)
}

/// Builds the graph: the network's layers as graph operations.
struct Builder<'a> {
    g: &'a MPSGraph,
    weights: &'a HashMap<String, (Vec<usize>, Vec<f32>)>,
}

impl Builder<'_> {
    fn placeholder(&self, dims: &[usize]) -> T {
        unsafe {
            self.g.placeholderWithShape_dataType_name(
                Some(&shape(dims)),
                MPSDataType::Float32,
                None,
            )
        }
    }

    fn data(&self, data: &[f32], dims: &[usize]) -> T {
        let bytes = NSData::with_bytes(bytemuck_f32(data));
        unsafe {
            self.g.constantWithData_shape_dataType(&bytes, &shape(dims), MPSDataType::Float32)
        }
    }

    fn raw(&self, name: &str) -> Result<&(Vec<usize>, Vec<f32>)> {
        self.weights.get(name).with_context(|| format!("the network has no {name}"))
    }

    /// A weight as a constant, in the shape `dims` (its own if empty).
    fn w(&self, name: &str, dims: &[usize]) -> Result<T> {
        let (own, data) = self.raw(name)?;
        let dims = if dims.is_empty() { own.as_slice() } else { dims };
        if dims.iter().product::<usize>() != data.len() {
            bail!("{name} is not the size expected");
        }
        Ok(self.data(data, dims))
    }

    fn scalar(&self, value: f64) -> T {
        unsafe { self.g.constantWithScalar_dataType(value, MPSDataType::Float32) }
    }

    fn add(&self, a: &T, b: &T) -> T {
        unsafe { self.g.additionWithPrimaryTensor_secondaryTensor_name(a, b, None) }
    }

    fn sub(&self, a: &T, b: &T) -> T {
        unsafe { self.g.subtractionWithPrimaryTensor_secondaryTensor_name(a, b, None) }
    }

    fn mul(&self, a: &T, b: &T) -> T {
        unsafe { self.g.multiplicationWithPrimaryTensor_secondaryTensor_name(a, b, None) }
    }

    fn div(&self, a: &T, b: &T) -> T {
        unsafe { self.g.divisionWithPrimaryTensor_secondaryTensor_name(a, b, None) }
    }

    fn sqrt(&self, a: &T) -> T {
        unsafe { self.g.squareRootWithTensor_name(a, None) }
    }

    fn sigmoid(&self, a: &T) -> T {
        unsafe { self.g.sigmoidWithTensor_name(a, None) }
    }

    /// GELU, exactly: x · Φ(x) = x / 2 · (1 + erf(x / √2)).
    fn gelu(&self, x: &T) -> T {
        let scaled = self.mul(x, &self.scalar(std::f64::consts::FRAC_1_SQRT_2));
        let erf = unsafe { self.g.erfWithTensor_name(&scaled, None) };
        let one_plus = self.add(&erf, &self.scalar(1.0));
        self.mul(&self.mul(x, &one_plus), &self.scalar(0.5))
    }

    fn reshape(&self, a: &T, dims: &[usize]) -> T {
        unsafe { self.g.reshapeTensor_withShape_name(a, &shape(dims), None) }
    }

    fn swap(&self, a: &T, d1: usize, d2: usize) -> T {
        unsafe { self.g.transposeTensor_dimension_withDimension_name(a, d1 as _, d2 as _, None) }
    }

    fn slice(&self, a: &T, dim: usize, start: usize, len: usize) -> T {
        unsafe {
            self.g.sliceTensor_dimension_start_length_name(a, dim as _, start as _, len as _, None)
        }
    }

    /// Zeros added on axis `dim`: `left` before, `right` after (rank 3).
    fn pad3(&self, a: &T, dim: usize, left: usize, right: usize) -> T {
        let mut l = vec![0; 3];
        let mut r = vec![0; 3];
        l[dim] = left;
        r[dim] = right;
        unsafe {
            self.g.padTensor_withPaddingMode_leftPadding_rightPadding_constantValue_name(
                a,
                MPSGraphPaddingMode::Constant,
                &shape(&l),
                &shape(&r),
                0.0,
                None,
            )
        }
    }

    fn matmul(&self, a: &T, b: &T) -> T {
        unsafe { self.g.matrixMultiplicationWithPrimaryTensor_secondaryTensor_name(a, b, None) }
    }

    fn mean(&self, a: &T, over: &[isize]) -> T {
        unsafe { self.g.meanOfTensor_axes_name(a, &axes(over), None) }
    }

    /// Normalised over `over` (biased variance, as PyTorch's norms), then
    /// scaled by `gamma` and shifted by `beta`.
    fn norm(&self, a: &T, over: &[isize], gamma: &T, beta: &T) -> T {
        let mean = self.mean(a, over);
        let var =
            unsafe { self.g.varianceOfTensor_meanTensor_axes_name(a, &mean, &axes(over), None) };
        unsafe {
            self.g.normalizationWithTensor_meanTensor_varianceTensor_gammaTensor_betaTensor_epsilon_name(
                a,
                &mean,
                &var,
                Some(gamma),
                Some(beta),
                EPS,
                None,
            )
        }
    }

    /// A 2D convolution of [N, C, H, W] (PyTorch's cross-correlation).
    #[allow(clippy::too_many_arguments)]
    fn conv(
        &self,
        x: &T,
        w: &T,
        bias: &T,
        stride: (usize, usize),
        dilation: (usize, usize),
        pad_h: usize,
        pad_w: usize,
    ) -> Result<T> {
        let d = unsafe {
            MPSGraphConvolution2DOpDescriptor::descriptorWithStrideInX_strideInY_dilationRateInX_dilationRateInY_groups_paddingLeft_paddingRight_paddingTop_paddingBottom_paddingStyle_dataLayout_weightsLayout(
                stride.1,
                stride.0,
                dilation.1,
                dilation.0,
                1,
                pad_w,
                pad_w,
                pad_h,
                pad_h,
                MPSGraphPaddingStyle::Explicit,
                MPSGraphTensorNamedDataLayout::NCHW,
                MPSGraphTensorNamedDataLayout::OIHW,
            )
        }
        .context("a convolution")?;
        let y = unsafe {
            self.g.convolution2DWithSourceTensor_weightsTensor_descriptor_name(x, w, &d, None)
        };
        Ok(self.add(&y, bias))
    }

    /// A transposed 2D convolution (PyTorch's), into `out` [N, C, H, W].
    fn conv_transposed(
        &self,
        x: &T,
        w: &T,
        bias: &T,
        stride: (usize, usize),
        out: &[usize],
    ) -> Result<T> {
        let d = unsafe {
            MPSGraphConvolution2DOpDescriptor::descriptorWithStrideInX_strideInY_dilationRateInX_dilationRateInY_groups_paddingLeft_paddingRight_paddingTop_paddingBottom_paddingStyle_dataLayout_weightsLayout(
                stride.1,
                stride.0,
                1,
                1,
                1,
                0,
                0,
                0,
                0,
                MPSGraphPaddingStyle::Explicit,
                MPSGraphTensorNamedDataLayout::NCHW,
                MPSGraphTensorNamedDataLayout::OIHW,
            )
        }
        .context("a transposed convolution")?;
        let y = unsafe {
            self.g.convolutionTranspose2DWithSourceTensor_weightsTensor_outputShape_descriptor_name(
                x,
                w,
                &shape(out),
                &d,
                None,
            )
        };
        Ok(self.add(&y, bias))
    }

    /// A bias of `channels` as [1, C, 1, 1].
    fn bias4(&self, name: &str, channels: usize) -> Result<T> {
        self.w(name, &[1, channels, 1, 1])
    }

    /// GLU over the channels of [N, 2C, H, W].
    fn glu(&self, x: &T, channels: usize) -> T {
        let a = self.slice(x, 1, 0, channels);
        let b = self.slice(x, 1, channels, channels);
        self.mul(&a, &self.sigmoid(&b))
    }

    /// The weight of convolution `name` as [O, I, kh, kw]; 1D ones as a row.
    fn conv_w(&self, name: &str) -> Result<(T, usize, usize)> {
        let (dims, _) = self.raw(&format!("{name}.weight"))?;
        let four = match dims.as_slice() {
            [o, i, k] => vec![*o, *i, 1, *k],
            [o, i, h, w] => vec![*o, *i, *h, *w],
            _ => bail!("{name}: not a convolution"),
        };
        Ok((self.w(&format!("{name}.weight"), &four)?, four[0], four[1]))
    }

    /// `HEncLayer` on [1, C, H, W]: the strided convolution along H
    /// (frequencies) or W (the time branch), residual branches along W, a
    /// 1×1 rewrite and GLU.
    fn encode(&self, name: &str, x: &T, time: bool) -> Result<(T, usize)> {
        let (w, out, _) = self.conv_w(&format!("{name}.conv"))?;
        let bias = self.bias4(&format!("{name}.conv.bias"), out)?;
        let y = if time {
            self.conv(x, &w, &bias, (1, STRIDE), (1, 1), 0, KERNEL / 4)?
        } else {
            self.conv(x, &w, &bias, (STRIDE, 1), (1, 1), KERNEL / 4, 0)?
        };
        let y = self.gelu(&y);
        let y = self.dconv(&format!("{name}.dconv"), &y, out)?;
        let (w, two, _) = self.conv_w(&format!("{name}.rewrite"))?;
        let bias = self.bias4(&format!("{name}.rewrite.bias"), two)?;
        let z = self.conv(&y, &w, &bias, (1, 1), (1, 1), 0, 0)?;
        Ok((self.glu(&z, out), out))
    }

    /// `HDecLayer` on [1, C, H, W], back up by the stride along H or W; the
    /// time branch cut to `length`, the frequencies by the padding.
    fn decode(
        &self,
        name: &str,
        x: &T,
        skip: &T,
        dims: [usize; 4],
        length: Option<usize>,
        last: bool,
    ) -> Result<(T, [usize; 4])> {
        let [n, c, h, w_] = dims;
        let x = self.add(x, skip);
        let (w, two, _) = self.conv_w(&format!("{name}.rewrite"))?;
        let bias = self.bias4(&format!("{name}.rewrite.bias"), two)?;
        let y = match length {
            Some(_) => self.conv(&x, &w, &bias, (1, 1), (1, 1), 0, 1)?,
            None => self.conv(&x, &w, &bias, (1, 1), (1, 1), 1, 1)?,
        };
        let y = self.glu(&y, c);
        let y = self.dconv(&format!("{name}.dconv"), &y, c)?;
        // [Cin, Cout, K(, 1)]: the forward convolution's [O, I, kh, kw].
        let (wdims, _) = self.raw(&format!("{name}.conv_tr.weight"))?;
        let co = wdims[1];
        let four = if length.is_some() { [c, co, 1, KERNEL] } else { [c, co, KERNEL, 1] };
        let wt = self.w(&format!("{name}.conv_tr.weight"), &four)?;
        let bias = self.bias4(&format!("{name}.conv_tr.bias"), co)?;
        let pad = KERNEL / 4;
        let (z, dims) = match length {
            Some(length) => {
                let full = (w_ - 1) * STRIDE + KERNEL;
                let z = self.conv_transposed(&y, &wt, &bias, (1, STRIDE), &[n, co, h, full])?;
                (self.slice(&z, 3, pad, length), [n, co, h, length])
            }
            None => {
                let full = (h - 1) * STRIDE + KERNEL;
                let z = self.conv_transposed(&y, &wt, &bias, (STRIDE, 1), &[n, co, full, w_])?;
                (self.slice(&z, 2, pad, full - 2 * pad), [n, co, full - 2 * pad, w_])
            }
        };
        Ok((if last { z } else { self.gelu(&z) }, dims))
    }

    /// `DConv` on [1, C, H, W]: residual branches of dilated convolutions
    /// along W, each H row on its own (its norms over that row's C and W).
    fn dconv(&self, name: &str, x: &T, channels: usize) -> Result<T> {
        let mut x = x.clone();
        for d in 0..2 {
            let layer = format!("{name}.layers.{d}");
            let dilation = 1 << d;
            let (w, hidden, _) = self.conv_w(&format!("{layer}.0"))?;
            let bias = self.bias4(&format!("{layer}.0.bias"), hidden)?;
            let y = self.conv(&x, &w, &bias, (1, 1), (1, dilation), 0, dilation)?;
            let g = self.bias4(&format!("{layer}.1.weight"), hidden)?;
            let b = self.bias4(&format!("{layer}.1.bias"), hidden)?;
            let y = self.gelu(&self.norm(&y, &[1, 3], &g, &b));
            let (w, two, _) = self.conv_w(&format!("{layer}.3"))?;
            let bias = self.bias4(&format!("{layer}.3.bias"), two)?;
            let y = self.conv(&y, &w, &bias, (1, 1), (1, 1), 0, 0)?;
            let g = self.bias4(&format!("{layer}.4.weight"), two)?;
            let b = self.bias4(&format!("{layer}.4.bias"), two)?;
            let y = self.glu(&self.norm(&y, &[1, 3], &g, &b), channels);
            let scale = self.bias4(&format!("{layer}.6.scale"), channels)?;
            x = self.add(&x, &self.mul(&y, &scale));
        }
        Ok(x)
    }

    /// `nn.Linear` on [1, T, C]: the weight transposed once, as a constant.
    fn linear(&self, name: &str, x: &T) -> Result<T> {
        let (dims, data) = self.raw(&format!("{name}.weight"))?;
        let (out, inp) = (dims[0], dims[1]);
        let wt = self.data(&transposed(data, out, inp), &[inp, out]);
        let b = self.w(&format!("{name}.bias"), &[1, 1, out])?;
        Ok(self.add(&self.matmul(x, &wt), &b))
    }

    fn layer_norm(&self, name: &str, x: &T, c: usize) -> Result<T> {
        let g = self.w(&format!("{name}.weight"), &[1, 1, c])?;
        let b = self.w(&format!("{name}.bias"), &[1, 1, c])?;
        Ok(self.norm(x, &[2], &g, &b))
    }

    /// `MyGroupNorm` (one group) on [1, T, C]: over all tokens and channels.
    fn token_norm(&self, name: &str, x: &T, c: usize) -> Result<T> {
        let g = self.w(&format!("{name}.weight"), &[1, 1, c])?;
        let b = self.w(&format!("{name}.bias"), &[1, 1, c])?;
        Ok(self.norm(x, &[1, 2], &g, &b))
    }

    /// `nn.MultiheadAttention` (batch first, no masks): `q` [1, Tq, C]
    /// attends to `k` [1, Tk, C].
    fn attention(&self, name: &str, q: &T, k: &T, tq: usize, tk: usize, c: usize) -> Result<T> {
        let (_, w) = self.raw(&format!("{name}.in_proj_weight"))?;
        let (_, bias) = self.raw(&format!("{name}.in_proj_bias"))?;
        let d = c / HEADS;
        let project = |x: &T, part: usize, len: usize| -> T {
            let w = &w[part * c * c..(part + 1) * c * c];
            let wt = self.data(&transposed(w, c, c), &[c, c]);
            let b = self.data(&bias[part * c..(part + 1) * c], &[1, 1, c]);
            let y = self.add(&self.matmul(x, &wt), &b);
            self.swap(&self.reshape(&y, &[1, len, HEADS, d]), 1, 2)
        };
        let qh = self.mul(&project(q, 0, tq), &self.scalar(1.0 / (d as f64).sqrt()));
        let kh = self.swap(&project(k, 1, tk), 2, 3);
        let vh = project(k, 2, tk);
        let scores = self.matmul(&qh, &kh);
        let weights = unsafe { self.g.softMaxWithTensor_axis_name(&scores, 3, None) };
        let out = self.matmul(&weights, &vh);
        let out = self.reshape(&self.swap(&out, 1, 2), &[1, tq, c]);
        self.linear(&format!("{name}.out_proj"), &out)
    }

    fn self_layer(&self, name: &str, x: &T, t: usize, c: usize) -> Result<T> {
        let q = self.layer_norm(&format!("{name}.norm1"), x, c)?;
        let a = self.attention(&format!("{name}.self_attn"), &q, &q, t, t, c)?;
        let x = self.add(x, &self.mul(&a, &self.w(&format!("{name}.gamma_1.scale"), &[1, 1, c])?));
        let h = self.layer_norm(&format!("{name}.norm2"), &x, c)?;
        let h = self.linear(
            &format!("{name}.linear2"),
            &self.gelu(&self.linear(&format!("{name}.linear1"), &h)?),
        )?;
        let x = self.add(&x, &self.mul(&h, &self.w(&format!("{name}.gamma_2.scale"), &[1, 1, c])?));
        self.token_norm(&format!("{name}.norm_out"), &x, c)
    }

    #[allow(clippy::too_many_arguments)]
    fn cross_layer(&self, name: &str, q: &T, k: &T, tq: usize, tk: usize, c: usize) -> Result<T> {
        let nq = self.layer_norm(&format!("{name}.norm1"), q, c)?;
        let nk = self.layer_norm(&format!("{name}.norm2"), k, c)?;
        let a = self.attention(&format!("{name}.cross_attn"), &nq, &nk, tq, tk, c)?;
        let x = self.add(q, &self.mul(&a, &self.w(&format!("{name}.gamma_1.scale"), &[1, 1, c])?));
        let h = self.layer_norm(&format!("{name}.norm3"), &x, c)?;
        let h = self.linear(
            &format!("{name}.linear2"),
            &self.gelu(&self.linear(&format!("{name}.linear1"), &h)?),
        )?;
        let x = self.add(&x, &self.mul(&h, &self.w(&format!("{name}.gamma_2.scale"), &[1, 1, c])?));
        self.token_norm(&format!("{name}.norm_out"), &x, c)
    }

    /// The whole network, from the placeholders to its two outputs.
    fn network(
        &self,
        mix: &T,
        spec: &T,
        sources: usize,
        length: usize,
        bins: usize,
        frames: usize,
    ) -> Result<(T, T)> {
        // At the piece's level: mean and unbiased standard deviation.
        let unbiased = |x: &T, over: &[isize], n: usize| -> (T, T) {
            let mean = self.mean(x, over);
            let var = unsafe {
                self.g.varianceOfTensor_meanTensor_axes_name(x, &mean, &axes(over), None)
            };
            let std = self.sqrt(&self.mul(&var, &self.scalar(n as f64 / (n - 1) as f64)));
            (mean, std)
        };
        let (mean, std) = unbiased(spec, &[1, 2, 3], 4 * bins * frames);
        let mut x = self.div(&self.sub(spec, &mean), &self.add(&std, &self.scalar(f64::from(EPS))));
        let (mean_t, std_t) = unbiased(mix, &[1, 2], 2 * length);
        let xt = self.div(&self.sub(mix, &mean_t), &self.add(&std_t, &self.scalar(f64::from(EPS))));
        let mut xt = self.reshape(&xt, &[1, 2, 1, length]);

        let mut dims = [1, 4, bins, frames];
        let mut dims_t = [1, 2, 1, length];
        // Each encoder's output, for its decoder; the time branch's with
        // its length before the encoder, which its decoder cuts back to.
        let mut saved: Vec<T> = Vec::new();
        let mut saved_t: Vec<(T, usize)> = Vec::new();
        for i in 0..DEPTH {
            // The time branch padded to a multiple of the stride.
            let len = dims_t[3];
            let padded = len.div_ceil(STRIDE) * STRIDE;
            let input = if padded == len {
                xt.clone()
            } else {
                let x3 = self.reshape(&xt, &[dims_t[1], 1, len]);
                self.reshape(&self.pad3(&x3, 2, 0, padded - len), &[1, dims_t[1], 1, padded])
            };
            let (y, c) = self.encode(&format!("tencoder.{i}"), &input, true)?;
            xt = y;
            dims_t = [1, c, 1, padded / STRIDE];
            saved_t.push((xt.clone(), len));

            let (y, c) = self.encode(&format!("encoder.{i}"), &x, false)?;
            x = y;
            dims = [1, c, dims[2] / STRIDE, frames];
            if i == 0 {
                // Where in the spectrum: a learnt embedding per bin (× 10 × 0.2).
                let (edims, data) = self.raw("freq_emb.embedding.weight")?;
                let cols = edims[1];
                let mut emb = vec![0f32; cols * dims[2]];
                for f in 0..dims[2].min(edims[0]) {
                    for ch in 0..cols {
                        emb[ch * dims[2] + f] = data[f * cols + ch] * 2.0;
                    }
                }
                x = self.add(&x, &self.data(&emb, &[1, cols, dims[2], 1]));
            }
            saved.push(x.clone());
        }

        // The transformer, with its channels widened for it when the model does.
        let (c, f, t1) = (dims[1], dims[2], dims[3]);
        let t2 = dims_t[3];
        let bottom = self.weights.contains_key("channel_upsampler.weight");
        let mut ct = c;
        if bottom {
            let (w, o, _) = self.conv_w("channel_upsampler")?;
            x =
                self.conv(&x, &w, &self.bias4("channel_upsampler.bias", o)?, (1, 1), (1, 1), 0, 0)?;
            let (w, o, _) = self.conv_w("channel_upsampler_t")?;
            xt = self.conv(
                &xt,
                &w,
                &self.bias4("channel_upsampler_t.bias", o)?,
                (1, 1),
                (1, 1),
                0,
                0,
            )?;
            ct = o;
        }
        let tokens = self.reshape(&self.swap(&x, 1, 3), &[1, t1 * f, ct]);
        let tokens_t = self.swap(&self.reshape(&xt, &[1, ct, t2]), 1, 2);
        let pos = self.data(&sin_embedding_2d(ct, f, t1), &[1, t1 * f, ct]);
        let mut tx = self.add(&self.layer_norm("crosstransformer.norm_in", &tokens, ct)?, &pos);
        let pos = self.data(&sin_embedding(t2, ct), &[1, t2, ct]);
        let mut txt =
            self.add(&self.layer_norm("crosstransformer.norm_in_t", &tokens_t, ct)?, &pos);
        let n1 = t1 * f;
        for i in 0..LAYERS {
            let (l, lt) =
                (format!("crosstransformer.layers.{i}"), format!("crosstransformer.layers_t.{i}"));
            if i % 2 == 0 {
                tx = self.self_layer(&l, &tx, n1, ct)?;
                txt = self.self_layer(&lt, &txt, t2, ct)?;
            } else {
                let old = tx.clone();
                tx = self.cross_layer(&l, &tx, &txt, n1, t2, ct)?;
                txt = self.cross_layer(&lt, &txt, &old, t2, n1, ct)?;
            }
        }
        x = self.swap(&self.reshape(&tx, &[1, t1, f, ct]), 1, 3);
        xt = self.reshape(&self.swap(&txt, 1, 2), &[1, ct, 1, t2]);
        if bottom {
            let (w, o, _) = self.conv_w("channel_downsampler")?;
            x = self.conv(
                &x,
                &w,
                &self.bias4("channel_downsampler.bias", o)?,
                (1, 1),
                (1, 1),
                0,
                0,
            )?;
            let (w, o, _) = self.conv_w("channel_downsampler_t")?;
            xt = self.conv(
                &xt,
                &w,
                &self.bias4("channel_downsampler_t.bias", o)?,
                (1, 1),
                (1, 1),
                0,
                0,
            )?;
        }

        for i in 0..DEPTH {
            let last = i == DEPTH - 1;
            let skip = saved.pop().context("skips")?;
            let (y, d) = self.decode(&format!("decoder.{i}"), &x, &skip, dims, None, last)?;
            x = y;
            dims = d;
            let (skip, len) = saved_t.pop().context("skips")?;
            let (y, d) =
                self.decode(&format!("tdecoder.{i}"), &xt, &skip, dims_t, Some(len), last)?;
            xt = y;
            dims_t = d;
        }

        let s = sources;
        let x = self.reshape(&x, &[1, s, 4, bins, frames]);
        let one = |t: &T| self.reshape(t, &[1, 1, 1, 1, 1]);
        let spec_out = self.add(&self.mul(&x, &one(&std)), &one(&mean));
        let xt = self.reshape(&xt, &[1, s, 2, length]);
        let one = |t: &T| self.reshape(t, &[1, 1, 1, 1]);
        let wave_out = self.add(&self.mul(&xt, &one(&std_t)), &one(&mean_t));
        Ok((spec_out, wave_out))
    }
}

/// A [rows, cols] matrix transposed.
fn transposed(data: &[f32], rows: usize, cols: usize) -> Vec<f32> {
    let mut out = vec![0f32; data.len()];
    for r in 0..rows {
        for c in 0..cols {
            out[c * rows + r] = data[r * cols + c];
        }
    }
    out
}

/// `create_sin_embedding` (no shift) as [T, C].
fn sin_embedding(length: usize, dim: usize) -> Vec<f32> {
    let half = dim / 2;
    let mut data = vec![0f32; length * dim];
    for t in 0..length {
        for i in 0..half {
            let phase = t as f64 / MAX_PERIOD.powf(i as f64 / (half - 1) as f64);
            data[t * dim + i] = phase.cos() as f32;
            data[t * dim + half + i] = phase.sin() as f32;
        }
    }
    data
}

/// `create_2d_sin_embedding` for [C, F, T], laid out as the tokens are:
/// [T * F, C].
fn sin_embedding_2d(dim: usize, height: usize, width: usize) -> Vec<f32> {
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
    data
}
