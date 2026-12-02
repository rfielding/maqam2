//! The `.nam` file format: members, configurations, validation, bounds and weight order
//! (nam.md 6.1–6.5, 6.7–6.9, 6.11). Exact tier: the same files are accepted and rejected, with
//! the same category prefixes, as every other implementation.
//!
//! The result is a [`ModelSpec`]: the model's structure with every convolution's weights in the
//! reference layout (`w[o][j][k]` at `o·ipg·K + j·K + k`, then the biases). Both the optimized
//! engine and the test reference are built from it.

use crate::json::{Number, Value};
use crate::{Architecture, LoadError, LoadErrorKind};

/// nam.md 6.11 bounds.
pub const MAX_WEIGHTS: u64 = 8_388_608;
pub const MAX_CHANNELS: u64 = 4096;
pub const MAX_KERNEL: u64 = 4096;
pub const MAX_DILATION: u64 = 65_536;
pub const MAX_COUNT: u64 = 1024;
/// 6.11: the top-level model is depth 0, each `condition_dsp` or submodel adds 1; depth 5 fails.
pub const MAX_NESTING: usize = 4;
pub const MAX_FLOATS: u64 = 67_108_864;
pub const DEFAULT_SAMPLE_RATE: f64 = 48_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activation {
    Tanh,
    Relu,
    Sigmoid,
    LeakyRelu(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gating {
    None,
    Gated,
    Blended,
}

/// `Conv(in, out, K, d, groups, bias?)` (6.3).
#[derive(Clone, Debug)]
pub struct ConvSpec {
    pub inp: usize,
    pub out: usize,
    pub k: usize,
    pub d: usize,
    pub groups: usize,
    pub has_bias: bool,
    /// `out·(inp/groups)·k` weights, PyTorch order.
    pub w: Vec<f32>,
    /// `out` biases when `has_bias`.
    pub b: Vec<f32>,
}

impl ConvSpec {
    fn shape(inp: usize, out: usize, k: usize, d: usize, groups: usize, has_bias: bool) -> Self {
        ConvSpec { inp, out, k, d, groups, has_bias, w: Vec::new(), b: Vec::new() }
    }
    pub fn ipg(&self) -> usize {
        self.inp / self.groups
    }
    pub fn opg(&self) -> usize {
        self.out / self.groups
    }
    /// Weights this conv consumes (6.3).
    pub fn count(&self) -> u64 {
        let w = (self.out as u64).saturating_mul(self.ipg() as u64).saturating_mul(self.k as u64);
        w.saturating_add(if self.has_bias { self.out as u64 } else { 0 })
    }
    /// Floats of input history it keeps: `(K−1)·d` frames of `inp` rows.
    pub fn history(&self) -> u64 {
        ((self.k as u64 - 1).saturating_mul(self.d as u64)).saturating_mul(self.inp as u64)
    }
    fn fill(&mut self, cur: &mut Cursor) {
        let nw = self.out * self.ipg() * self.k;
        self.w = cur.take(nw).to_vec();
        self.b = if self.has_bias { cur.take(self.out).to_vec() } else { Vec::new() };
    }
}

/// One FiLM site (6.4): `F(v)_i = v_i · r_i (+ r_{dim+i})`, `r = conv(c)`.
#[derive(Clone, Debug)]
pub struct FilmSpec {
    pub shift: bool,
    pub dim: usize,
    pub conv: ConvSpec,
}

/// FiLM site indices (6.4 order).
pub const CONV_PRE: usize = 0;
pub const CONV_POST: usize = 1;
pub const MIXIN_PRE: usize = 2;
pub const MIXIN_POST: usize = 3;
pub const ACT_PRE: usize = 4;
pub const ACT_POST: usize = 5;
pub const LAYER1X1_POST: usize = 6;
pub const HEAD1X1_POST: usize = 7;
const FILM_KEYS: [&str; 8] = [
    "conv_pre_film",
    "conv_post_film",
    "input_mixin_pre_film",
    "input_mixin_post_film",
    "activation_pre_film",
    "activation_post_film",
    "layer1x1_post_film",
    "head1x1_post_film",
];

#[derive(Clone, Debug)]
pub struct LayerSpec {
    pub conv: ConvSpec,
    pub mixin: ConvSpec,
    pub layer1x1: Option<ConvSpec>,
    pub head1x1: Option<ConvSpec>,
    pub film: [Option<FilmSpec>; 8],
    pub act: Activation,
    pub secondary: Activation,
}

#[derive(Clone, Debug)]
pub struct ArraySpec {
    pub input_size: usize,
    pub cond: usize,
    pub channels: usize,
    pub bottleneck: usize,
    /// `M`: `B` without gating, `2B` gated or blended.
    pub m: usize,
    /// Head 1×1 output width (default `C`).
    pub ho: usize,
    /// Head-contribution width: `HO` with an active head 1×1, else `B`.
    pub hc: usize,
    /// Layer-head width.
    pub h: usize,
    pub gating: Gating,
    pub rechannel: ConvSpec,
    pub layers: Vec<LayerSpec>,
    pub head: ConvSpec,
}

#[derive(Clone, Debug)]
pub struct PostHead {
    pub act: Activation,
    pub convs: Vec<ConvSpec>,
}

#[derive(Clone, Debug)]
pub struct WaveNetSpec {
    pub condition: Option<Box<Net>>,
    pub arrays: Vec<ArraySpec>,
    pub post_head: Option<PostHead>,
    pub head_scale: f32,
}

impl WaveNetSpec {
    /// Output channels: 1 with a post-stack head, else the last array's `H`.
    pub fn out_channels(&self) -> usize {
        match &self.post_head {
            Some(_) => 1,
            None => self.arrays.last().map(|a| a.h).unwrap_or(1),
        }
    }

    /// Every conv in weight order (6.5).
    fn convs_mut(&mut self, f: &mut dyn FnMut(&mut ConvSpec)) {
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
        if let Some(p) = &mut self.post_head {
            for c in &mut p.convs {
                f(c);
            }
        }
    }

    fn convs(&self) -> Vec<&ConvSpec> {
        let mut v = Vec::new();
        for a in &self.arrays {
            v.push(&a.rechannel);
            for l in &a.layers {
                v.push(&l.conv);
                v.push(&l.mixin);
                if let Some(c) = &l.layer1x1 {
                    v.push(c);
                }
                if let Some(c) = &l.head1x1 {
                    v.push(c);
                }
                for s in l.film.iter().flatten() {
                    v.push(&s.conv);
                }
            }
            v.push(&a.head);
        }
        if let Some(p) = &self.post_head {
            for c in &p.convs {
                v.push(c);
            }
        }
        v
    }

    fn weight_count(&mut self) -> u64 {
        let mut n: u64 = 1; // head_scale
        self.convs_mut(&mut |c| n = n.saturating_add(c.count()));
        n
    }
}

#[derive(Clone, Debug)]
pub struct LstmLayerSpec {
    pub inp: usize,
    /// `4N·(inp+N)`, row-major: row = gate row, column = index into `[x; h_prev]`.
    pub w: Vec<f32>,
    pub b: Vec<f32>,
    pub h0: Vec<f32>,
    pub c0: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct LstmSpec {
    pub hidden: usize,
    pub layers: Vec<LstmLayerSpec>,
    pub hw: Vec<f32>,
    pub hb: f32,
}

#[derive(Clone, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum Net {
    WaveNet(WaveNetSpec),
    Lstm(LstmSpec),
    /// A SlimmableContainer: only its last submodel runs (6.8).
    Container(Box<Net>),
}

impl Net {
    pub fn out_channels(&self) -> usize {
        match self {
            Net::WaveNet(w) => w.out_channels(),
            Net::Lstm(_) => 1,
            Net::Container(last) => last.out_channels(),
        }
    }

    /// 6.10 (informative).
    pub fn receptive_field(&self) -> u64 {
        match self {
            // 6.10: the nested model's receptive field taken literally (an LSTM gives 0 + …)
            Net::WaveNet(w) => {
                let mut rf = match &w.condition {
                    Some(c) => c.receptive_field(),
                    None => 1,
                };
                for a in &w.arrays {
                    for l in &a.layers {
                        rf += (l.conv.k as u64 - 1) * l.conv.d as u64;
                    }
                    rf += a.head.k as u64 - 1;
                }
                if let Some(p) = &w.post_head {
                    for c in &p.convs {
                        rf += c.k as u64 - 1;
                    }
                }
                rf
            }
            Net::Lstm(_) => 0,
            // 6.10: a container's is its last submodel's
            Net::Container(last) => last.receptive_field(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModelSpec {
    pub architecture: Architecture,
    pub sample_rate: f64,
    pub net: Net,
}

impl ModelSpec {
    pub fn architecture(&self) -> Architecture {
        self.architecture
    }
    pub fn receptive_field(&self) -> u64 {
        self.net.receptive_field()
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing helpers

struct Cursor<'a> {
    w: &'a [f32],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> &'a [f32] {
        let s = &self.w[self.pos..self.pos + n];
        self.pos += n;
        s
    }
}

fn parse_err(detail: impl std::fmt::Display) -> LoadError {
    LoadError::parse(detail)
}

/// Get a member, treating `null` as absent.
fn opt<'a>(o: &'a Value, key: &str) -> Option<&'a Value> {
    match o.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => Some(v),
    }
}

fn req<'a>(o: &'a Value, key: &str, ctx: &str) -> Result<&'a Value, LoadError> {
    match o.get(key) {
        None => Err(parse_err(format!("missing field `{key}` in {ctx}"))),
        Some(Value::Null) => Err(parse_err(format!("field `{key}` in {ctx} is null"))),
        Some(v) => Ok(v),
    }
}

/// A count, width, size, kernel, dilation or group (6.2): a JSON integer literal (an optional
/// `-` and digits; `16.0` and `1.6e1` are not integers) with a non-negative value.
fn as_uint(v: &Value, key: &str, ctx: &str) -> Result<u64, LoadError> {
    match v {
        Value::Number(Number { value, integer: true }) if *value >= 0.0 => {
            Ok(if *value >= u64::MAX as f64 { u64::MAX } else { *value as u64 })
        }
        _ => Err(parse_err(format!(
            "field `{key}` in {ctx} must be a non-negative integer, found {}",
            v.type_name()
        ))),
    }
}

fn as_number(v: &Value, key: &str, ctx: &str) -> Result<f64, LoadError> {
    match v {
        Value::Number(n) => Ok(n.value),
        _ => Err(parse_err(format!("field `{key}` in {ctx} must be a number, found {}", v.type_name()))),
    }
}

fn as_bool(v: &Value, key: &str, ctx: &str) -> Result<bool, LoadError> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(parse_err(format!("field `{key}` in {ctx} must be a boolean, found {}", v.type_name()))),
    }
}

