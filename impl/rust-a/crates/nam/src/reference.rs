//! The reference algorithm of nam.md 6.3, 6.6–6.9, written as the document states it, one
//! sample at a time, in f64 (tests only). The optimized engine is checked against it.
#![allow(clippy::needless_range_loop)]

use crate::config::*;
use std::collections::VecDeque;

fn act(a: Activation, x: f64) -> f64 {
    match a {
        Activation::Tanh => x.tanh(),
        Activation::Relu => x.max(0.0),
        Activation::Sigmoid => 1.0 / (1.0 + (-x).exp()),
        Activation::LeakyRelu(s) => {
            if x > 0.0 {
                x
            } else {
                s as f64 * x
            }
        }
    }
}

/// 6.3: `y[t][o] = b[o] + Σ_k Σ_j w[o][j][k] · x[t − (K−1−k)·d][g·ipg + j]`.
struct RConv {
    s: ConvSpec,
    /// The last `(K−1)·d` input frames, oldest first.
    hist: VecDeque<Vec<f64>>,
}

impl RConv {
    fn new(s: &ConvSpec) -> RConv {
        let n = (s.k - 1) * s.d;
        RConv { s: s.clone(), hist: (0..n).map(|_| vec![0.0; s.inp]).collect() }
    }

    fn step(&mut self, x: &[f64]) -> Vec<f64> {
        let s = &self.s;
        let (ipg, opg, k, d) = (s.ipg(), s.opg(), s.k, s.d);
        let len = self.hist.len();
        let frame = |back: usize| -> &[f64] {
            if back == 0 {
                x
            } else {
                &self.hist[len - back]
            }
        };
        let mut y = vec![0.0; s.out];
        for (o, yo) in y.iter_mut().enumerate() {
            let g = o / opg;
            let mut acc = if s.has_bias { s.b[o] as f64 } else { 0.0 };
            for kk in 0..k {
                let xf = frame((k - 1 - kk) * d);
                for j in 0..ipg {
                    acc += s.w[o * ipg * k + j * k + kk] as f64 * xf[g * ipg + j];
                }
            }
            *yo = acc;
        }
        if len > 0 {
            self.hist.pop_front();
            self.hist.push_back(x.to_vec());
        }
        y
    }
}

struct RFilm {
    shift: bool,
    dim: usize,
    conv: RConv,
}

impl RFilm {
    fn apply(&mut self, v: &mut [f64], c: &[f64]) {
        let r = self.conv.step(c);
        for i in 0..self.dim {
            v[i] = v[i] * r[i] + if self.shift { r[self.dim + i] } else { 0.0 };
        }
    }
}

fn film(f: &mut Option<RFilm>, v: &mut [f64], c: &[f64]) {
    if let Some(f) = f {
        f.apply(v, c);
    }
}

struct RLayer {
    conv: RConv,
    mixin: RConv,
    layer1x1: Option<RConv>,
    head1x1: Option<RConv>,
    film: [Option<RFilm>; 8],
    act: Activation,
    secondary: Activation,
}

struct RArray {
    b: usize,
    gating: Gating,
    rechannel: RConv,
    layers: Vec<RLayer>,
    head: RConv,
}

impl RArray {
    /// `Array(s, c, hprev)` of 6.6.
    fn step(&mut self, s: &[f64], c: &[f64], hprev: Vec<f64>) -> (Vec<f64>, Vec<f64>) {
        let mut u = self.rechannel.step(s);
        let mut acc = hprev;
        let b = self.b;
        for l in &mut self.layers {
            // 1.
            let mut fu = u.clone();
            film(&mut l.film[CONV_PRE], &mut fu, c);
            let mut p = l.conv.step(&fu);
            film(&mut l.film[CONV_POST], &mut p, c);
            // 2.
            let mut fc = c.to_vec();
            film(&mut l.film[MIXIN_PRE], &mut fc, c);
            let mut q = l.mixin.step(&fc);
            film(&mut l.film[MIXIN_POST], &mut q, c);
            // 3.
            let mut z: Vec<f64> = p.iter().zip(&q).map(|(p, q)| p + q).collect();
            film(&mut l.film[ACT_PRE], &mut z, c);
            // 4.
            let mut a: Vec<f64> = (0..b)
                .map(|i| match self.gating {
                    Gating::None => act(l.act, z[i]),
                    Gating::Gated => act(l.act, z[i]) * act(l.secondary, z[i + b]),
                    Gating::Blended => {
                        let alpha = act(l.secondary, z[i + b]);
                        alpha * act(l.act, z[i]) + (1.0 - alpha) * z[i]
                    }
                })
                .collect();
            film(&mut l.film[ACT_POST], &mut a, c);
            // 5.
            let e = match &mut l.head1x1 {
                Some(h1) => {
                    let mut e = h1.step(&a);
                    film(&mut l.film[HEAD1X1_POST], &mut e, c);
                    e
                }
                None => a.clone(),
            };
            for (x, e) in acc.iter_mut().zip(&e) {
                *x += e;
            }
            // 6.
            if let Some(l1) = &mut l.layer1x1 {
                let mut r = l1.step(&a);
                // Site 6 applies only in blended mode (its weights are consumed regardless).
                if self.gating == Gating::Blended {
                    film(&mut l.film[LAYER1X1_POST], &mut r, c);
                }
                for (x, r) in u.iter_mut().zip(&r) {
                    *x += r;
                }
            }
        }
        (self.head.step(&acc), u)
    }
}

