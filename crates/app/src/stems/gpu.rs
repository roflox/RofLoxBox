//! The htdemucs network on any GPU through wgpu (Vulkan, DirectX 12, or
//! Metal for testing): AMD, NVIDIA and Intel alike, with no vendor
//! toolkit. The same network as [`super::demucs`] (written after Demucs's
//! PyTorch code, MIT), on Meta's weights as they come, in compute shaders
//! of our own.
//!
//! Tensors are kept channels last as in [`super::demucs`]: the frequency
//! branch as [F, T, C], the time branch as [T, 1, C] (the same memory as
//! [1, T, C]). Every convolution and linear layer is one tiled matrix
//! product that reads its taps in place, zero outside the input; the rest
//! is norms, a softmax and a few element-wise passes.
//!
//! A forward pass records its dispatches, then sends them as one batch
//! and waits for the result. The device, its kernels and a pool of
//! buffers are shared by every network, one pass at a time.

use crate::lang::Text;
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, anyhow, bail};
use wgpu::util::DeviceExt;

const KERNEL: usize = 8;
const STRIDE: usize = 4;
const DEPTH: usize = 4;
const HEADS: usize = 8;
const LAYERS: usize = 5;
const EPS: f32 = 1e-5;
const MAX_PERIOD: f64 = 10_000.0;
/// Queries attended to at a time, so the score table stays small.
const ATTENTION_SLICE: usize = 672;
/// Elements a norm's workgroup sums: long rows are split into these, then
/// their statistics combined.
const NORM_CHUNK: usize = 4096;
/// Space for every dispatch's parameters in one pass.
const PARAM_BLOCK: u64 = 256;
const MAX_DISPATCHES: u64 = 8192;
/// Steps sent in one command buffer, finished before the next goes.
const STEPS_PER_BATCH: usize = 16;

/// The shared device: whether a GPU fit to run the networks was found.
static CONTEXT: OnceLock<std::result::Result<Arc<Ctx>, Text>> = OnceLock::new();

fn context() -> Result<Arc<Ctx>> {
    CONTEXT.get_or_init(|| Ctx::new().map(Arc::new).map_err(|e| crate::lang::why(&e))).clone().map_err(
        |e| anyhow!(e),
    )
}

/// The GPU the networks run on, by name, once one is found.
pub fn adapter_name() -> Option<String> {
    CONTEXT.get()?.as_ref().ok().map(|c| c.name.clone())
}

/// Waits on a future on this thread (wgpu's are ready at once, or after a
/// device poll).
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(Unpark(std::thread::current())).into();
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        std::thread::park();
    }
}

/// The kernels, by what they do.
#[derive(Clone, Copy)]
enum K {
    Conv,
    Matmul,
    NormPart,
    NormApply,
    Softmax,
    Add,
    ScaleAdd,
    Glu,
    Permute,
    Overlap,
}

const KERNELS: [K; 10] = [
    K::Conv,
    K::Matmul,
    K::NormPart,
    K::NormApply,
    K::Softmax,
    K::Add,
    K::ScaleAdd,
    K::Glu,
    K::Permute,
    K::Overlap,
];

struct Kernel {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

struct Ctx {
    device: wgpu::Device,
    queue: wgpu::Queue,
    name: String,
    kernels: Vec<Kernel>,
    /// One pass at a time: the pool, the parameters and the readback.
    state: Mutex<State>,
}

struct State {
    /// Buffers for tensors; free when only the pool holds one.
    pool: Vec<Arc<wgpu::Buffer>>,
    params: wgpu::Buffer,
    /// Bound where a kernel's input goes unused.
    dummy: Arc<wgpu::Buffer>,
    readback: Option<wgpu::Buffer>,
}

impl Ctx {
    fn new() -> Result<Self> {
        // One graphics API at a time, the system's own first: DirectX 12 on
        // Windows, Vulkan on Linux. Opening another beside the window's own
        // OpenGL makes some drivers (NVIDIA's) blank the window while they
        // switch how they show it. `ROFLOXBOX_STEMS_BACKEND` (vulkan, dx12)
        // picks one.
        let preferred = match std::env::var("ROFLOXBOX_STEMS_BACKEND").as_deref() {
            Ok("vulkan") => vec![wgpu::Backends::VULKAN],
            Ok("dx12") => vec![wgpu::Backends::DX12],
            _ if cfg!(target_os = "windows") => vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN],
            _ if cfg!(target_os = "macos") => vec![wgpu::Backends::METAL],
            _ => vec![wgpu::Backends::VULKAN],
        };
        // A real GPU, a separate one before one built in.
        let rank = |info: &wgpu::AdapterInfo| match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            _ => 2,
        };
        let adapter = preferred
            .into_iter()
            .find_map(|backends| {
                let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                    backends,
                    ..Default::default()
                });
                instance
                    .enumerate_adapters(backends)
                    .into_iter()
                    .filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)
                    .min_by_key(|a| rank(&a.get_info()))
            })
            .context(crate::lang::tr("no GPU (DirectX 12, Vulkan or Metal)"))?;
        let info = adapter.get_info();
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("stems"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .context(crate::lang::tr("opening the GPU"))?;
        // Errors come back from each pass (see `Gpu::forward`), not here.
        device.on_uncaptured_error(Arc::new(|e| eprintln!("stems: GPU error: {e}")));
        let kernels = KERNELS.iter().map(|&k| Kernel::new(&device, k)).collect();
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stems parameters"),
            size: PARAM_BLOCK * MAX_DISPATCHES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dummy = Arc::new(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stems unused"),
            size: 256,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }));
        let name = format!("{} ({:?})", info.name, info.backend);
        Ok(Self {
            device,
            queue,
            name,
            kernels,
            state: Mutex::new(State { pool: Vec::new(), params, dummy, readback: None }),
        })
    }

    fn upload(&self, data: &[f32]) -> Arc<wgpu::Buffer> {
        let data = if data.is_empty() { &[0.0][..] } else { data };
        Arc::new(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytes(data),
            usage: wgpu::BufferUsages::STORAGE,
        }))
    }
}

impl Kernel {
    fn new(device: &wgpu::Device, k: K) -> Self {
        let source = shader(k);
        let desc = wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        };
        let module = device.create_shader_module(desc);
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        Self { pipeline, layout }
    }
}

fn bytes(data: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding and any byte pattern is a valid u8.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data)) }
}

/// A tensor on the GPU, [L, R, C], in a buffer of its own from the pool.
#[derive(Clone)]
struct T {
    buf: Arc<wgpu::Buffer>,
    l: usize,
    r: usize,
    c: usize,
}

impl T {
    fn len(&self) -> usize {
        self.l * self.r * self.c
    }

    fn reshape(&self, l: usize, r: usize, c: usize) -> T {
        debug_assert_eq!(l * r * c, self.len());
        T { buf: self.buf.clone(), l, r, c }
    }
}

/// A convolution's (or linear layer's) weights on the GPU: [tap][Cin][Cout].
struct Conv {
    w: Arc<wgpu::Buffer>,
    bias: Option<Arc<wgpu::Buffer>>,
    cin: usize,
    cout: usize,
    taps: usize,
}

/// A loaded network.
pub struct Gpu {
    ctx: Arc<Ctx>,
    convs: HashMap<String, Conv>,
    vectors: HashMap<String, Arc<wgpu::Buffer>>,
    sources: usize,
    length: usize,
    bins: usize,
    frames: usize,
    bottom: bool,
    /// Channels of the encoders' last layer and of the transformer.
    channels: usize,
    transformer: usize,
    pos: Arc<wgpu::Buffer>,
    pos_t: Arc<wgpu::Buffer>,
    freq_emb: Arc<wgpu::Buffer>,
}

