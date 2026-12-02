//! Optimized inference (nam.md 6.6, 6.7, 6.8, 6.9): f32, block-wise, comparable tier.
//!
//! Every signal is a channel-major block (`Mat`: one row of `stride` frames per channel), so each
//! convolution output row is one call of the multiply-accumulate kernel ([`Simd::mac`]) over the
//! block's frames, and activations, gating and FiLM are loops over rows that vectorize. A conv
//! with `K > 1` keeps its input history in a ring (`Conv::ring`): `hist = (K−1)·d` frames of
//! history followed by room for at least one block; when the room runs out the last `hist`
//! frames are moved to the front (amortized: at most one block's worth of copying per block).
//! Nothing here allocates after [`Engine::prepare`]; the structure, layer order, activations,
//! gating, FiLM and heads are exactly those of the reference.

use crate::act;
use crate::config::{
    self, Activation, ConvSpec, Gating, LstmSpec, ModelSpec, Net, WaveNetSpec,
};
use crate::kernels::{Portable, Simd};

/// Memory the engine may use for a block size before the block size is halved (floats).
const ENGINE_BUDGET: u64 = 3 * config::MAX_FLOATS;

/// Allocate `n` floats and write every one of them (pre-touch, nam.md 7.1).
fn touched(n: usize) -> Vec<f32> {
    let mut v = vec![0.0f32; n];
    std::hint::black_box(&mut v);
    v.fill(0.0);
    v
}

/// A channel-major block buffer.
#[derive(Default)]
pub(crate) struct Mat {
    data: Vec<f32>,
    stride: usize,
}