pub struct RWaveNet {
    cond: Option<Box<RNet>>,
    hc0: usize,
    arrays: Vec<RArray>,
    post: Option<(Activation, Vec<RConv>)>,
    head_scale: f64,
}

pub struct RLstm {
    n: usize,
    spec: LstmSpec,
    h: Vec<Vec<f64>>,
    c: Vec<Vec<f64>>,
}

pub enum RNet {
    WaveNet(RWaveNet),
    Lstm(RLstm),
}

impl RNet {
    pub fn new(net: &Net) -> RNet {
        match net {
            Net::Container(last) => RNet::new(last),
            Net::Lstm(l) => RNet::Lstm(RLstm {
                n: l.hidden,
                spec: l.clone(),
                h: l.layers.iter().map(|x| x.h0.iter().map(|&v| v as f64).collect()).collect(),
                c: l.layers.iter().map(|x| x.c0.iter().map(|&v| v as f64).collect()).collect(),
            }),
            Net::WaveNet(w) => RNet::WaveNet(RWaveNet {
                cond: w.condition.as_ref().map(|c| Box::new(RNet::new(c))),
                hc0: w.arrays[0].hc,
                arrays: w
                    .arrays
                    .iter()
                    .map(|a| RArray {
                        b: a.bottleneck,
                        gating: a.gating,
                        rechannel: RConv::new(&a.rechannel),
                        layers: a
                            .layers
                            .iter()
                            .map(|l| RLayer {
                                conv: RConv::new(&l.conv),
                                mixin: RConv::new(&l.mixin),
                                layer1x1: l.layer1x1.as_ref().map(RConv::new),
                                head1x1: l.head1x1.as_ref().map(RConv::new),
                                film: std::array::from_fn(|s| {
                                    l.film[s].as_ref().map(|f| RFilm { shift: f.shift, dim: f.dim, conv: RConv::new(&f.conv) })
                                }),
                                act: l.act,
                                secondary: l.secondary,
                            })
                            .collect(),
                        head: RConv::new(&a.head),
                    })
                    .collect(),
                post: w.post_head.as_ref().map(|p| (p.act, p.convs.iter().map(RConv::new).collect())),
                head_scale: w.head_scale as f64,
            }),
        }
    }

    /// One sample; the output vector (one entry for a top-level model).
    pub fn step(&mut self, x: f64) -> Vec<f64> {
        match self {
            RNet::WaveNet(w) => {
                let c = match &mut w.cond {
                    Some(n) => n.step(x),
                    None => vec![x],
                };
                let mut h = vec![0.0; w.hc0];
                let mut s = vec![x];
                for a in &mut w.arrays {
                    let (h2, s2) = a.step(&s, &c, h);
                    h = h2;
                    s = s2;
                }
                let mut y: Vec<f64> = h.iter().map(|v| w.head_scale * v).collect();
                if let Some((f, convs)) = &mut w.post {
                    for conv in convs {
                        let fy: Vec<f64> = y.iter().map(|&v| act(*f, v)).collect();
                        y = conv.step(&fy);
                    }
                }
                y
            }
            RNet::Lstm(l) => {
                let n = l.n;
                let mut v = vec![x];
                for (li, ls) in l.spec.layers.iter().enumerate() {
                    let h = &mut l.h[li];
                    let c = &mut l.c[li];
                    let cols = ls.inp + n;
                    let vh: Vec<f64> = v.iter().chain(h.iter()).copied().collect();
                    let gamma: Vec<f64> = (0..4 * n)
                        .map(|r| {
                            let mut g = ls.b[r] as f64;
                            for k in 0..cols {
                                g += ls.w[r * cols + k] as f64 * vh[k];
                            }
                            g
                        })
                        .collect();
                    for j in 0..n {
                        let i = act(Activation::Sigmoid, gamma[j]);
                        let f = act(Activation::Sigmoid, gamma[n + j]);
                        let gg = gamma[2 * n + j].tanh();
                        let o = act(Activation::Sigmoid, gamma[3 * n + j]);
                        c[j] = f * c[j] + i * gg;
                        h[j] = o * c[j].tanh();
                    }
                    v = h.clone();
                }
                let mut y = l.spec.hb as f64;
                for j in 0..n {
                    y += l.spec.hw[j] as f64 * v[j];
                }
                vec![y]
            }
        }
    }
}