/// One forward pass being recorded.
struct Run<'a> {
    ctx: &'a Ctx,
    state: &'a mut State,
    steps: Vec<(usize, wgpu::BindGroup, [u32; 3])>,
    params: Vec<u8>,
}

impl Run<'_> {
    fn alloc(&mut self, l: usize, r: usize, c: usize) -> T {
        let need = (l * r * c * 4).max(4) as u64;
        let free = self
            .state
            .pool
            .iter()
            .filter(|b| Arc::strong_count(b) == 1 && b.size() >= need && b.size() <= need * 2)
            .min_by_key(|b| b.size())
            .cloned();
        let buf = free.unwrap_or_else(|| {
            let buf = Arc::new(self.ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: need.div_ceil(256) * 256,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.state.pool.push(buf.clone());
            buf
        });
        T { buf, l, r, c }
    }

    fn input(&mut self, data: &[f32], l: usize, r: usize, c: usize) -> T {
        let t = self.alloc(l, r, c);
        self.ctx.queue.write_buffer(&t.buf, 0, bytes(data));
        t
    }

    fn dispatch(&mut self, k: K, words: &[u32], buffers: &[&wgpu::Buffer], groups: [u32; 3]) {
        let offset = self.params.len() as u64;
        let mut block = vec![0u8; PARAM_BLOCK as usize];
        for (i, w) in words.iter().enumerate() {
            block[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        self.params.extend_from_slice(&block);
        let kernel = &self.ctx.kernels[k as usize];
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.state.params,
                offset,
                size: wgpu::BufferSize::new(PARAM_BLOCK),
            }),
        }];
        for (i, b) in buffers.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: i as u32 + 1,
                resource: b.as_entire_binding(),
            });
        }
        let bind = self.ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &kernel.layout,
            entries: &entries,
        });
        self.steps.push((k as usize, bind, groups));
    }

    /// Workgroups of 256 for `total` items, spread over two dimensions.
    fn flat(total: usize) -> [u32; 3] {
        let groups = total.div_ceil(256).max(1);
        let x = groups.min(32_768);
        [x as u32, groups.div_ceil(x) as u32, 1]
    }

    /// A convolution of `x` [L, R, Cin] read in place: output (l, r) sums
    /// each tap's (l * stride + dl - pad_l, r + dr - pad_r), zero outside;
    /// [L_out, R_out, Cout], the bias added and GELU after when asked.
    #[allow(clippy::too_many_arguments)]
    fn conv(
        &mut self,
        x: &T,
        conv: &Conv,
        taps: &[(i32, i32)],
        stride: usize,
        pads: (i32, i32),
        out: (usize, usize),
        gelu: bool,
    ) -> Result<T> {
        if taps.len() != conv.taps || x.c != conv.cin || taps.len() > 9 {
            bail!("a convolution of the wrong shape");
        }
        let y = self.alloc(out.0, out.1, conv.cout);
        let m = out.0 * out.1;
        let mut words = vec![0u32; 36];
        for (i, &(dl, dr)) in taps.iter().enumerate() {
            words[i * 4] = dl as u32;
            words[i * 4 + 1] = dr as u32;
        }
        let flags = u32::from(conv.bias.is_some()) | (u32::from(gelu) << 1);
        words.extend([
            m as u32,
            conv.cout as u32,
            (taps.len() * conv.cin) as u32,
            x.l as u32,
            x.r as u32,
            x.c as u32,
            out.1 as u32,
            stride as u32,
            pads.0 as u32,
            pads.1 as u32,
            flags,
        ]);
        let dummy = self.state.dummy.clone();
        let bias = conv.bias.as_ref().unwrap_or(&dummy);
        let groups = [conv.cout.div_ceil(64) as u32, m.div_ceil(64) as u32, 1];
        self.dispatch(K::Conv, &words, &[&x.buf, &conv.w, bias, &y.buf], groups);
        Ok(y)
    }

    /// A 1×1 convolution (or linear layer) over every row of `x`.
    fn pointwise(&mut self, x: &T, conv: &Conv, gelu: bool) -> Result<T> {
        let rows = x.l * x.r;
        let y = self.conv(&x.reshape(rows, 1, x.c), conv, &[(0, 0)], 1, (0, 0), (rows, 1), gelu)?;
        Ok(y.reshape(x.l, x.r, conv.cout))
    }

    /// Batched C[z] = A[z] · B[z], every operand addressed by its strides:
    /// (offset, batch, row, column) for A [M, K], B [K, N] and C [M, N].
    fn matmul(
        &mut self,
        (a, b, c): (&T, &T, &T),
        (z, m, n, k): (usize, usize, usize, usize),
        strides: [[usize; 4]; 3],
    ) {
        let mut words = vec![m as u32, n as u32, k as u32];
        for s in strides {
            words.extend(s.iter().map(|&v| v as u32));
        }
        let groups = [n.div_ceil(64) as u32, m.div_ceil(64) as u32, z as u32];
        self.dispatch(K::Matmul, &words, &[&a.buf, &b.buf, &c.buf], groups);
    }

    /// Norm over each of `rows` rows of `x` (flat), its channels the last
    /// `channels` of a row's layout: `mode` 0 plain, 1 then GELU, 2 then
    /// GLU over the channels added to `residual`.
    fn norm(
        &mut self,
        x: &T,
        rows: usize,
        (w, b): (&wgpu::Buffer, &wgpu::Buffer),
        mode: u32,
        residual: Option<&T>,
    ) -> T {
        let n = x.len() / rows;
        let chunks = n.div_ceil(NORM_CHUNK);
        let part = self.alloc(rows, chunks, 2);
        let words = [n as u32, NORM_CHUNK as u32, chunks as u32];
        self.dispatch(K::NormPart, &words, &[&x.buf, &part.buf], [chunks as u32, rows as u32, 1]);
        let (out_c, out_n) = if mode == 2 { (x.c / 2, n / 2) } else { (x.c, n) };
        let y = self.alloc(x.l, x.r, out_c);
        let words = [
            n as u32,
            NORM_CHUNK as u32,
            chunks as u32,
            x.c as u32,
            mode,
            EPS.to_bits(),
            out_n as u32,
        ];
        let dummy = self.state.dummy.clone();
        let residual = residual.map_or(&dummy, |r| &r.buf);
        let out_chunks = out_n.div_ceil(NORM_CHUNK) as u32;
        self.dispatch(
            K::NormApply,
            &words,
            &[&x.buf, &part.buf, w, b, residual, &y.buf],
            [out_chunks, rows as u32, 1],
        );
        y
    }

    /// `x` + `y`[(i / q) * p + i % p]: the same size (p = q = all), a
    /// per-channel vector (p = C), or one per row of q (p = C).
    fn add(&mut self, x: &T, y: &wgpu::Buffer, p: usize, q: usize) -> T {
        let out = self.alloc(x.l, x.r, x.c);
        let total = x.len();
        self.dispatch(
            K::Add,
            &[total as u32, p as u32, q as u32],
            &[&x.buf, y, &out.buf],
            Self::flat(total),
        );
        out
    }

    /// `x` + `scale` (per channel) · `y`.
    fn scale_add(&mut self, x: &T, scale: &wgpu::Buffer, y: &T) -> T {
        let out = self.alloc(x.l, x.r, x.c);
        let total = x.len();
        self.dispatch(
            K::ScaleAdd,
            &[total as u32, x.c as u32],
            &[&x.buf, scale, &y.buf, &out.buf],
            Self::flat(total),
        );
        out
    }

    /// GLU over the channels.
    fn glu(&mut self, x: &T) -> T {
        let half = x.c / 2;
        let out = self.alloc(x.l, x.r, half);
        let total = out.len();
        self.dispatch(K::Glu, &[total as u32, half as u32], &[&x.buf, &out.buf], Self::flat(total));
        out
    }

    /// [A, B, C] as [B, A, C].
    fn permute(&mut self, x: &T) -> T {
        let out = self.alloc(x.r, x.l, x.c);
        let total = x.len();
        self.dispatch(
            K::Permute,
            &[total as u32, x.l as u32, x.r as u32, x.c as u32],
            &[&x.buf, &out.buf],
            Self::flat(total),
        );
        out
    }

    fn softmax(&mut self, x: &T, rows: usize) {
        let n = x.len() / rows;
        self.dispatch(K::Softmax, &[n as u32], &[&x.buf], [rows as u32, 1, 1]);
    }
}