impl Mat {
    fn alloc(rows: usize, stride: usize) -> Mat {
        Mat { data: touched(rows.max(1) * stride), stride }
    }
    #[inline(always)]
    pub(crate) fn row(&self, r: usize) -> &[f32] {
        &self.data[r * self.stride..(r + 1) * self.stride]
    }
    #[inline(always)]
    fn row_mut(&mut self, r: usize) -> &mut [f32] {
        &mut self.data[r * self.stride..(r + 1) * self.stride]
    }
    /// Rows `i` and `j` (`i < j`) mutably.
    #[inline(always)]
    fn two_rows(&mut self, i: usize, j: usize) -> (&mut [f32], &mut [f32]) {
        debug_assert!(i < j);
        let s = self.stride;
        let (lo, hi) = self.data.split_at_mut(j * s);
        (&mut lo[i * s..(i + 1) * s], &mut hi[..s])
    }
    /// Copy rows `0..rows` (first `n` frames) from `src`.
    #[inline(always)]
    fn copy_rows(&mut self, src: &Mat, rows: usize, n: usize) {
        for i in 0..rows {
            self.row_mut(i)[..n].copy_from_slice(&src.row(i)[..n]);
        }
    }
    /// `self[i] += src[i]` for rows `0..rows`.
    #[inline(always)]
    fn add_rows(&mut self, src: &Mat, rows: usize, n: usize) {
        for i in 0..rows {
            let (d, s) = (&mut self.row_mut(i)[..n], &src.row(i)[..n]);
            d.iter_mut().zip(s).for_each(|(d, s)| *d += *s);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Conv (6.3)

struct Conv {
    inp: usize,
    out: usize,
    k: usize,
    d: usize,
    opg: usize,
    ipg: usize,
    groups: usize,
    /// Terms per output: `ipg·k`, ordered tap `k` ascending, then input `j` ascending.
    terms: usize,
    /// `out × terms`.
    wt: Vec<f32>,
    bias: Vec<f32>,
    /// `groups × terms` source offsets (see `prepare`).
    offs: Vec<usize>,
    /// History frames `(K−1)·d`.
    hist: usize,
    /// `inp` rows of `cap` frames (only when `k > 1`).
    ring: Vec<f32>,
    cap: usize,
    /// Frame index where the next block is written.
    pos: usize,
}

impl Conv {
    fn from_spec(s: &ConvSpec) -> Conv {
        let (ipg, opg) = (s.ipg(), s.opg());
        let terms = ipg * s.k;
        let mut wt = vec![0.0f32; s.out * terms];
        for o in 0..s.out {
            for k in 0..s.k {
                for j in 0..ipg {
                    wt[o * terms + k * ipg + j] = s.w[o * ipg * s.k + j * s.k + k];
                }
            }
        }
        Conv {
            inp: s.inp,
            out: s.out,
            k: s.k,
            d: s.d,
            opg,
            ipg,
            groups: s.groups,
            terms,
            wt,
            bias: s.b.clone(),
            offs: Vec::new(),
            hist: (s.k - 1) * s.d,
            ring: Vec::new(),
            cap: 0,
            pos: 0,
        }
    }

    fn slack(&self, max_frames: usize) -> usize {
        max_frames.max(self.hist.min(1 << 16))
    }

    fn footprint(&self, max_frames: usize) -> u64 {
        if self.k == 1 {
            0
        } else {
            (self.inp as u64) * (self.hist + self.slack(max_frames)) as u64
        }
    }

    fn prepare(&mut self, stride: usize, max_frames: usize) {
        self.offs = vec![0; self.groups * self.terms];
        if self.k == 1 {
            // Source: a channel-major Mat with `stride`.
            self.ring = Vec::new();
            self.cap = 0;
            for g in 0..self.groups {
                for j in 0..self.ipg {
                    self.offs[g * self.terms + j] = (g * self.ipg + j) * stride;
                }
            }
        } else {
            // Source: the ring, relative to `pos − hist`; tap k reads frame t − (K−1−k)·d.
            self.cap = self.hist + self.slack(max_frames);
            self.ring = touched(self.inp * self.cap);
            for g in 0..self.groups {
                for k in 0..self.k {
                    for j in 0..self.ipg {
                        self.offs[g * self.terms + k * self.ipg + j] = (g * self.ipg + j) * self.cap + k * self.d;
                    }
                }
            }
        }
        self.pos = self.hist;
    }

    fn reset(&mut self) {
        self.ring.fill(0.0);
        self.pos = self.hist;
    }

    /// All output rows from `src` (offsets relative to its start), group by group.
    #[inline(always)]
    fn compute<S: Simd>(&self, src: &[f32], n: usize, out: &mut Mat, add: bool) {
        let (t, opg) = (self.terms, self.opg);
        let stride = out.stride;
        for g in 0..self.groups {
            let bias = if self.bias.is_empty() { &[][..] } else { &self.bias[g * opg..(g + 1) * opg] };
            S::mac_rows(
                &mut out.data[g * opg * stride..],
                stride,
                opg,
                n,
                add,
                bias,
                &self.wt[g * opg * t..(g + 1) * opg * t],
                src,
                &self.offs[g * t..(g + 1) * t],
            );
        }
    }

    /// `k = 1`: `out (=|+=) conv(src)` for the first `n` frames.
    #[inline(always)]
    fn run_from<S: Simd>(&self, src: &Mat, n: usize, out: &mut Mat, add: bool) {
        debug_assert_eq!(self.k, 1);
        debug_assert_eq!(src.stride, out.stride);
        self.compute::<S>(&src.data, n, out, add);
    }

    /// Any `k`: feed `n` frames of `src` (rows `0..inp`) and write the outputs.
    #[inline(always)]
    fn run<S: Simd>(&mut self, src: &Mat, n: usize, out: &mut Mat, add: bool) {
        if self.k == 1 {
            self.run_from::<S>(src, n, out, add);
            return;
        }
        if self.pos + n > self.cap {
            for r in 0..self.inp {
                let row = &mut self.ring[r * self.cap..(r + 1) * self.cap];
                row.copy_within(self.pos - self.hist..self.pos, 0);
            }
            self.pos = self.hist;
        }
        for r in 0..self.inp {
            let at = r * self.cap + self.pos;
            self.ring[at..at + n].copy_from_slice(&src.row(r)[..n]);
        }
        let base = self.pos - self.hist;
        self.compute::<S>(&self.ring[base..], n, out, add);
        self.pos += n;
    }
}

// ---------------------------------------------------------------------------------------------
// WaveNet (6.6, 6.9)

struct Film {
    shift: bool,
    dim: usize,
    conv: Conv,
}

impl Film {
    /// `v_i = v_i · r_i (+ r_{dim+i})`, `r = conv(c)` (6.6).
    #[inline(always)]
    fn apply<S: Simd>(&self, v: &mut Mat, c: &Mat, n: usize, r: &mut Mat) {
        self.conv.run_from::<S>(c, n, r, false);
        for i in 0..self.dim {
            let vi = &mut v.row_mut(i)[..n];
            let ri = &r.row(i)[..n];
            if self.shift {
                let si = &r.row(self.dim + i)[..n];
                for t in 0..n {
                    vi[t] = vi[t] * ri[t] + si[t];
                }
            } else {
                vi.iter_mut().zip(ri).for_each(|(v, r)| *v *= *r);
            }
        }
    }
}

struct Layer {
    conv: Conv,
    mixin: Conv,
    layer1x1: Option<Conv>,
    head1x1: Option<Conv>,
    film: [Option<Film>; 8],
    act: Activation,
    secondary: Activation,
}

struct Array {
    channels: usize,
    bottleneck: usize,
    m: usize,
    ho: usize,
    hc: usize,
    h: usize,
    cond: usize,
    gating: Gating,
    rechannel: Conv,
    layers: Vec<Layer>,
    head: Conv,
}

/// Scratch blocks of one WaveNet.
#[derive(Default)]
struct Scratch {
    x: Mat,
    u: Mat,
    u2: Mat,
    v: Mat,
    p: Mat,
    q: Mat,
    a: Mat,
    e: Mat,
    r: Mat,
    fr: Mat,
    acc: Mat,
    hout: Mat,
    py: Mat,
    py2: Mat,
}

struct WaveNet {
    cond: Option<Box<Engine>>,
    arrays: Vec<Array>,
    post: Option<(Activation, Vec<Conv>)>,
    head_scale: f32,
    out_ch: usize,
    s: Scratch,
    out: Mat,
}

impl WaveNet {
    fn build(spec: &WaveNetSpec) -> WaveNet {
        let arrays = spec
            .arrays
            .iter()
            .map(|a| Array {
                channels: a.channels,
                bottleneck: a.bottleneck,
                m: a.m,
                ho: a.ho,
                hc: a.hc,
                h: a.h,
                cond: a.cond,
                gating: a.gating,
                rechannel: Conv::from_spec(&a.rechannel),
                layers: a
                    .layers
                    .iter()
                    .map(|l| Layer {
                        conv: Conv::from_spec(&l.conv),
                        mixin: Conv::from_spec(&l.mixin),
                        layer1x1: l.layer1x1.as_ref().map(Conv::from_spec),
                        head1x1: l.head1x1.as_ref().map(Conv::from_spec),
                        film: std::array::from_fn(|s| {
                            l.film[s].as_ref().map(|f| Film { shift: f.shift, dim: f.dim, conv: Conv::from_spec(&f.conv) })
                        }),
                        act: l.act,
                        secondary: l.secondary,
                    })
                    .collect(),
                head: Conv::from_spec(&a.head),
            })
            .collect();
        WaveNet {
            cond: spec.condition.as_ref().map(|c| Box::new(Engine::build_net(c))),
            arrays,
            post: spec.post_head.as_ref().map(|p| (p.act, p.convs.iter().map(Conv::from_spec).collect())),
            head_scale: spec.head_scale,
            out_ch: spec.out_channels(),
            s: Scratch::default(),
            out: Mat::default(),
        }
    }

    fn convs_mut(&mut self, f: &mut dyn FnMut(&mut Conv)) {
        for a in &mut self.arrays {
            f(&mut a.rechannel);
            for l in &mut a.layers {
                f(&mut l.conv);
                f(&mut l.mixin);
                if let Some(c) = &mut l.layer1x1 {
                    f(c);
                }
                if let Some(c) = &mut l.head1x1 {
                    f(c);
                }
                for s in l.film.iter_mut().flatten() {
                    f(&mut s.conv);
                }
            }
            f(&mut a.head);
        }
        if let Some((_, convs)) = &mut self.post {
            for c in convs {
                f(c);
            }
        }
    }

    /// Row counts of the scratch blocks: (u, v, p, a, e, r, fr, acc, hout, py).
    fn scratch_rows(&self) -> [usize; 10] {
        let cond = self.cond.as_ref().map(|c| c.out_channels()).unwrap_or(1);
        let mut m = [1usize; 10];
        for a in &self.arrays {
            m[0] = m[0].max(a.channels);
            m[1] = m[1].max(a.channels).max(a.cond).max(cond);
            m[2] = m[2].max(a.m);
            m[3] = m[3].max(a.bottleneck);
            m[4] = m[4].max(a.ho);
            m[5] = m[5].max(a.channels);
            for l in &a.layers {
                for f in l.film.iter().flatten() {
                    m[6] = m[6].max(f.conv.out);
                }
            }
            m[7] = m[7].max(a.hc);
            m[8] = m[8].max(a.h);
            m[9] = m[9].max(a.h);
        }
        if let Some((_, convs)) = &self.post {
            for c in convs {
                m[9] = m[9].max(c.inp).max(c.out);
            }
        }
        m
    }

    fn footprint(&mut self, max_frames: usize) -> u64 {
        let stride = stride_for(max_frames) as u64;
        let r = self.scratch_rows();
        // x, u, u2, v, p, q, a, e, r, fr, acc, hout, py, py2, out
        let rows = 1 + 2 * r[0] + r[1] + 2 * r[2] + r[3] + r[4] + r[5] + r[6] + r[7] + r[8] + 2 * r[9] + self.out_ch;
        let mut n = rows as u64 * stride;
        self.convs_mut(&mut |c| n = n.saturating_add(c.footprint(max_frames)));
        if let Some(c) = &mut self.cond {
            n = n.saturating_add(c.footprint(max_frames));
        }
        n
    }

    fn prepare(&mut self, max_frames: usize) {
        let stride = stride_for(max_frames);
        if let Some(c) = &mut self.cond {
            c.prepare(max_frames);
        }
        self.convs_mut(&mut |c| c.prepare(stride, max_frames));
        let r = self.scratch_rows();
        self.s = Scratch {
            x: Mat::alloc(1, stride),
            u: Mat::alloc(r[0], stride),
            u2: Mat::alloc(r[0], stride),
            v: Mat::alloc(r[1], stride),
            p: Mat::alloc(r[2], stride),
            q: Mat::alloc(r[2], stride),
            a: Mat::alloc(r[3], stride),
            e: Mat::alloc(r[4], stride),
            r: Mat::alloc(r[5], stride),
            fr: Mat::alloc(r[6], stride),
            acc: Mat::alloc(r[7], stride),
            hout: Mat::alloc(r[8], stride),
            py: Mat::alloc(r[9], stride),
            py2: Mat::alloc(r[9], stride),
        };
        self.out = Mat::alloc(self.out_ch, stride);
    }

    fn reset(&mut self) {
        if let Some(c) = &mut self.cond {
            c.reset();
        }
        self.convs_mut(&mut |c| c.reset());
    }

    #[inline(always)]
    fn run<S: Simd>(&mut self, x: &[f32]) {
        let n = x.len();
        let WaveNet { cond, arrays, post, head_scale, s, out, .. } = self;
        let Scratch { x: xm, u, u2, v, p, q, a, e, r, fr, acc, hout, py, py2 } = s;
        xm.row_mut(0)[..n].copy_from_slice(x);
        // 1. conditioning: the nested model's output, else [x].
        let c: &Mat = match cond {
            Some(eng) => {
                eng.run(x);
                eng.out()
            }
            None => xm,
        };
        // 2.–3. the layer arrays; h starts at zero, s = [x].
        for (ai, arr) in arrays.iter_mut().enumerate() {
            if ai == 0 {
                arr.rechannel.run_from::<S>(xm, n, u, false);
                for i in 0..arr.hc {
                    acc.row_mut(i)[..n].fill(0.0);
                }
            } else {
                arr.rechannel.run_from::<S>(u, n, u2, false);
                std::mem::swap(u, u2);
                acc.copy_rows(hout, arr.hc, n);
            }
            let Array { channels, bottleneck, m, ho, cond: cond_rows, gating, layers, head, .. } = arr;
            for l in layers.iter_mut() {
                layer::<S>(l, *gating, *channels, *bottleneck, *m, *ho, *cond_rows, n, u, c, v, p, q, a, e, r, fr, acc);
            }
            head.run::<S>(acc, n, hout, false);
        }
        // 4.–5. head_scale, then the post-stack head.
        let h = arrays.last().map(|a| a.h).unwrap_or(1);
        let hs = *head_scale;
        match post {
            None => {
                for i in 0..h {
                    let (o, s) = (&mut out.row_mut(i)[..n], &hout.row(i)[..n]);
                    o.iter_mut().zip(s).for_each(|(o, s)| *o = hs * *s);
                }
            }
            Some((f, convs)) => {
                for i in 0..h {
                    let (o, s) = (&mut py.row_mut(i)[..n], &hout.row(i)[..n]);
                    o.iter_mut().zip(s).for_each(|(o, s)| *o = hs * *s);
                }
                for conv in convs.iter_mut() {
                    for i in 0..conv.inp {
                        act::apply_to(*f, &py.row(i)[..n], &mut py2.row_mut(i)[..n]);
                    }
                    conv.run::<S>(py2, n, py, false);
                }
                out.row_mut(0)[..n].copy_from_slice(&py.row(0)[..n]);
            }
        }
    }
}

/// `Layer(u, c, acc)` of 6.6 over a block.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn layer<S: Simd>(
    l: &mut Layer,
    gating: Gating,
    ch: usize,
    b: usize,
    m: usize,
    ho: usize,
    cond: usize,
    n: usize,
    u: &mut Mat,
    c: &Mat,
    v: &mut Mat,
    p: &mut Mat,
    q: &mut Mat,
    a: &mut Mat,
    e: &mut Mat,
    r: &mut Mat,
    fr: &mut Mat,
    acc: &mut Mat,
) {
    use config::*;
    // 1. p = conv(F0(u)), then F1.
    match &l.film[CONV_PRE] {
        Some(f) => {
            v.copy_rows(u, ch, n);
            f.apply::<S>(v, c, n, fr);
            l.conv.run::<S>(v, n, p, false);
        }
        None => l.conv.run::<S>(u, n, p, false),
    }
    if let Some(f) = &l.film[CONV_POST] {
        f.apply::<S>(p, c, n, fr);
    }
    // 2. q = mixin(F2(c)), then F3; 3. z = F4(p + q).
    let mix_src: &Mat = match &l.film[MIXIN_PRE] {
        Some(f) => {
            v.copy_rows(c, cond, n);
            f.apply::<S>(v, c, n, fr);
            v
        }
        None => c,
    };
    match &l.film[MIXIN_POST] {
        Some(f) => {
            l.mixin.run_from::<S>(mix_src, n, q, false);
            f.apply::<S>(q, c, n, fr);
            p.add_rows(q, m, n);
        }
        None => l.mixin.run_from::<S>(mix_src, n, p, true),
    }
    if let Some(f) = &l.film[ACT_PRE] {
        f.apply::<S>(p, c, n, fr);
    }
    // 4. activation into a (B rows), then F5.
    match gating {
        Gating::None => {
            for i in 0..b {
                act::apply_to(l.act, &p.row(i)[..n], &mut a.row_mut(i)[..n]);
            }
        }
        Gating::Gated => {
            for i in 0..b {
                let (zi, zg) = p.two_rows(i, b + i);
                act::apply(l.act, &mut zi[..n]);
                act::apply(l.secondary, &mut zg[..n]);
                let ai = &mut a.row_mut(i)[..n];
                for t in 0..n {
                    ai[t] = zi[t] * zg[t];
                }
            }
        }
        Gating::Blended => {
            for i in 0..b {
                let (zi, zg) = p.two_rows(i, b + i);
                let ai = &mut a.row_mut(i)[..n];
                act::apply_to(l.act, &zi[..n], ai);
                act::apply(l.secondary, &mut zg[..n]);
                for t in 0..n {
                    let alpha = zg[t];
                    ai[t] = alpha * ai[t] + (1.0 - alpha) * zi[t];
                }
            }
        }
    }
    if let Some(f) = &l.film[ACT_POST] {
        f.apply::<S>(a, c, n, fr);
    }
    // 5. head contribution.
    match &l.head1x1 {
        Some(h1) => match &l.film[HEAD1X1_POST] {
            Some(f) => {
                h1.run_from::<S>(a, n, e, false);
                f.apply::<S>(e, c, n, fr);
                acc.add_rows(e, ho, n);
            }
            None => h1.run_from::<S>(a, n, acc, true),
        },
        None => acc.add_rows(a, b, n),
    }
    // 6. residual (site 6 applies only in blended mode).
    if let Some(l1) = &l.layer1x1 {
        match (&l.film[LAYER1X1_POST], gating) {
            (Some(f), Gating::Blended) => {
                l1.run_from::<S>(a, n, r, false);
                f.apply::<S>(r, c, n, fr);
                u.add_rows(r, ch, n);
            }
            _ => l1.run_from::<S>(a, n, u, true),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// LSTM (6.7)

struct LstmLayer {
    inp: usize,
    /// Column-major `W`: row `k` holds the 4N gate weights of input `k` of `[v; h]`.
    wt: Vec<f32>,
    offs: Vec<usize>,
    b: Vec<f32>,
    h0: Vec<f32>,
    c0: Vec<f32>,
    h: Vec<f32>,
    c: Vec<f32>,
}

struct Lstm {
    n: usize,
    layers: Vec<LstmLayer>,
    hw: Vec<f32>,
    hb: f32,
    gates: Vec<f32>,
    z: Vec<f32>,
    th: Vec<f32>,
    out: Mat,
}

impl Lstm {
    fn build(spec: &LstmSpec) -> Lstm {
        let n = spec.hidden;
        let layers = spec
            .layers
            .iter()
            .map(|l| {
                let cols = l.inp + n;
                let mut wt = vec![0.0f32; cols * 4 * n];
                for r in 0..4 * n {
                    for k in 0..cols {
                        wt[k * 4 * n + r] = l.w[r * cols + k];
                    }
                }
                LstmLayer {
                    inp: l.inp,
                    wt,
                    offs: (0..cols).map(|k| k * 4 * n).collect(),
                    b: l.b.clone(),
                    h0: l.h0.clone(),
                    c0: l.c0.clone(),
                    h: l.h0.clone(),
                    c: l.c0.clone(),
                }
            })
            .collect();
        Lstm {
            n,
            layers,
            hw: spec.hw.clone(),
            hb: spec.hb,
            gates: touched(4 * n),
            z: touched(2 * n + 1),
            th: touched(n),
            out: Mat::default(),
        }
    }

    fn reset(&mut self) {
        for l in &mut self.layers {
            l.h.copy_from_slice(&l.h0);
            l.c.copy_from_slice(&l.c0);
        }
    }

    #[inline(always)]
    fn run<S: Simd>(&mut self, x: &[f32]) {
        let n = self.n;
        let Lstm { layers, hw, hb, gates, z, th, out, .. } = self;
        let y = out.row_mut(0);
        for (t, &xt) in x.iter().enumerate() {
            for li in 0..layers.len() {
                let (done, rest) = layers.split_at_mut(li);
                let l = &mut rest[0];
                let inp = l.inp;
                if li == 0 {
                    z[0] = xt;
                } else {
                    z[..n].copy_from_slice(&done[li - 1].h);
                }
                z[inp..inp + n].copy_from_slice(&l.h);
                // γ = b + Σ_k W[·][k]·[v; h]_k: one row of 4N lanes, the inputs as the terms.
                gates.copy_from_slice(&l.b);
                S::mac_rows(gates, 4 * n, 1, 4 * n, true, &[], &z[..inp + n], &l.wt, &l.offs);
                let (ifg, rest) = gates.split_at_mut(2 * n);
                let (gg, o) = rest.split_at_mut(n);
                act::apply(Activation::Sigmoid, ifg);
                act::apply(Activation::Tanh, gg);
                act::apply(Activation::Sigmoid, o);
                let (ig, fg) = ifg.split_at(n);
                for j in 0..n {
                    l.c[j] = fg[j] * l.c[j] + ig[j] * gg[j];
                }
                act::apply_to(Activation::Tanh, &l.c, th);
                for j in 0..n {
                    l.h[j] = o[j] * th[j];
                }
            }
            let h = &layers.last().expect("num_layers >= 1").h;
            let mut acc = *hb;
            for j in 0..n {
                acc += hw[j] * h[j];
            }
            y[t] = acc;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Engine

enum Kind {
    WaveNet(Box<WaveNet>),
    Lstm(Box<Lstm>),
}

pub(crate) struct Engine {
    kind: Kind,
    avx2: bool,
}

fn stride_for(max_frames: usize) -> usize {
    max_frames.max(1).div_ceil(8) * 8
}

impl Engine {
    pub(crate) fn build(spec: &ModelSpec) -> Engine {
        Engine::build_net(&spec.net)
    }

    fn build_net(net: &Net) -> Engine {
        #[cfg(target_arch = "x86_64")]
        let avx2 = crate::kernels::Avx2::available();
        #[cfg(not(target_arch = "x86_64"))]
        let avx2 = false;
        match net {
            Net::WaveNet(w) => Engine { kind: Kind::WaveNet(Box::new(WaveNet::build(w))), avx2 },
            Net::Lstm(l) => Engine { kind: Kind::Lstm(Box::new(Lstm::build(l))), avx2 },
            Net::Container(last) => Engine::build_net(last),
        }
    }

    /// Use the portable kernels even when AVX2 is available (tests compare both).
    #[cfg(test)]
    pub(crate) fn force_portable(&mut self) {
        self.avx2 = false;
        if let Kind::WaveNet(w) = &mut self.kind {
            if let Some(c) = &mut w.cond {
                c.force_portable();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn uses_avx2(&self) -> bool {
        self.avx2
    }

    fn out_channels(&self) -> usize {
        match &self.kind {
            Kind::WaveNet(w) => w.out_ch,
            Kind::Lstm(_) => 1,
        }
    }

    /// Floats the buffers take for this block size.
    pub(crate) fn footprint(&mut self, max_frames: usize) -> u64 {
        match &mut self.kind {
            Kind::WaveNet(w) => w.footprint(max_frames),
            Kind::Lstm(l) => (l.n as u64) * 8 + stride_for(max_frames) as u64,
        }
    }

    /// Allocate for blocks of up to `max_frames` (halved while the memory budget is exceeded);
    /// returns the block size actually prepared.
    pub(crate) fn prepare(&mut self, max_frames: usize) -> usize {
        let mut mf = max_frames.max(1);
        while mf > 1 && self.footprint(mf) > ENGINE_BUDGET {
            mf /= 2;
        }
        self.prepare_exact(mf);
        mf
    }

    fn prepare_exact(&mut self, max_frames: usize) {
        match &mut self.kind {
            Kind::WaveNet(w) => w.prepare(max_frames),
            Kind::Lstm(l) => l.out = Mat::alloc(1, stride_for(max_frames)),
        }
    }

    pub(crate) fn reset(&mut self) {
        match &mut self.kind {
            Kind::WaveNet(w) => w.reset(),
            Kind::Lstm(l) => l.reset(),
        }
    }

    /// Run a block (`x.len()` ≤ the prepared block size); the output is in `self.out_mat()`.
    fn run(&mut self, x: &[f32]) {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: `avx2` is set only when AVX2 and FMA were detected at run time.
            unsafe { self.run_avx2(x) };
            return;
        }
        self.run_generic::<Portable>(x);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn run_avx2(&mut self, x: &[f32]) {
        self.run_generic::<crate::kernels::Avx2>(x);
    }

    #[inline(always)]
    fn run_generic<S: Simd>(&mut self, x: &[f32]) {
        match &mut self.kind {
            Kind::WaveNet(w) => w.run::<S>(x),
            Kind::Lstm(l) => l.run::<S>(x),
        }
    }

    /// The output block of the last run (`out_channels` rows).
    #[inline(always)]
    fn out(&self) -> &Mat {
        match &self.kind {
            Kind::WaveNet(w) => &w.out,
            Kind::Lstm(l) => &l.out,
        }
    }

    /// Top-level mono model: `y = model(x)` for one block (`x.len()` ≤ prepared block size).
    pub(crate) fn process(&mut self, x: &[f32], y: &mut [f32]) {
        let n = x.len().min(y.len());
        self.run(&x[..n]);
        y[..n].copy_from_slice(&self.out().row(0)[..n]);
    }
}