/// A dimension: ≥ 1 (zero → parse error, 6.11) and at most `max` (→ too large).
fn dim(v: u64, what: &str, max: u64) -> Result<usize, LoadError> {
    if v == 0 {
        return Err(parse_err(format!("{what} must be at least 1 (zero dimension)")));
    }
    if v > max {
        return Err(LoadError::too_large(format!("{what} {v} > {max}")));
    }
    Ok(v as usize)
}

fn req_dim(o: &Value, key: &str, ctx: &str, max: u64) -> Result<usize, LoadError> {
    let v = as_uint(req(o, key, ctx)?, key, ctx)?;
    dim(v, &format!("{key} of {ctx}"), max)
}

fn opt_dim(o: &Value, key: &str, ctx: &str, max: u64, default: usize) -> Result<usize, LoadError> {
    match opt(o, key) {
        None => Ok(default),
        Some(v) => dim(as_uint(v, key, ctx)?, &format!("{key} of {ctx}"), max),
    }
}

/// Group count: must be ≥ 1 and divide both dimensions (6.4); checked by [`check_groups`].
fn opt_groups(o: &Value, key: &str, ctx: &str) -> Result<u64, LoadError> {
    match opt(o, key) {
        None => Ok(1),
        Some(v) => as_uint(v, key, ctx),
    }
}