impl Gpu {
    /// Builds the network for Meta's checkpoint at `path` (`sources` stems),
    /// for pieces of `length` samples and spectrograms of `bins` × `frames`.
    pub fn load(
        path: &Path,
        sources: usize,
        length: usize,
        bins: usize,
        frames: usize,
    ) -> Result<Self> {
        let ctx = context()?;
        let tensors = candle_core::pickle::read_all_with_key(path, Some("state"))
            .with_context(|| format!("reading {}", path.display()))?;
        let mut raw: HashMap<String, (Vec<usize>, Vec<f32>)> = HashMap::new();
        for (name, tensor) in tensors {
            let dims = tensor.dims().to_vec();
            let data = tensor.to_dtype(candle_core::DType::F32)?.flatten_all()?.to_vec1::<f32>()?;
            raw.insert(name, (dims, data));
        }
        let first = raw.get("encoder.0.conv.weight").map(|w| w.0.clone());
        let last = raw.get("decoder.3.conv_tr.weight").map(|w| w.0.clone());
        if first.as_deref() != Some(&[48, 4, KERNEL, 1])
            || last.as_ref().and_then(|d| d.get(1)) != Some(&(4 * sources))
        {
            bail!("not an htdemucs network for {sources} stems");
        }
        // Each residual branch ends a · sigmoid(b) · scale: the scale goes
        // into the `a` half of the norm before it.
        let scaled: Vec<String> =
            raw.keys().filter_map(|k| k.strip_suffix(".6.scale")).map(str::to_owned).collect();
        for layer in scaled {
            let scale = raw[&format!("{layer}.6.scale")].1.clone();
            for part in ["weight", "bias"] {
                let key = format!("{layer}.4.{part}");
                let (_, w) = raw.get_mut(&key).with_context(|| format!("no {key}"))?;
                for (v, s) in w.iter_mut().zip(&scale) {
                    *v *= s;
                }
            }
        }
        let mut convs = HashMap::new();
        let mut vectors = HashMap::new();
        for (name, (dims, data)) in &raw {
            let Some(layer) = name.strip_suffix(".weight") else {
                if !name.ends_with(".bias") && !name.ends_with("in_proj_weight") {
                    vectors.insert(name.clone(), ctx.upload(data));
                }
                continue;
            };
            let bias = raw.get(&format!("{layer}.bias")).map(|b| b.1.as_slice());
            if layer.ends_with("conv_tr") {
                // [Cin, Cout, K(, 1)] → [Cin][K][Cout]: one product, then
                // an overlap-add.
                let (ci, co, k) = (dims[0], dims[1], dims[2]);
                let mut w = vec![0f32; data.len()];
                for i in 0..ci {
                    for o in 0..co {
                        for t in 0..k {
                            w[(i * k + t) * co + o] = data[(i * co + o) * k + t];
                        }
                    }
                }
                convs.insert(
                    layer.to_owned(),
                    Conv { w: ctx.upload(&w), bias: None, cin: ci, cout: k * co, taps: 1 },
                );
                if let Some(b) = bias {
                    vectors.insert(format!("{layer}.bias"), ctx.upload(b));
                }
            } else if dims.len() >= 2 && (dims.len() >= 3 || layer.contains("linear") || layer.ends_with("out_proj")) {
                // [Cout, Cin, taps…] (a linear layer: one tap) → [tap][Cin][Cout].
                let (co, ci) = (dims[0], dims[1]);
                let taps: usize = dims[2..].iter().product();
                convs.insert(layer.to_owned(), conv_weights(data, bias, co, ci, taps, 1.0, &ctx));
            } else {
                vectors.insert(name.clone(), ctx.upload(data));
                if let Some(b) = bias {
                    vectors.insert(format!("{layer}.bias"), ctx.upload(b));
                }
            }
        }
        // Attention's three projections apart, the queries scaled by
        // 1 / √(head size).
        for (name, (dims, data)) in &raw {
            let Some(layer) = name.strip_suffix(".in_proj_weight") else { continue };
            let c = dims[1];
            let bias = &raw.get(&format!("{layer}.in_proj_bias")).context("a bias")?.1;
            let scale = 1.0 / ((c / HEADS) as f32).sqrt();
            for (part, which) in ["q", "k", "v"].iter().enumerate() {
                let w = &data[part * c * c..(part + 1) * c * c];
                let b = &bias[part * c..(part + 1) * c];
                let s = if part == 0 { scale } else { 1.0 };
                convs.insert(format!("{layer}.{which}"), conv_weights(w, Some(b), c, c, 1, s, &ctx));
            }
        }
        let bottom = raw.contains_key("channel_upsampler.weight");
        let channels = raw.get("encoder.3.conv.weight").context("encoder.3")?.0[0];
        let transformer = if bottom {
            raw.get("channel_upsampler.weight").context("channel_upsampler")?.0[0]
        } else {
            channels
        };
        // The fixed shapes: bins and frames down the encoders.
        let f = bins / STRIDE.pow(DEPTH as u32);
        let mut t2 = length;
        for _ in 0..DEPTH {
            t2 = t2.div_ceil(STRIDE);
        }
        let pos = ctx.upload(&sin_embedding_2d(transformer, f, frames));
        let pos_t = ctx.upload(&sin_embedding(t2, transformer));
        // Where in the spectrum: a learnt embedding per bin (× 10 × 0.2).
        let (edims, emb) = raw.get("freq_emb.embedding.weight").context("freq_emb")?;
        let first_bins = bins / STRIDE;
        let cols = edims[1];
        let mut scaled = vec![0f32; first_bins * cols];
        for (i, v) in scaled.iter_mut().enumerate().take(edims[0].min(first_bins) * cols) {
            *v = emb[i] * 2.0;
        }
        let freq_emb = ctx.upload(&scaled);
        Ok(Self {
            ctx,
            convs,
            vectors,
            sources,
            length,
            bins,
            frames,
            bottom,
            channels,
            transformer,
            pos,
            pos_t,
            freq_emb,
        })
    }

    fn conv(&self, name: &str) -> Result<&Conv> {
        self.convs.get(name).with_context(|| format!("the network has no {name}"))
    }

    fn v(&self, name: &str) -> Result<&wgpu::Buffer> {
        self.vectors.get(name).map(|b| &**b).with_context(|| format!("the network has no {name}"))
    }

    fn pair(&self, name: &str) -> Result<(&wgpu::Buffer, &wgpu::Buffer)> {
        Ok((self.v(&format!("{name}.weight"))?, self.v(&format!("{name}.bias"))?))
    }

    /// One segment: `mix` [1, 2, L] and `spec` [1, 4, F, T], flat, give each
    /// stem's spectrogram [1, S, 4, F, T] and waveform [1, S, 2, L], flat.
    pub fn forward(&self, mix: &[f32], spec: &[f32]) -> Result<(Vec<f32>, Vec<f32>)> {
        let (length, bins, frames, s) = (self.length, self.bins, self.frames, self.sources);
        if mix.len() != 2 * length || spec.len() != 4 * bins * frames {
            bail!("a piece of the wrong size");
        }
        // At the piece's level (mean, unbiased standard deviation), and
        // channels last.
        let (mean, std) = mean_std(spec);
        let mut x = vec![0f32; spec.len()];
        for ch in 0..4 {
            for f in 0..bins {
                for t in 0..frames {
                    let v = spec[(ch * bins + f) * frames + t];
                    x[(f * frames + t) * 4 + ch] = (v - mean) / (std + EPS);
                }
            }
        }
        let (mean_t, std_t) = mean_std(mix);
        let mut xt = vec![0f32; mix.len()];
        for ch in 0..2 {
            for i in 0..length {
                xt[i * 2 + ch] = (mix[ch * length + i] - mean_t) / (std_t + EPS);
            }
        }

        let ctx = &*self.ctx;
        let mut state = ctx.state.lock().map_err(|_| anyhow!("GPU lock"))?;
        ctx.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut run = Run { ctx, state: &mut state, steps: Vec::new(), params: Vec::new() };
        let x = run.input(&x, bins, frames, 4);
        let xt = run.input(&xt, length, 1, 2);
        let (y, yt) = self.network(&mut run, x, xt)?;
        let Run { steps, params, .. } = run;
        if params.len() as u64 > PARAM_BLOCK * MAX_DISPATCHES {
            bail!("too many steps for one pass");
        }
        ctx.queue.write_buffer(&state.params, 0, &params);
        let (spec_len, wave_len) = (y.len(), yt.len());
        let size = ((spec_len + wave_len) * 4) as u64;
        if state.readback.as_ref().is_none_or(|b| b.size() < size) {
            state.readback = Some(ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stems readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let readback = state.readback.as_ref().context("readback")?;
        // Profiling runs the steps one by one instead (they may only run
        // once: buffers are reused along the way).
        let profiling = std::env::var_os("ROFLOXBOX_STEMS_PROFILE").is_some();
        if profiling {
            let bytes: u64 = state.pool.iter().map(|b| b.size()).sum();
            profile(ctx, &steps, bytes)?;
        }
        // A few steps at a time, each batch finished before the next goes:
        // the GPU is never held for long, so the app's drawing gets its
        // turn between them (and Windows never sees a GPU stuck for 2 s).
        // Then a rest, keeping to the share of the time separating may take.
        if !profiling {
            for batch in steps.chunks(STEPS_PER_BATCH) {
                let started = std::time::Instant::now();
                let mut encoder = ctx.device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    for (k, bind, [gx, gy, gz]) in batch {
                        pass.set_pipeline(&ctx.kernels[*k].pipeline);
                        pass.set_bind_group(0, bind, &[]);
                        pass.dispatch_workgroups(*gx, *gy, *gz);
                    }
                }
                ctx.queue.submit([encoder.finish()]);
                ctx.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .context("waiting for the GPU")?;
                super::native::rest_after(started.elapsed());
            }
        }
        let mut encoder = ctx.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&y.buf, 0, readback, 0, Some((spec_len * 4) as u64));
        encoder.copy_buffer_to_buffer(
            &yt.buf,
            0,
            readback,
            (spec_len * 4) as u64,
            Some((wave_len * 4) as u64),
        );
        ctx.queue.submit([encoder.finish()]);
        let slice = readback.slice(..size);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        ctx.device.poll(wgpu::PollType::wait_indefinitely()).context("waiting for the GPU")?;
        let validation = block_on(ctx.device.pop_error_scope());
        let memory = block_on(ctx.device.pop_error_scope());
        rx.recv().context("the GPU gave no result")?.context("reading the GPU's result")?;
        let mut out = vec![0f32; spec_len + wave_len];
        {
            let view = slice.get_mapped_range();
            for (o, b) in out.iter_mut().zip(view.chunks_exact(4)) {
                *o = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
        }
        readback.unmap();
        drop(steps);
        if let Some(err) = validation.or(memory) {
            bail!("the GPU refused a step: {err}");
        }

        // Back to [S, 4, F, T] and [S, 2, L], at the piece's level.
        let (y, yt) = out.split_at(spec_len);
        let mut spec_out = vec![0f32; spec_len];
        for f in 0..bins {
            for t in 0..frames {
                for k in 0..4 * s {
                    let v = y[(f * frames + t) * 4 * s + k];
                    spec_out[(k * bins + f) * frames + t] = v * std + mean;
                }
            }
        }
        let mut wave_out = vec![0f32; wave_len];
        for i in 0..length {
            for k in 0..2 * s {
                wave_out[k * length + i] = yt[i * 2 * s + k] * std_t + mean_t;
            }
        }
        Ok((spec_out, wave_out))
    }

    /// The network itself, on `x` [F, T, 4] and `xt` [L, 1, 2], both at
    /// unit level; gives [F, T, 4S] and [L, 1, 2S].
    fn network(&self, run: &mut Run, mut x: T, mut xt: T) -> Result<(T, T)> {
        let mut saved = Vec::new();
        let mut saved_t = Vec::new();
        let mut lengths_t = Vec::new();
        for i in 0..DEPTH {
            lengths_t.push(xt.l);
            xt = self.encode(run, &format!("tencoder.{i}"), &xt, true)?;
            saved_t.push(xt.clone());
            x = self.encode(run, &format!("encoder.{i}"), &x, false)?;
            if i == 0 {
                x = run.add(&x, &self.freq_emb, x.c, x.r * x.c);
            }
            saved.push(x.clone());
        }

        let (f, t1) = (x.l, x.r);
        if self.bottom {
            x = run.pointwise(&x, self.conv("channel_upsampler")?, false)?;
            xt = run.pointwise(&xt, self.conv("channel_upsampler_t")?, false)?;
        }
        let c = self.transformer;
        // Tokens time-major: (t, f).
        let tokens = run.permute(&x).reshape(t1 * f, 1, c);
        let tokens_t = xt.reshape(xt.l, 1, c);
        let (tokens, tokens_t) = self.transformer(run, &tokens, &tokens_t)?;
        x = run.permute(&tokens.reshape(t1, f, c));
        xt = tokens_t;
        if self.bottom {
            x = run.pointwise(&x, self.conv("channel_downsampler")?, false)?;
            xt = run.pointwise(&xt, self.conv("channel_downsampler_t")?, false)?;
        }
        debug_assert_eq!(x.c, self.channels);

        for i in 0..DEPTH {
            let last = i == DEPTH - 1;
            let skip = saved.pop().context("skips")?;
            x = self.decode(run, &format!("decoder.{i}"), &x, &skip, None, last)?;
            let skip = saved_t.pop().context("skips")?;
            let length = lengths_t.pop().context("lengths")?;
            xt = self.decode(run, &format!("tdecoder.{i}"), &xt, &skip, Some(length), last)?;
        }
        Ok((x, xt))
    }

    /// `HEncLayer` on [L, R, C]: kernel 8, stride 4 along L (zero padded to
    /// a multiple of 4), GELU, the residual branches, a 1×1 rewrite and GLU.
    fn encode(&self, run: &mut Run, name: &str, x: &T, time: bool) -> Result<T> {
        let out = x.l.div_ceil(STRIDE);
        let taps: Vec<(i32, i32)> = (0..KERNEL as i32).map(|k| (k, 0)).collect();
        let conv = self.conv(&format!("{name}.conv"))?;
        let y = run.conv(x, conv, &taps, STRIDE, (2, 0), (out, x.r), true)?;
        let y = self.dconv(run, &format!("{name}.dconv"), &y, time)?;
        let y = run.pointwise(&y, self.conv(&format!("{name}.rewrite"))?, false)?;
        Ok(run.glu(&y))
    }

    /// `HDecLayer` on [L, R, C]: back up by the stride along L. The time
    /// branch is cut to `length`; the frequencies lose the padding.
    fn decode(
        &self,
        run: &mut Run,
        name: &str,
        x: &T,
        skip: &T,
        length: Option<usize>,
        last: bool,
    ) -> Result<T> {
        let x = run.add(x, &skip.buf, x.len(), x.len());
        let rewrite = self.conv(&format!("{name}.rewrite"))?;
        let y = match length {
            // 3 wide along the samples, as [1, T, C].
            Some(_) => {
                let row = x.reshape(1, x.l, x.c);
                let taps = [(0, 0), (0, 1), (0, 2)];
                let y = run.conv(&row, rewrite, &taps, 1, (0, 1), (1, x.l), false)?;
                run.glu(&y).reshape(x.l, 1, x.c)
            }
            // 3×3 over frequencies and frames.
            None => {
                let taps: Vec<(i32, i32)> = (0..9).map(|k| (k / 3, k % 3)).collect();
                let y = run.conv(&x, rewrite, &taps, 1, (1, 1), (x.l, x.r), false)?;
                run.glu(&y)
            }
        };
        let y = self.dconv(run, &format!("{name}.dconv"), &y, length.is_some())?;
        // The transposed convolution: one product, then an overlap-add.
        let conv = self.conv(&format!("{name}.conv_tr"))?;
        let co = conv.cout / KERNEL;
        let z = run.pointwise(&y, conv, false)?;
        let pad = KERNEL / 4;
        let out_len = length.unwrap_or(STRIDE * y.l);
        let out = run.alloc(out_len, y.r, co);
        let total = out.len();
        run.dispatch(
            K::Overlap,
            &[total as u32, y.l as u32, y.r as u32, co as u32, pad as u32, u32::from(!last)],
            &[&z.buf, self.v(&format!("{name}.conv_tr.bias"))?, &out.buf],
            Run::flat(total),
        );
        Ok(out)
    }

    /// `DConv` on [L, R, C]: residual branches of dilated convolutions along
    /// R, each L row on its own; for the time branch ([T, 1, C]) along T.
    fn dconv(&self, run: &mut Run, name: &str, x: &T, time: bool) -> Result<T> {
        let (l, r, c) = (x.l, x.r, x.c);
        let mut x = if time { x.reshape(1, l, c) } else { x.clone() };
        for d in 0..2 {
            let layer = format!("{name}.layers.{d}");
            let dilation = 1 << d;
            let taps: Vec<(i32, i32)> = (0..3).map(|k| (0, k * dilation)).collect();
            let conv = self.conv(&format!("{layer}.0"))?;
            let y = run.conv(&x, conv, &taps, 1, (0, dilation), (x.l, x.r), false)?;
            let y = run.norm(&y, y.l, self.pair(&format!("{layer}.1"))?, 1, None);
            let y = run.pointwise(&y, self.conv(&format!("{layer}.3"))?, false)?;
            // (The layer scale is in the norm's weights.)
            x = run.norm(&y, y.l, self.pair(&format!("{layer}.4"))?, 2, Some(&x));
        }
        Ok(x.reshape(l, r, c))
    }

    /// `CrossTransformerEncoder` on the frequency branch's tokens [N, 1, C]
    /// (time-major) and the time branch's [T2, 1, C].
    fn transformer(&self, run: &mut Run, x: &T, xt: &T) -> Result<(T, T)> {
        let x = self.layer_norm(run, "crosstransformer.norm_in", x)?;
        let mut x = run.add(&x, &self.pos, x.len(), x.len());
        let xt = self.layer_norm(run, "crosstransformer.norm_in_t", xt)?;
        let mut xt = run.add(&xt, &self.pos_t, xt.len(), xt.len());
        for i in 0..LAYERS {
            let (layer, layer_t) =
                (format!("crosstransformer.layers.{i}"), format!("crosstransformer.layers_t.{i}"));
            if i % 2 == 0 {
                x = self.layer(run, &layer, &x, None)?;
                xt = self.layer(run, &layer_t, &xt, None)?;
            } else {
                let old = x.clone();
                x = self.layer(run, &layer, &x, Some(&xt))?;
                xt = self.layer(run, &layer_t, &xt, Some(&old))?;
            }
        }
        Ok((x, xt))
    }

    /// A transformer layer, normalising first, ending in a group norm:
    /// attending to itself, or (`MyTransformerEncoderLayer` with cross
    /// attention) to `k`.
    fn layer(&self, run: &mut Run, name: &str, x: &T, k: Option<&T>) -> Result<T> {
        let q = self.layer_norm(run, &format!("{name}.norm1"), x)?;
        let (a, ff_norm) = match k {
            None => (self.attention(run, &format!("{name}.self_attn"), &q, &q)?, "norm2"),
            Some(k) => {
                let nk = self.layer_norm(run, &format!("{name}.norm2"), k)?;
                (self.attention(run, &format!("{name}.cross_attn"), &q, &nk)?, "norm3")
            }
        };
        let x = run.scale_add(x, self.v(&format!("{name}.gamma_1.scale"))?, &a);
        let h = self.layer_norm(run, &format!("{name}.{ff_norm}"), &x)?;
        let h = run.pointwise(&h, self.conv(&format!("{name}.linear1"))?, true)?;
        let h = run.pointwise(&h, self.conv(&format!("{name}.linear2"))?, false)?;
        let x = run.scale_add(&x, self.v(&format!("{name}.gamma_2.scale"))?, &h);
        // `MyGroupNorm`: over all tokens and channels.
        Ok(run.norm(&x, 1, self.pair(&format!("{name}.norm_out"))?, 0, None))
    }

    fn layer_norm(&self, run: &mut Run, name: &str, x: &T) -> Result<T> {
        Ok(run.norm(x, x.l * x.r, self.pair(name)?, 0, None))
    }

    /// `nn.MultiheadAttention` (no masks): `q` [Tq, 1, C] attends to `k`
    /// [Tk, 1, C], a slice of queries at a time.
    fn attention(&self, run: &mut Run, name: &str, q: &T, k: &T) -> Result<T> {
        let (tq, tk, c) = (q.l, k.l, q.c);
        let d = c / HEADS;
        let qh = run.pointwise(q, self.conv(&format!("{name}.q"))?, false)?;
        let kh = run.pointwise(k, self.conv(&format!("{name}.k"))?, false)?;
        let vh = run.pointwise(k, self.conv(&format!("{name}.v"))?, false)?;
        let out = run.alloc(tq, 1, c);
        for start in (0..tq).step_by(ATTENTION_SLICE) {
            let len = ATTENTION_SLICE.min(tq - start);
            let scores = run.alloc(HEADS, len, tk);
            // scores[h, i, j] = Σ q[start + i, h·d + e] · k[j, h·d + e]
            run.matmul(
                (&qh, &kh, &scores),
                (HEADS, len, tk, d),
                [[start * c, d, c, 1], [0, d, 1, c], [0, len * tk, tk, 1]],
            );
            run.softmax(&scores, HEADS * len);
            // out[start + i, h·d + e] = Σ scores[h, i, j] · v[j, h·d + e]
            run.matmul(
                (&scores, &vh, &out),
                (HEADS, len, d, tk),
                [[0, len * tk, tk, 1], [0, d, c, 1], [start * c, d, c, 1]],
            );
        }
        run.pointwise(&out, self.conv(&format!("{name}.out_proj"))?, false)
    }
}

/// Runs each step on its own (in order, once), timed, and prints the time by kernel and
/// by the step's size (`ROFLOXBOX_STEMS_PROFILE`).
fn profile(ctx: &Ctx, steps: &[(usize, wgpu::BindGroup, [u32; 3])], pool: u64) -> Result<()> {
    let names = ["conv", "matmul", "norm part", "norm", "softmax", "add", "scale add", "glu", "permute", "overlap"];
    let mut by: HashMap<String, (f64, usize)> = HashMap::new();
    let mut total = 0.0;
    for (k, bind, [gx, gy, gz]) in steps {
        let mut encoder = ctx.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&ctx.kernels[*k].pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(*gx, *gy, *gz);
        }
        let started = std::time::Instant::now();
        ctx.queue.submit([encoder.finish()]);
        ctx.device.poll(wgpu::PollType::wait_indefinitely())?;
        let secs = started.elapsed().as_secs_f64();
        total += secs;
        let e = by.entry(format!("{:<10} {gx}×{gy}×{gz}", names[*k])).or_default();
        e.0 += secs;
        e.1 += 1;
    }
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    eprintln!("stems profile: {:.3} s over {} steps", total, steps.len());
    eprintln!("  {} MB of buffers for a pass", pool >> 20);
    for (name, (secs, count)) in rows.iter().take(25) {
        eprintln!("  {secs:7.3} s {count:4}×  {name}");
    }
    Ok(())
}