/// A derived check of 6.4: a group count must be ≥ 1 and divide both dimensions of its conv; a
/// group count of 0 gets this message with `(0)` (it is not a zero dimension of 6.11).
fn check_groups(out: usize, inp: usize, groups: u64) -> Result<usize, LoadError> {
    if groups == 0 || out as u64 % groups != 0 || inp as u64 % groups != 0 {
        return Err(LoadError::feature(format!(
            "grouped conv: out ({out}) and in ({inp}) must both be divisible by groups ({groups})"
        )));
    }
    Ok(groups as usize)
}

/// The shape (type) check of an activation (6.1): a string, or an object with a string `type`
/// and an optional numeric `negative_slope` (`null` is not numeric); anything else is
/// `unsupported model feature: activation: {json}`.
fn activation_shape(v: &Value) -> Result<(&str, Option<f32>), LoadError> {
    let unsupported = || LoadError::feature(format!("activation: {}", v.to_json()));
    match v {
        Value::String(s) => Ok((s.as_str(), None)),
        Value::Object(_) => {
            let name = match v.get("type") {
                Some(Value::String(s)) => s.as_str(),
                _ => return Err(unsupported()),
            };
            let slope = match v.get("negative_slope") {
                None => None,
                Some(Value::Number(n)) => Some(n.value as f32),
                Some(_) => return Err(unsupported()),
            };
            Ok((name, slope))
        }
        _ => Err(unsupported()),
    }
}

/// The value check of an activation: its name (6.1).
fn activation_named(name: &str, slope: Option<f32>) -> Result<Activation, LoadError> {
    match name {
        "Tanh" => Ok(Activation::Tanh),
        "ReLU" => Ok(Activation::Relu),
        "Sigmoid" => Ok(Activation::Sigmoid),
        "LeakyReLU" => Ok(Activation::LeakyRelu(slope.unwrap_or(0.01))),
        other => Err(LoadError::new(
            LoadErrorKind::Activation,
            format!("unsupported activation function: \"{other}\""),
        )),
    }
}

/// An activation (6.1): a name, or `{"type": name, "negative_slope"?: number}`.
pub fn parse_activation(v: &Value) -> Result<Activation, LoadError> {
    let (name, slope) = activation_shape(v)?;
    activation_named(name, slope)
}

/// The entries of a per-layer field: one value for all `n` layers, or a list of exactly `n`
/// (another length is a wrong type).
fn per_layer(v: &Value, key: &str, ctx: &str, n: usize) -> Result<Vec<Value>, LoadError> {
    match v.array_len() {
        Some(len) => {
            if len != n {
                return Err(parse_err(format!("field `{key}` in {ctx} has {len} entries for {n} layers")));
            }
            Ok((0..n).map(|i| v.array_elem(i).unwrap_or(Value::Null)).collect())
        }
        None => Ok(vec![v.clone(); n]),
    }
}

/// Per-layer activations: every entry's shape, then every entry's name (`null` entries mean
/// `Sigmoid` when `null_is_sigmoid`, for `secondary_activation`).
fn per_layer_activations(v: &Value, key: &str, ctx: &str, n: usize, null_is_sigmoid: bool) -> Result<Vec<Activation>, LoadError> {
    let entries = per_layer(v, key, ctx, n)?;
    let mut shapes = Vec::with_capacity(n);
    for e in &entries {
        shapes.push(if null_is_sigmoid && e.is_null() { None } else { Some(activation_shape(e)?) });
    }
    shapes
        .into_iter()
        .map(|s| match s {
            None => Ok(Activation::Sigmoid),
            Some((name, slope)) => activation_named(name, slope),
        })
        .collect()
}

/// A gating mode's value check (6.4).
fn gating_named(s: &str) -> Result<Gating, LoadError> {
    match s {
        "none" => Ok(Gating::None),
        "gated" => Ok(Gating::Gated),
        "blended" => Ok(Gating::Blended),
        other => Err(LoadError::feature(format!("gating_mode \"{other}\""))),
    }
}

// ---------------------------------------------------------------------------------------------
// Top level

/// Parse and validate a whole `.nam` document (6.2) into a [`ModelSpec`].
pub fn parse_model(v: &Value) -> Result<ModelSpec, LoadError> {
    let (architecture, sample_rate, net, _floats) = parse_net(v, 0, true)?;
    Ok(ModelSpec { architecture, sample_rate, net })
}