/// A convolution's PyTorch weight [Cout, Cin, taps] (times `scale`) as
/// [tap][Cin][Cout], on the GPU.
fn conv_weights(
    data: &[f32],
    bias: Option<&[f32]>,
    co: usize,
    ci: usize,
    taps: usize,
    scale: f32,
    ctx: &Ctx,
) -> Conv {
    let mut w = vec![0f32; co * ci * taps];
    for o in 0..co {
        for i in 0..ci {
            for t in 0..taps {
                w[(t * ci + i) * co + o] = data[(o * ci + i) * taps + t] * scale;
            }
        }
    }
    let bias = bias.map(|b| ctx.upload(&b.iter().map(|v| v * scale).collect::<Vec<_>>()));
    Conv { w: ctx.upload(&w), bias, cin: ci, cout: co, taps }
}

/// Mean and unbiased standard deviation of all of `x`.
fn mean_std(x: &[f32]) -> (f32, f32) {
    let n = x.len() as f64;
    let mean = x.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let var = x.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    (mean as f32, var.sqrt() as f32)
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

/// GELU (exact, through erf to within 1.5e-7) and the sigmoid.
const MATH: &str = r"
fn erf_(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    return sign(x) * (1.0 - poly * exp(-a * a));
}
fn gelu(x: f32) -> f32 {
    return 0.5 * x * (1.0 + erf_(x * 0.7071067811865476));
}
fn sigmoid(x: f32) -> f32 {
    return 1.0 / (1.0 + exp(-x));
}
";

/// A tiled matrix product: 64×64 outputs per workgroup of 8×8 threads,
/// each thread 8×8, K in steps of 16 through workgroup memory. `body`
/// gives the parameters, bindings, `load_a(z, m, k)`, `load_b(z, k, n)`
/// and `store(z, m, n, v)`.
fn gemm(body: &str) -> String {
    format!(
        r"{MATH}
{body}
// [k][16 groups of 4 rows (A) or columns (B)].
var<workgroup> ta: array<vec4<f32>, 256>;
var<workgroup> tb: array<vec4<f32>, 256>;

fn store4(z: u32, m: u32, n: u32, v: vec4<f32>) {{
    if (m >= p.m) {{ return; }}
    if (n < p.n) {{ store(z, m, n, v.x); }}
    if (n + 1u < p.n) {{ store(z, m, n + 1u, v.y); }}
    if (n + 2u < p.n) {{ store(z, m, n + 2u, v.z); }}
    if (n + 3u < p.n) {{ store(z, m, n + 3u, v.w); }}
}}

@compute @workgroup_size(8, 8)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {{
    let m0 = wg.y * 64u;
    let n0 = wg.x * 64u;
    let z = wg.z;
    let tid = lid.y * 8u + lid.x;
    var acc00 = vec4<f32>(0.0);
    var acc01 = vec4<f32>(0.0);
    var acc10 = vec4<f32>(0.0);
    var acc11 = vec4<f32>(0.0);
    var acc20 = vec4<f32>(0.0);
    var acc21 = vec4<f32>(0.0);
    var acc30 = vec4<f32>(0.0);
    var acc31 = vec4<f32>(0.0);
    var acc40 = vec4<f32>(0.0);
    var acc41 = vec4<f32>(0.0);
    var acc50 = vec4<f32>(0.0);
    var acc51 = vec4<f32>(0.0);
    var acc60 = vec4<f32>(0.0);
    var acc61 = vec4<f32>(0.0);
    var acc70 = vec4<f32>(0.0);
    var acc71 = vec4<f32>(0.0);
    for (var k0 = 0u; k0 < p.k; k0 += 16u) {{
        // Four rows of A at one k, four columns of B at one k, four times
        // each: neighbouring threads read neighbouring k (A) and n (B).
        for (var q = 0u; q < 4u; q++) {{
            let i = tid + q * 64u;
            let ka = k0 + i % 16u;
            let ma = m0 + (i / 16u) * 4u;
            ta[(i % 16u) * 16u + i / 16u] = vec4<f32>(load_a(z, ma, ka), load_a(z, ma + 1u, ka),
                                                      load_a(z, ma + 2u, ka), load_a(z, ma + 3u, ka));
            let kb = k0 + i / 16u;
            let nb = n0 + (i % 16u) * 4u;
            tb[i] = vec4<f32>(load_b(z, kb, nb), load_b(z, kb, nb + 1u),
                              load_b(z, kb, nb + 2u), load_b(z, kb, nb + 3u));
        }}
        workgroupBarrier();
        for (var kk = 0u; kk < 16u; kk++) {{
            let a0 = ta[kk * 16u + lid.y * 2u];
            let a1 = ta[kk * 16u + lid.y * 2u + 1u];
            let b0 = tb[kk * 16u + lid.x * 2u];
            let b1 = tb[kk * 16u + lid.x * 2u + 1u];
            acc00 = fma(vec4<f32>(a0.x), b0, acc00);
            acc01 = fma(vec4<f32>(a0.x), b1, acc01);
            acc10 = fma(vec4<f32>(a0.y), b0, acc10);
            acc11 = fma(vec4<f32>(a0.y), b1, acc11);
            acc20 = fma(vec4<f32>(a0.z), b0, acc20);
            acc21 = fma(vec4<f32>(a0.z), b1, acc21);
            acc30 = fma(vec4<f32>(a0.w), b0, acc30);
            acc31 = fma(vec4<f32>(a0.w), b1, acc31);
            acc40 = fma(vec4<f32>(a1.x), b0, acc40);
            acc41 = fma(vec4<f32>(a1.x), b1, acc41);
            acc50 = fma(vec4<f32>(a1.y), b0, acc50);
            acc51 = fma(vec4<f32>(a1.y), b1, acc51);
            acc60 = fma(vec4<f32>(a1.z), b0, acc60);
            acc61 = fma(vec4<f32>(a1.z), b1, acc61);
            acc70 = fma(vec4<f32>(a1.w), b0, acc70);
            acc71 = fma(vec4<f32>(a1.w), b1, acc71);
        }}
        workgroupBarrier();
    }}
    let m = m0 + lid.y * 8u;
    let n = n0 + lid.x * 8u;
    store4(z, m + 0u, n, acc00);
    store4(z, m + 0u, n + 4u, acc01);
    store4(z, m + 1u, n, acc10);
    store4(z, m + 1u, n + 4u, acc11);
    store4(z, m + 2u, n, acc20);
    store4(z, m + 2u, n + 4u, acc21);
    store4(z, m + 3u, n, acc30);
    store4(z, m + 3u, n + 4u, acc31);
    store4(z, m + 4u, n, acc40);
    store4(z, m + 4u, n + 4u, acc41);
    store4(z, m + 5u, n, acc50);
    store4(z, m + 5u, n + 4u, acc51);
    store4(z, m + 6u, n, acc60);
    store4(z, m + 6u, n + 4u, acc61);
    store4(z, m + 7u, n, acc70);
    store4(z, m + 7u, n + 4u, acc71);
}}
"
    )
}

/// Flat index over a 2D grid of workgroups of 256.
const FLAT: &str = r"
fn gid(wg: vec3<u32>, n: vec3<u32>, lid: vec3<u32>) -> u32 {
    return (wg.y * n.x + wg.x) * 256u + lid.x;
}
";

fn shader(k: K) -> String {
    match k {
        K::Conv => gemm(
            r"
struct P {
    taps: array<vec4<i32>, 9>,
    m: u32, n: u32, k: u32, l_in: u32,
    r_in: u32, c_in: u32, r_out: u32, stride: u32,
    pad_l: i32, pad_r: i32, flags: u32,
};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<f32>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read_write> y: array<f32>;
fn load_a(z: u32, m: u32, k: u32) -> f32 {
    if (m >= p.m || k >= p.k) { return 0.0; }
    let t = k / p.c_in;
    let tap = p.taps[t];
    let l = m / p.r_out;
    let li = i32(l * p.stride) + tap.x - p.pad_l;
    let ri = i32(m - l * p.r_out) + tap.y - p.pad_r;
    if (li < 0 || ri < 0 || li >= i32(p.l_in) || ri >= i32(p.r_in)) { return 0.0; }
    return x[(u32(li) * p.r_in + u32(ri)) * p.c_in + k - t * p.c_in];
}
fn load_b(z: u32, k: u32, n: u32) -> f32 {
    if (k >= p.k || n >= p.n) { return 0.0; }
    return w[k * p.n + n];
}
fn store(z: u32, m: u32, n: u32, v: f32) {
    var res = v;
    if ((p.flags & 1u) != 0u) { res += bias[n]; }
    if ((p.flags & 2u) != 0u) { res = gelu(res); }
    y[m * p.n + n] = res;
}
",
        ),
        K::Matmul => gemm(
            r"
struct P {
    m: u32, n: u32, k: u32,
    a_off: u32, a_z: u32, a_m: u32, a_k: u32,
    b_off: u32, b_z: u32, b_k: u32, b_n: u32,
    c_off: u32, c_z: u32, c_m: u32, c_n: u32,
};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> a: array<f32>;
@group(0) @binding(2) var<storage, read> b: array<f32>;
@group(0) @binding(3) var<storage, read_write> c: array<f32>;
fn load_a(z: u32, m: u32, k: u32) -> f32 {
    if (m >= p.m || k >= p.k) { return 0.0; }
    return a[p.a_off + z * p.a_z + m * p.a_m + k * p.a_k];
}
fn load_b(z: u32, k: u32, n: u32) -> f32 {
    if (k >= p.k || n >= p.n) { return 0.0; }
    return b[p.b_off + z * p.b_z + k * p.b_k + n * p.b_n];
}
fn store(z: u32, m: u32, n: u32, v: f32) {
    c[p.c_off + z * p.c_z + m * p.c_m + n * p.c_n] = v;
}
",
        ),
        // Each chunk of each row: its mean and sum of squared deviations.
        K::NormPart => r"
struct P { n: u32, chunk: u32, chunks: u32 };
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read_write> part: array<f32>;
var<workgroup> sh: array<f32, 256>;

fn reduce(lid: u32) {
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (lid < s) { sh[lid] += sh[lid + s]; }
        workgroupBarrier();
    }
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let row = wg.y;
    let start = wg.x * p.chunk;
    let end = min(p.n, start + p.chunk);
    let base = row * p.n;
    var s = 0.0;
    for (var i = start + lid.x; i < end; i += 256u) { s += x[base + i]; }
    sh[lid.x] = s;
    workgroupBarrier();
    reduce(lid.x);
    let mean = sh[0] / f32(end - start);
    workgroupBarrier();
    var q = 0.0;
    for (var i = start + lid.x; i < end; i += 256u) {
        let d = x[base + i] - mean;
        q += d * d;
    }
    sh[lid.x] = q;
    workgroupBarrier();
    reduce(lid.x);
    if (lid.x == 0u) {
        part[(row * p.chunks + wg.x) * 2u] = mean;
        part[(row * p.chunks + wg.x) * 2u + 1u] = sh[0];
    }
}
"
        .to_owned(),
        // The row's statistics from its chunks', then its part of the row
        // normalised: mode 0 plain, 1 then GELU, 2 GLU added to `resid`.
        K::NormApply => format!(
            r"{MATH}
struct P {{ n: u32, chunk: u32, chunks: u32, channels: u32, mode: u32, eps: f32, out_n: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> part: array<f32>;
@group(0) @binding(3) var<storage, read> w: array<f32>;
@group(0) @binding(4) var<storage, read> b: array<f32>;
@group(0) @binding(5) var<storage, read> resid: array<f32>;
@group(0) @binding(6) var<storage, read_write> y: array<f32>;
var<workgroup> sn: array<f32, 256>;
var<workgroup> sm: array<f32, 256>;
var<workgroup> sq: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {{
    let row = wg.y;
    var cnt = 0.0;
    var mean = 0.0;
    var m2 = 0.0;
    for (var c = lid.x; c < p.chunks; c += 256u) {{
        let nb = f32(min(p.n, (c + 1u) * p.chunk) - c * p.chunk);
        let mb = part[(row * p.chunks + c) * 2u];
        let qb = part[(row * p.chunks + c) * 2u + 1u];
        let total = cnt + nb;
        let d = mb - mean;
        mean += d * nb / total;
        m2 += qb + d * d * cnt * nb / total;
        cnt = total;
    }}
    sn[lid.x] = cnt;
    sm[lid.x] = mean;
    sq[lid.x] = m2;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {{
        if (lid.x < s && sn[lid.x + s] > 0.0) {{
            let na = sn[lid.x];
            let nb = sn[lid.x + s];
            let total = na + nb;
            let d = sm[lid.x + s] - sm[lid.x];
            sm[lid.x] += d * nb / total;
            sq[lid.x] += sq[lid.x + s] + d * d * na * nb / total;
            sn[lid.x] = total;
        }}
        workgroupBarrier();
    }}
    let mu = sm[0];
    let inv = inverseSqrt(sq[0] / sn[0] + p.eps);
    let start = wg.x * p.chunk;
    let end = min(p.out_n, start + p.chunk);
    for (var o = start + lid.x; o < end; o += 256u) {{
        if (p.mode < 2u) {{
            let c = o % p.channels;
            var v = (x[row * p.n + o] - mu) * inv * w[c] + b[c];
            if (p.mode == 1u) {{ v = gelu(v); }}
            y[row * p.out_n + o] = v;
        }} else {{
            let h = p.channels / 2u;
            let ia = row * p.n + (o / h) * p.channels + o % h;
            let c = o % h;
            let va = (x[ia] - mu) * inv * w[c] + b[c];
            let vb = (x[ia + h] - mu) * inv * w[c + h] + b[c + h];
            y[row * p.out_n + o] = resid[row * p.out_n + o] + va * sigmoid(vb);
        }}
    }}
}}
"
        ),
        K::Softmax => r"
struct P { n: u32 };
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read_write> x: array<f32>;
var<workgroup> sh: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let base = wg.x * p.n;
    var m = -3.0e38;
    for (var i = lid.x; i < p.n; i += 256u) { m = max(m, x[base + i]); }
    sh[lid.x] = m;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (lid.x < s) { sh[lid.x] = max(sh[lid.x], sh[lid.x + s]); }
        workgroupBarrier();
    }
    let top = sh[0];
    workgroupBarrier();
    var sum = 0.0;
    for (var i = lid.x; i < p.n; i += 256u) {
        let e = exp(x[base + i] - top);
        x[base + i] = e;
        sum += e;
    }
    sh[lid.x] = sum;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (lid.x < s) { sh[lid.x] += sh[lid.x + s]; }
        workgroupBarrier();
    }
    let inv = 1.0 / sh[0];
    for (var i = lid.x; i < p.n; i += 256u) { x[base + i] *= inv; }
}
"
        .to_owned(),
        K::Add => format!(
            r"{FLAT}
struct P {{ total: u32, p: u32, q: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> a: array<f32>;
@group(0) @binding(2) var<storage, read> b: array<f32>;
@group(0) @binding(3) var<storage, read_write> y: array<f32>;
@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>) {{
    let i = gid(wg, n, lid);
    if (i >= p.total) {{ return; }}
    y[i] = a[i] + b[(i / p.q) * p.p + i % p.p];
}}
"
        ),
        K::ScaleAdd => format!(
            r"{FLAT}
struct P {{ total: u32, c: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> a: array<f32>;
@group(0) @binding(2) var<storage, read> s: array<f32>;
@group(0) @binding(3) var<storage, read> b: array<f32>;
@group(0) @binding(4) var<storage, read_write> y: array<f32>;
@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>) {{
    let i = gid(wg, n, lid);
    if (i >= p.total) {{ return; }}
    y[i] = a[i] + s[i % p.c] * b[i];
}}
"
        ),
        K::Glu => format!(
            r"{FLAT}{MATH}
struct P {{ total: u32, h: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read_write> y: array<f32>;
@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>) {{
    let i = gid(wg, n, lid);
    if (i >= p.total) {{ return; }}
    let a = (i / p.h) * 2u * p.h + i % p.h;
    y[i] = x[a] * sigmoid(x[a + p.h]);
}}
"
        ),
        K::Permute => format!(
            r"{FLAT}
struct P {{ total: u32, a: u32, b: u32, c: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read_write> y: array<f32>;
@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>) {{
    let i = gid(wg, n, lid);
    if (i >= p.total) {{ return; }}
    let c = i % p.c;
    let rest = i / p.c;
    let ia = rest % p.a;
    let ib = rest / p.a;
    y[i] = x[(ia * p.b + ib) * p.c + c];
}}
"
        ),
        // The transposed convolution's overlap-add: output row o is row
        // o + pad of the full result, where taps 0–3 of input row j land
        // in block j and taps 4–7 in block j + 1.
        K::Overlap => format!(
            r"{FLAT}{MATH}
struct P {{ total: u32, l: u32, r: u32, co: u32, pad: u32, gelu: u32 }};
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;
@group(0) @binding(3) var<storage, read_write> y: array<f32>;
@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>) {{
    let i = gid(wg, n, lid);
    if (i >= p.total) {{ return; }}
    let co = i % p.co;
    let rest = i / p.co;
    let r = rest % p.r;
    let row = rest / p.r + p.pad;
    let q = row % 4u;
    let j = row / 4u;
    var v = bias[co];
    if (j < p.l) {{ v += x[((j * p.r + r) * 8u + q) * p.co + co]; }}
    if (j >= 1u && j - 1u < p.l) {{ v += x[(((j - 1u) * p.r + r) * 8u + 4u + q) * p.co + co]; }}
    if (p.gelu != 0u) {{ v = gelu(v); }}
    y[i] = v;
}}
"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The GPU network against the candle one on the processor, on one
    /// segment of a made-up signal, with Meta's checkpoint at
    /// `ROFLOXBOX_TEST_NETWORK` (htdemucs; `ROFLOXBOX_TEST_STEMS` 6 for
    /// htdemucs_6s).
    #[test]
    #[ignore = "needs a checkpoint and a GPU"]
    fn matches_the_processor() -> Result<()> {
        let path = std::path::PathBuf::from(std::env::var("ROFLOXBOX_TEST_NETWORK")?);
        let (length, bins) = (343_980usize, 2048usize);
        let frames = length.div_ceil(1024);
        let mix: Vec<f32> = (0..2 * length)
            .map(|i| {
                let t = (i % length) as f32 / 44_100.0;
                0.3 * (t * 220.0 * std::f32::consts::TAU).sin()
                    + 0.2 * (t * 3_520.0 * std::f32::consts::TAU).sin() * (t * 3.0).sin()
                    + 0.05 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0)
            })
            .collect();
        let spec: Vec<f32> =
            (0..4 * bins * frames).map(|i| ((i * 2654435761usize % 10007) as f32 / 5000.0 - 1.0) * 0.1).collect();

        let stems: usize = std::env::var("ROFLOXBOX_TEST_STEMS").map_or(Ok(4), |s| s.parse())?;
        let gpu = Gpu::load(&path, stems, length, bins, frames)?;
        eprintln!("GPU: {}", adapter_name().unwrap_or_default());
        let started = std::time::Instant::now();
        gpu.forward(&mix, &spec)?;
        eprintln!("first pass {:.2} s", started.elapsed().as_secs_f32());
        let started = std::time::Instant::now();
        let (spec_gpu, wave_gpu) = gpu.forward(&mix, &spec)?;
        eprintln!("GPU pass {:.2} s", started.elapsed().as_secs_f32());

        let device = candle_core::Device::Cpu;
        let cpu = super::super::demucs::Demucs::load(&path, stems, &device)?;
        let started = std::time::Instant::now();
        let m = candle_core::Tensor::from_vec(mix.clone(), (1, 2, length), &device)?;
        let s = candle_core::Tensor::from_vec(spec.clone(), (1, 4, bins, frames), &device)?;
        let (spec_cpu, wave_cpu) = cpu.forward(&m, &s)?;
        eprintln!("CPU pass {:.2} s", started.elapsed().as_secs_f32());
        let spec_cpu = spec_cpu.flatten_all()?.to_vec1::<f32>()?;
        let wave_cpu = wave_cpu.flatten_all()?.to_vec1::<f32>()?;
        for (what, a, b) in [("spectrogram", &spec_gpu, &spec_cpu), ("waveform", &wave_gpu, &wave_cpu)]
        {
            assert_eq!(a.len(), b.len(), "{what}: sizes");
            let signal: f64 = b.iter().map(|&v| f64::from(v).powi(2)).sum();
            let noise: f64 = a.iter().zip(b).map(|(&x, &y)| f64::from(x - y).powi(2)).sum();
            let db = 10.0 * (signal / noise.max(1e-30)).log10();
            let worst = a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
            eprintln!("{what}: {db:.1} dB from the processor's, worst {worst:.2e}");
            assert!(db > 60.0, "{what}: only {db:.1} dB");
        }
        Ok(())
    }
}