/// The floats bound of 6.11, checked on one model's total (its own plus the models nested in
/// it) once its config has passed every other check, before its weight count.
fn check_floats(floats: u64) -> Result<(), LoadError> {
    if floats > MAX_FLOATS {
        return Err(LoadError::too_large(format!(
            "weights, histories and scratch need {floats} floats, more than {MAX_FLOATS}"
        )));
    }
    Ok(())
}

/// One `.nam` object (top level, a `condition_dsp`, or a submodel), checked in the order of
/// 6.11 "Order of checks": the top-level members `version`, `architecture` (type), `config`
/// (type), `weights` (type, bound, finiteness), `sample_rate`; the architecture name; then the
/// config. `top`: its output is the model's output (must be mono). Returns the model's total of
/// floats (weights, histories, scratch, with every nested model's).
fn parse_net(v: &Value, depth: usize, top: bool) -> Result<(Architecture, f64, Net, u64), LoadError> {
    let ctx = if depth == 0 { "the model" } else { "a nested model" };
    if !matches!(v, Value::Object(_)) {
        return Err(parse_err(format!("{ctx} must be a JSON object, found {}", v.type_name())));
    }
    match req(v, "version", ctx)? {
        Value::String(_) => {}
        other => return Err(parse_err(format!("field `version` must be a string, found {}", other.type_name()))),
    }
    let arch = match req(v, "architecture", ctx)? {
        Value::String(s) => s.clone(),
        other => {
            return Err(parse_err(format!("field `architecture` must be a string, found {}", other.type_name())))
        }
    };
    let config = req(v, "config", ctx)?;
    if !matches!(config, Value::Object(_)) {
        return Err(parse_err(format!("field `config` must be an object, found {}", config.type_name())));
    }
    let weights = parse_weights(req(v, "weights", ctx)?)?;
    // 6.2: any number is accepted without validation and kept as a binary64.
    let sample_rate = match opt(v, "sample_rate") {
        None => DEFAULT_SAMPLE_RATE,
        Some(x) => as_number(x, "sample_rate", ctx)?,
    };
    let (architecture, (net, floats)) = match arch.as_str() {
        "WaveNet" => (Architecture::WaveNet, parse_wavenet(config, &weights, depth, top)?),
        "LSTM" => (Architecture::Lstm, parse_lstm(config, &weights)?),
        "SlimmableContainer" => (Architecture::SlimmableContainer, parse_container(config, depth, top)?),
        other => {
            return Err(LoadError::new(
                LoadErrorKind::Architecture,
                format!("unsupported model architecture: \"{other}\""),
            ))
        }
    };
    Ok((architecture, sample_rate, net, floats))
}

/// The `weights` member: an array of numbers, each rounded binary64 → binary32 and finite (6.1).
fn parse_weights(v: &Value) -> Result<Vec<f32>, LoadError> {
    let nums: &[Number] = match v {
        Value::Numbers(n) => n,
        Value::Array(_) => return Err(parse_err("field `weights` must be an array of numbers")),
        other => return Err(parse_err(format!("field `weights` must be an array, found {}", other.type_name()))),
    };
    if nums.len() as u64 > MAX_WEIGHTS {
        return Err(LoadError::too_large(format!("{} weights > {MAX_WEIGHTS}", nums.len())));
    }
    let mut out = Vec::with_capacity(nums.len());
    for n in nums {
        let w = n.value as f32;
        if !w.is_finite() {
            return Err(parse_err("weight out of range"));
        }
        out.push(w);
    }
    Ok(out)
}

fn check_count(expected: u64, found: usize) -> Result<(), LoadError> {
    if expected > MAX_WEIGHTS {
        return Err(LoadError::too_large(format!("config implies {expected} weights > {MAX_WEIGHTS}")));
    }
    if expected != found as u64 {
        return Err(LoadError::new(
            LoadErrorKind::WeightCount,
            format!("weight count mismatch: config implies {expected} weights, file has {found}"),
        ));
    }
    Ok(())
}

/// The depth bound a nested model meets when its field is reached (6.11: the top-level model is
/// depth 0, each `condition_dsp` or submodel adds 1; four nested levels load, five do not).
fn check_nesting(depth: usize) -> Result<(), LoadError> {
    if depth + 1 > MAX_NESTING {
        return Err(LoadError::too_large(format!("models nested deeper than {MAX_NESTING}")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// SlimmableContainer (6.8)

fn parse_container(cfg: &Value, depth: usize, top: bool) -> Result<(Net, u64), LoadError> {
    let ctx = "SlimmableContainer config";
    let subs = req(cfg, "submodels", ctx)?;
    let n = subs
        .array_len()
        .ok_or_else(|| parse_err(format!("field `submodels` must be an array, found {}", subs.type_name())))?;
    for i in 0..n {
        match subs.array_ref(i) {
            Some(Value::Object(_)) => {}
            Some(other) => return Err(parse_err(format!("submodel {i} must be an object, found {}", other.type_name()))),
            None => return Err(parse_err(format!("submodel {i} must be an object, found a number"))),
        }
    }
    if n == 0 {
        return Err(LoadError::feature("empty SlimmableContainer"));
    }
    if n as u64 > MAX_COUNT {
        return Err(LoadError::too_large(format!("{n} submodels > {MAX_COUNT}")));
    }
    // 6.8: the ascending order of max_value is not checked, only that each is a number.
    let mut total: u64 = 0;
    let mut last = None;
    for i in 0..n {
        let sctx = format!("submodel {i}");
        let s = subs.array_ref(i).expect("checked above");
        as_number(req(s, "max_value", &sctx)?, "max_value", &sctx)?;
        let m = req(s, "model", &sctx)?;
        check_nesting(depth)?;
        let (_, _, net, floats) = parse_net(m, depth + 1, top)?;
        total = total.saturating_add(floats);
        last = Some(net);
    }
    check_floats(total)?;
    Ok((Net::Container(Box::new(last.expect("n > 0"))), total))
}

// ---------------------------------------------------------------------------------------------
// LSTM (6.7)

fn parse_lstm(cfg: &Value, weights: &[f32]) -> Result<(Net, u64), LoadError> {
    let ctx = "LSTM config";
    let input_size = as_uint(req(cfg, "input_size", ctx)?, "input_size", ctx)?;
    dim(input_size, "input_size of LSTM config", u64::MAX)?;
    if input_size != 1 {
        return Err(LoadError::feature("LSTM input_size != 1"));
    }
    let n = req_dim(cfg, "hidden_size", ctx, MAX_CHANNELS)?;
    let layers = req_dim(cfg, "num_layers", ctx, MAX_COUNT)?;
    let mut expected: u64 = 0;
    for l in 0..layers {
        let inp = if l == 0 { 1 } else { n } as u64;
        let n = n as u64;
        expected += 4 * n * (inp + n) + 4 * n + n + n;
    }
    expected += n as u64 + 1;
    // States h, c per layer, and the 4N gate scratch.
    let total = expected.saturating_add((layers as u64) * (2 * n as u64)).saturating_add(4 * n as u64);
    check_floats(total)?;
    check_count(expected, weights.len())?;
    let mut cur = Cursor { w: weights, pos: 0 };
    let mut ls = Vec::with_capacity(layers);
    for l in 0..layers {
        let inp = if l == 0 { 1 } else { n };
        ls.push(LstmLayerSpec {
            inp,
            w: cur.take(4 * n * (inp + n)).to_vec(),
            b: cur.take(4 * n).to_vec(),
            h0: cur.take(n).to_vec(),
            c0: cur.take(n).to_vec(),
        });
    }
    let hw = cur.take(n).to_vec();
    let hb = cur.take(1)[0];
    Ok((Net::Lstm(LstmSpec { hidden: n, layers: ls, hw, hb }), total))
}

// ---------------------------------------------------------------------------------------------
// WaveNet (6.4, 6.5, 6.9)

/// A WaveNet config, in the order of 6.11 "Order of checks": its fields in the order 6.4 lists
/// them (`layers` with every layer-array's fields, `head`, `head_scale`, `in_channels`,
/// `condition_dsp`), each field's presence and type, then its zero and too-large checks, then
/// its value checks; then the derived checks (the `condition_dsp` channel match of 6.9, the head
/// carry, the group counts, the mono output); then the floats bound; then the weight count.
fn parse_wavenet(cfg: &Value, weights: &[f32], depth: usize, top: bool) -> Result<(Net, u64), LoadError> {
    let ctx = "WaveNet config";
    // layers
    let layers_v = req(cfg, "layers", ctx)?;
    let n_arrays = layers_v
        .array_len()
        .ok_or_else(|| parse_err(format!("field `layers` must be an array, found {}", layers_v.type_name())))?;
    for i in 0..n_arrays {
        match layers_v.array_ref(i) {
            Some(Value::Object(_)) => {}
            Some(other) => return Err(parse_err(format!("layer-array {i} must be an object, found {}", other.type_name()))),
            None => return Err(parse_err(format!("layer-array {i} must be an object, found a number"))),
        }
    }
    if n_arrays == 0 {
        return Err(parse_err("field `layers` must hold at least one layer array (zero dimension)"));
    }
    if n_arrays as u64 > MAX_COUNT {
        return Err(LoadError::too_large(format!("{n_arrays} layer arrays > {MAX_COUNT}")));
    }
    let has_condition = opt(cfg, "condition_dsp").is_some();
    let mut fields: Vec<ArrayFields> = Vec::with_capacity(n_arrays);
    for i in 0..n_arrays {
        let o = layers_v.array_ref(i).expect("checked above");
        let prev_channels = fields.last().map(|a| a.channels);
        fields.push(parse_array(o, i, prev_channels, has_condition)?);
    }
    let last_h = fields.last().expect("at least one array").h;

    // head (the post-stack head)
    let post_head = match opt(cfg, "head") {
        None => None,
        Some(h) => Some(parse_post_head(h, last_h)?),
    };

    // head_scale (its value unused: the scale is the last weight)
    as_number(req(cfg, "head_scale", ctx)?, "head_scale", ctx)?;

    // in_channels
    if let Some(ic) = opt(cfg, "in_channels") {
        if as_uint(ic, "in_channels", ctx)? != 1 {
            return Err(LoadError::feature("in_channels != 1"));
        }
    }

    // condition_dsp: the depth bound, then the nested model completely
    let mut nested_floats: u64 = 0;
    let condition = match opt(cfg, "condition_dsp") {
        None => None,
        Some(c) => {
            check_nesting(depth)?;
            let (_, _, net, floats) = parse_net(c, depth + 1, false)?;
            nested_floats = floats;
            Some(Box::new(net))
        }
    };

    // Derived checks.
    if let Some(c) = &condition {
        let m = c.out_channels();
        for (i, a) in fields.iter().enumerate() {
            if a.cond != m {
                return Err(LoadError::feature(format!(
                    "condition_size of layer-array {i} ({}) != condition_dsp output channels ({m})",
                    a.cond
                )));
            }
        }
    }
    for i in 1..fields.len() {
        let (hc, ph) = (fields[i].hc(), fields[i - 1].h);
        if hc != ph {
            return Err(LoadError::feature(format!(
                "layer-array head-carry width mismatch: layer-array {i} head contribution width {hc} != layer-array {} head width {ph}",
                i - 1
            )));
        }
    }
    let mut arrays: Vec<ArraySpec> = Vec::with_capacity(n_arrays);
    for a in &fields {
        arrays.push(build_array(a)?);
    }
    if top && post_head.is_none() && last_h != 1 {
        return Err(LoadError::feature(format!(
            "top-level WaveNet must be mono-output, but produces {last_h} channels (a multi-channel WaveNet is only valid as a nested condition_dsp)"
        )));
    }

    let mut spec = WaveNetSpec { condition, arrays, post_head, head_scale: 0.0 };
    let expected = spec.weight_count();
    let total = nested_floats.saturating_add(expected).saturating_add(wavenet_state_floats(&spec));
    check_floats(total)?;
    check_count(expected, weights.len())?;

    let mut cur = Cursor { w: weights, pos: 0 };
    spec.convs_mut(&mut |c| c.fill(&mut cur));
    spec.head_scale = cur.take(1)[0];
    debug_assert_eq!(cur.pos, weights.len());
    Ok((Net::WaveNet(spec), total))
}

/// Histories (every conv's `(K−1)·d·in`) plus scratch (6.11 "Floats of a built model": per
/// layer-array `input_size + C + 2M + B + HO + HC + H` plus `R` of each active FiLM site; per
/// post-stack head conv its `cout`).
fn wavenet_state_floats(spec: &WaveNetSpec) -> u64 {
    let mut n: u64 = 0;
    for c in spec.convs() {
        n = n.saturating_add(c.history());
    }
    for a in &spec.arrays {
        let mut s = (a.input_size + a.channels + 2 * a.m + a.bottleneck + a.ho + a.hc + a.h) as u64;
        if let Some(l) = a.layers.first() {
            for f in l.film.iter().flatten() {
                s += f.conv.out as u64;
            }
        }
        n = n.saturating_add(s);
    }
    if let Some(p) = &spec.post_head {
        for c in &p.convs {
            n = n.saturating_add(c.out as u64);
        }
    }
    n
}

/// The post-stack head, its fields as 6.5 lists them: `channels`, `out_channels` (must be 1),
/// `kernel_sizes` (at least one, each ≥ 1), `activation`.
fn parse_post_head(h: &Value, cin0: usize) -> Result<PostHead, LoadError> {
    let ctx = "the post-stack head";
    if !matches!(h, Value::Object(_)) {
        return Err(parse_err(format!("field `head` must be an object or null, found {}", h.type_name())));
    }
    let channels = req_dim(h, "channels", ctx, MAX_CHANNELS)?;
    let out_channels = as_uint(req(h, "out_channels", ctx)?, "out_channels", ctx)?;
    if out_channels != 1 {
        return Err(LoadError::feature(format!("post-stack head out_channels ({out_channels}) != 1")));
    }
    let ks_v = req(h, "kernel_sizes", ctx)?;
    let nk = ks_v
        .array_len()
        .ok_or_else(|| parse_err(format!("field `kernel_sizes` in {ctx} must be an array")))?;
    let mut raw = Vec::with_capacity(nk.min(MAX_COUNT as usize + 1));
    for i in 0..nk {
        raw.push(as_uint(&ks_v.array_elem(i).unwrap_or(Value::Null), "kernel_sizes", ctx)?);
    }
    if nk == 0 {
        return Err(parse_err("the post-stack head needs at least one kernel (zero dimension)"));
    }
    if nk as u64 > MAX_COUNT {
        return Err(LoadError::too_large(format!("{nk} post-head convs > {MAX_COUNT}")));
    }
    let mut kernels = Vec::with_capacity(nk);
    for k in raw {
        kernels.push(dim(k, "post-stack head kernel", MAX_KERNEL)?);
    }
    let act = parse_activation(req(h, "activation", ctx)?)?;
    let convs = kernels
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let cin = if i == 0 { cin0 } else { channels };
            let cout = if i + 1 == nk { 1 } else { channels };
            ConvSpec::shape(cin, cout, k, 1, 1, true)
        })
        .collect();
    Ok(PostHead { act, convs })
}

/// The fields of one layer-array as given (6.4), before the derived checks.
struct ArrayFields {
    input_size: usize,
    cond: usize,
    channels: usize,
    bottleneck: usize,
    dilations: Vec<usize>,
    kernels: Vec<usize>,
    acts: Vec<Activation>,
    gating: Gating,
    secondary: Vec<Activation>,
    groups_input: u64,
    groups_mixin: u64,
    h: usize,
    kh: usize,
    head_bias: bool,
    l1_active: bool,
    l1_groups: u64,
    h1_active: bool,
    ho: usize,
    h1_groups: u64,
    /// Active FiLM sites: `(shift, groups)`.
    film: [Option<(bool, u64)>; 8],
}

impl ArrayFields {
    /// `M`: `B` without gating, `2B` gated or blended.
    fn m(&self) -> usize {
        match self.gating {
            Gating::None => self.bottleneck,
            Gating::Gated | Gating::Blended => 2 * self.bottleneck,
        }
    }
    /// `HC`: `HO` with an active head 1×1, else `B`.
    fn hc(&self) -> usize {
        if self.h1_active {
            self.ho
        } else {
            self.bottleneck
        }
    }
}

/// One layer-array's fields in the order of 6.4's table, each its presence and type, then its
/// zero and too-large checks, then its value checks. `has_condition`: the config has a
/// `condition_dsp` (then `condition_size` is matched against it by a derived check).
fn parse_array(o: &Value, i: usize, prev_channels: Option<usize>, has_condition: bool) -> Result<ArrayFields, LoadError> {
    let ctx_s = format!("layer-array {i}");
    let ctx = ctx_s.as_str();
    if !matches!(o, Value::Object(_)) {
        return Err(parse_err(format!("{ctx} must be an object, found {}", o.type_name())));
    }

    // input_size
    let input_size = as_uint(req(o, "input_size", ctx)?, "input_size", ctx)?;
    dim(input_size, &format!("input_size of {ctx}"), u64::MAX)?;
    let expected_in = prev_channels.unwrap_or(1);
    if input_size != expected_in as u64 {
        return Err(LoadError::feature(format!(
            "input_size of layer-array {i} ({input_size}) != {expected_in}"
        )));
    }
    let input_size = input_size as usize;

    // condition_size
    let cond = req_dim(o, "condition_size", ctx, MAX_CHANNELS)?;
    if !has_condition && cond != 1 {
        return Err(LoadError::feature(format!("condition_size of layer-array {i} ({cond}) != 1")));
    }

    let channels = req_dim(o, "channels", ctx, MAX_CHANNELS)?;
    let bottleneck = opt_dim(o, "bottleneck", ctx, MAX_CHANNELS, channels)?;

    // dilations: an array of integers; then non-empty, at most 1024, entries 1..=65536
    let dil_v = req(o, "dilations", ctx)?;
    let n = dil_v
        .array_len()
        .ok_or_else(|| parse_err(format!("field `dilations` in {ctx} must be an array")))?;
    let mut raw = Vec::with_capacity(n.min(MAX_COUNT as usize + 1));
    for j in 0..n {
        raw.push(as_uint(&dil_v.array_elem(j).unwrap_or(Value::Null), "dilations", ctx)?);
    }
    if n == 0 {
        return Err(parse_err(format!("field `dilations` in {ctx} is empty (zero dimension)")));
    }
    if n as u64 > MAX_COUNT {
        return Err(LoadError::too_large(format!("{n} layers in {ctx} > {MAX_COUNT}")));
    }
    let mut dilations = Vec::with_capacity(n);
    for d in raw {
        dilations.push(dim(d, &format!("dilation of {ctx}"), MAX_DILATION)?);
    }

    // kernel_size / kernel_sizes: exactly one of the two; either holds a scalar or a list of n
    let kv = match (opt(o, "kernel_size"), opt(o, "kernel_sizes")) {
        (Some(_), Some(_)) => return Err(parse_err(format!("{ctx} has both `kernel_size` and `kernel_sizes`"))),
        (None, None) => return Err(parse_err(format!("{ctx} needs `kernel_size` or `kernel_sizes`"))),
        (Some(v), None) | (None, Some(v)) => v,
    };
    let mut raw = Vec::with_capacity(n);
    for x in per_layer(kv, "kernel_size", ctx, n)? {
        raw.push(as_uint(&x, "kernel_size", ctx)?);
    }
    let mut kernels = Vec::with_capacity(n);
    for k in raw {
        kernels.push(dim(k, &format!("kernel size of {ctx}"), MAX_KERNEL)?);
    }

    // activation
    let acts = per_layer_activations(req(o, "activation", ctx)?, "activation", ctx, n, false)?;

    // gating_mode (then gated, ignored when gating_mode is present)
    let gating = match opt(o, "gating_mode") {
        Some(g) => {
            let entries = per_layer(g, "gating_mode", ctx, n)?;
            let mut names = Vec::with_capacity(n);
            for e in &entries {
                match e {
                    Value::String(s) => names.push(s.as_str()),
                    other => {
                        return Err(parse_err(format!(
                            "field `gating_mode` in {ctx} must be a string, found {}",
                            other.type_name()
                        )))
                    }
                }
            }
            let modes = names.iter().map(|s| gating_named(s)).collect::<Result<Vec<_>, _>>()?;
            if modes.iter().any(|m| *m != modes[0]) {
                return Err(LoadError::feature("mixed gating modes"));
            }
            modes[0]
        }
        None => match opt(o, "gated") {
            Some(g) if as_bool(g, "gated", ctx)? => Gating::Gated,
            _ => Gating::None,
        },
    };

    // secondary_activation (null entries mean Sigmoid; checked even when unused)
    let secondary = match opt(o, "secondary_activation") {
        None => vec![Activation::Sigmoid; n],
        Some(v) => per_layer_activations(v, "secondary_activation", ctx, n, true)?,
    };

    // group counts (their divisibility is a derived check)
    let groups_input = opt_groups(o, "groups_input", ctx)?;
    let groups_mixin = opt_groups(o, "groups_input_mixin", ctx)?;

    // layer head: `head` {out_channels, kernel_size (both required), bias}, else head_size/head_bias
    let (h, kh, head_bias) = match opt(o, "head") {
        Some(hv) => {
            if !matches!(hv, Value::Object(_)) {
                return Err(parse_err(format!("field `head` in {ctx} must be an object, found {}", hv.type_name())));
            }
            let hctx = format!("the head of {ctx}");
            let h = req_dim(hv, "out_channels", &hctx, MAX_CHANNELS)?;
            let kh = req_dim(hv, "kernel_size", &hctx, MAX_KERNEL)?;
            let bias = match opt(hv, "bias") {
                None => true,
                Some(b) => as_bool(b, "bias", &hctx)?,
            };
            (h, kh, bias)
        }
        None => {
            let h = req_dim(o, "head_size", ctx, MAX_CHANNELS)?;
            let bias = match opt(o, "head_bias") {
                None => false,
                Some(b) => as_bool(b, "head_bias", ctx)?,
            };
            (h, 1, bias)
        }
    };

    // layer1x1 / head1x1: absent and null are the defaults; an object takes the default of each
    // field it omits; any other value, false included, is a wrong type
    let (l1_active, l1_groups) = match opt(o, "layer1x1") {
        None => (true, 1),
        Some(v) => {
            if !matches!(v, Value::Object(_)) {
                return Err(parse_err(format!("field `layer1x1` in {ctx} must be an object, found {}", v.type_name())));
            }
            let active = match opt(v, "active") {
                None => true,
                Some(a) => as_bool(a, "active", "layer1x1")?,
            };
            (active, opt_groups(v, "groups", "layer1x1")?)
        }
    };
    let (h1_active, ho, h1_groups) = match opt(o, "head1x1") {
        None => (false, channels, 1),
        Some(v) => {
            if !matches!(v, Value::Object(_)) {
                return Err(parse_err(format!("field `head1x1` in {ctx} must be an object, found {}", v.type_name())));
            }
            let active = match opt(v, "active") {
                None => false,
                Some(a) => as_bool(a, "active", "head1x1")?,
            };
            let ho = opt_dim(v, "out_channels", "head1x1", MAX_CHANNELS, channels)?;
            (active, ho, opt_groups(v, "groups", "head1x1")?)
        }
    };

    // FiLM sites
    let mut film: [Option<(bool, u64)>; 8] = [None; 8];
    for (s, key) in FILM_KEYS.iter().enumerate() {
        film[s] = match o.get(key) {
            None | Some(Value::Null) | Some(Value::Bool(false)) => None,
            Some(v @ Value::Object(_)) => {
                let active = match opt(v, "active") {
                    None => true,
                    Some(a) => as_bool(a, "active", key)?,
                };
                let shift = match opt(v, "shift") {
                    None => true,
                    Some(a) => as_bool(a, "shift", key)?,
                };
                let groups = opt_groups(v, "groups", key)?;
                if active {
                    Some((shift, groups))
                } else {
                    None
                }
            }
            Some(other) => {
                return Err(parse_err(format!(
                    "field `{key}` in {ctx} must be an object, false or null, found {}",
                    other.type_name()
                )))
            }
        };
    }

    Ok(ArrayFields {
        input_size,
        cond,
        channels,
        bottleneck,
        dilations,
        kernels,
        acts,
        gating,
        secondary,
        groups_input,
        groups_mixin,
        h,
        kh,
        head_bias,
        l1_active,
        l1_groups,
        h1_active,
        ho,
        h1_groups,
        film,
    })
}

/// The group-count derived checks of one layer-array, then its conv shapes (6.4, 6.5).
fn build_array(a: &ArrayFields) -> Result<ArraySpec, LoadError> {
    let (channels, bottleneck, cond, ho) = (a.channels, a.bottleneck, a.cond, a.ho);
    let m = a.m();
    let hc = a.hc();
    let dims = [channels, m, cond, m, m, bottleneck, channels, ho];

    let g_in = check_groups(m, channels, a.groups_input)?;
    let g_mix = check_groups(m, cond, a.groups_mixin)?;
    let g_l1 = if a.l1_active { check_groups(channels, bottleneck, a.l1_groups)? } else { 1 };
    let g_h1 = if a.h1_active { check_groups(ho, bottleneck, a.h1_groups)? } else { 1 };
    let mut film_groups = [1usize; 8];
    for s in 0..8 {
        if let Some((shift, g)) = a.film[s] {
            let r = if shift { 2 * dims[s] } else { dims[s] };
            film_groups[s] = check_groups(r, cond, g)?;
        }
    }

    let n = a.dilations.len();
    let mut layers = Vec::with_capacity(n);
    for l in 0..n {
        let film: [Option<FilmSpec>; 8] = std::array::from_fn(|s| {
            a.film[s].map(|(shift, _)| {
                let r = if shift { 2 * dims[s] } else { dims[s] };
                FilmSpec { shift, dim: dims[s], conv: ConvSpec::shape(cond, r, 1, 1, film_groups[s], true) }
            })
        });
        layers.push(LayerSpec {
            conv: ConvSpec::shape(channels, m, a.kernels[l], a.dilations[l], g_in, true),
            mixin: ConvSpec::shape(cond, m, 1, 1, g_mix, false),
            layer1x1: a.l1_active.then(|| ConvSpec::shape(bottleneck, channels, 1, 1, g_l1, true)),
            head1x1: a.h1_active.then(|| ConvSpec::shape(bottleneck, ho, 1, 1, g_h1, true)),
            film,
            act: a.acts[l],
            secondary: a.secondary[l],
        });
    }

    Ok(ArraySpec {
        input_size: a.input_size,
        cond,
        channels,
        bottleneck,
        m,
        ho,
        hc,
        h: a.h,
        gating: a.gating,
        rechannel: ConvSpec::shape(a.input_size, channels, 1, 1, 1, false),
        layers,
        head: ConvSpec::shape(hc, a.h, a.kh, 1, 1, a.head_bias),
    })
}
