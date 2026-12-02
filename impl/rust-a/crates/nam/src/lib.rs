//! maqam-nam (impl/rust-a): the NAM model file format and its inference (`spec/behavior/nam.md`
//! section 6, with the model-side parts of 7.1–7.2). No dependencies; written from the
//! specification alone. The `nam` commands, the cache, downloads and TONE3000 are not here
//! (maqam-services / maqam-live).
//!
//! # Public API (what `maqam-dsp`, `maqam-services` and `maqam-live` call)
//!
//! ```text
//! let mut model = maqam_nam::Model::from_bytes(&bytes)?;  // parse, validate, build, pre-touch
//! model.sample_rate();       // f64, the expected input rate (6.2); `{}` prints "48000", "44100"
//! model.architecture();      // WaveNet | Lstm | SlimmableContainer (top level)
//! model.receptive_field();   // samples (6.10, informative)
//! model.prepare(64);         // optional, not real time: re-allocate for another block size
//! model.reset();             // real time: histories to zero, LSTM states to h0/c0
//! model.process(&x, &mut y);                    // real time: y = model(x), raw
//! model.process_live(&dry, gain, &mut m);       // real time: m = clamp(model(dry·gain), −1, 1)
//! maqam_nam::could_not_load_message(path, &e);  // "NAM could not load {path}: {e}; use a supported A1/A2 .nam file"
//! maqam_nam::loaded_message(path, rate);        // "NAM input amp loaded ← {path} ({rate} Hz model; …)"
//! ```
//!
//! * [`Model::from_bytes`] does everything that is not real time: the 64 MiB bound, JSON parsing,
//!   validation with the exact error texts of nam.md 6.1–6.11 ([`LoadError`]'s `Display` is the
//!   `{err}` of `NAM could not load {path}: {err}; …`; [`LoadError::kind`] its category),
//!   building every buffer for [`DEFAULT_MAX_FRAMES`] frames per block, and the pre-touch of
//!   nam.md 7.1 (1024 zero samples, then a reset, every buffer written once). The returned model
//!   can be sent to the audio thread as it is (`Model: Send`), e.g. inside `SetNamModel`.
//! * [`Model::process`] / [`Model::process_live`] / [`Model::reset`] never allocate, free, lock,
//!   block or make a system call. Any length is accepted (processed internally in chunks of at
//!   most [`Model::max_frames`]); when the input and output lengths differ only the common prefix
//!   is processed. The output does not depend on the chunking beyond f32 rounding (6.6).
//! * The model knows nothing about routes, `enabled`, meters or bypass: the caller forms `dry` by
//!   route, applies `gain` (or calls `process_live`), clamps, and keeps running the model while
//!   bypassed so its state stays current (7.2, signal-chain.md 4.2 steps 4–6). No resampling, DC
//!   blocker, loudness normalization or calibration from metadata (6.2): the model runs at the
//!   device rate whatever `sample_rate` says.
//! * Dropping a `Model` frees memory: the audio thread hands a replaced model back to a non-real-
//!   time thread to drop (7.1).
//! * **Call it once per block, not once per frame.** The cost is per call plus per frame: the
//!   bench model takes about 44 µs for one 64-frame call but about 790 µs for 64 one-frame calls.
//!   nam.md 7.2 allows block-wise inference. When gain or route change inside a block (a timeline
//!   row reached at some frame), form `dry[i]·gain_i` per frame into a buffer, call
//!   [`Model::process`] once for the block, and clamp each output to [−1, 1] (what
//!   `process_live` does with a constant gain).
//!
//! Inference is the comparable tier (README "three tiers"): f32, block-wise, channel-major
//! buffers, one multiply-accumulate kernel per conv group over the block's frames (AVX2+FMA,
//! two output rows at a time, selected at run time on x86_64; portable Rust otherwise), dilation
//! histories in rings, branch-free vectorizable `exp`/`tanh`/`sigmoid` (a few ulp). The structure,
//! stage order, activations, gating, FiLM and heads are the reference's. Measured against an f64
//! transcription of the reference (tests): about −135 dB RMS error re the output (criterion
//! −60 dB), and the vectors C1–C12 within 1e-6 both sample by sample and as one buffer, so the
//! vectors are kept as tests rather than replaced. Bench model (standard-width A2-field WaveNet in
//! a SlimmableContainer, 64 frames at 48 kHz): about 44 µs median, 60 µs max per block on a
//! performance core (deadline 1333 µs).
//!
//! # Traceability
//!
//! | Registry id / spec section | Realized by | Tests |
//! |---|---|---|
//! | nam.md 6.1 numbers (binary64 → binary32, `weight out of range`) | `json::Parser::number`, `config::parse_weights` | `nam_c13_rejections` |
//! | nam.md 6.1 activations | `config::parse_activation`, `act` | `act_accuracy`, `validation_messages`, `nam_c7_*` |
//! | nam.md 6.2 top level, sample rate (any number, SHORT64), ignored members | `config::parse_net` | `nam_c1_minimal_wavenet`, `nam_c4_two_layer_arrays_sample_rate`, `validation_messages`, `nam_6_2_strict_json_and_integer_literals` |
//! | nam.md 6.2 strict RFC 8259 JSON (BOM invalid, last duplicate key wins), nesting limit 128 (127 levels load), integer literals | `json::parse` (`json::NESTING_LIMIT`), `json::Value::get`, `config::as_uint` | `nam_c14_json_nesting_limit`, `nam_6_2_strict_json_and_integer_literals`, `json::tests::deep_nesting_fails_without_overflow` |
//! | nam.md 6.3 Conv primitive | `engine::Conv`, `kernels::Simd::mac_rows` | `nam_c2_*`…`nam_c12_*`, `mac_matches_naive_for_every_shape` |
//! | nam.md 6.4 WaveNet configuration and its messages | `config::parse_wavenet`, `config::parse_array`, `config::build_array`, `config::parse_post_head` | `nam_c1_*`…`nam_c12_*`, `nam_c13_rejections`, `validation_messages`, `nam_6_4_field_rules` |
//! | nam.md 6.5 weight order and count | `config::WaveNetSpec::convs_mut`, `config::check_count` | `nam_c1_*`…`nam_c12_*`, `nam_c13_rejections` |
//! | nam.md 6.6 WaveNet forward pass | `engine::WaveNet::run`, `engine::layer` | `nam_c1_*`…`nam_c12_*`, `comparable_a1_standard_shape`, `comparable_a2_every_feature`, `block_size_and_kernel_independence` |
//! | nam.md 6.7 LSTM | `config::parse_lstm`, `engine::Lstm` | `nam_c5_lstm_one_layer`, `nam_c6_lstm_two_layers`, `comparable_lstm` |
//! | nam.md 6.8 SlimmableContainer | `config::parse_container`, `engine::Engine::build_net` | `nam_c11_slimmable_container_runs_last_submodel`, `comparable_a2_every_feature` |
//! | nam.md 6.9 nested condition_dsp | `config::parse_wavenet`, `engine::WaveNet::run` (step 1) | `nam_c10_nested_condition_dsp`, `comparable_wavenet_conditioned_by_lstm_and_plain_gating` |
//! | nam.md 6.10 receptive field | `config::Net::receptive_field`, `Model::receptive_field` | `nam_c4_two_layer_arrays_sample_rate` |
//! | nam.md 6.11 validation and bounds; proof "No input crashes the app" (model files); requirements map row "Model loading" | `config`, `json` (depth limit), `Model::from_bytes` (64 MiB), `engine::Engine::prepare` (memory budget) | `nam_c13_rejections`, `nam_c14_hostile_files_never_crash`, `nam_c14_json_nesting_limit`, `bounds_too_large`, `fuzz_truncations_and_mutations_never_panic`, `json::tests::*` |
//! | nam.md 6.11 floats of a built model (each model's own total) and order of checks | `config::parse_net`, `config::parse_wavenet` (fields, then derived checks, floats, weight count), `config::check_floats`, `config::check_nesting` | `nam_6_11_order_of_checks`, `nam_6_11_floats_per_model` |
//! | nam.md 6.12 the bench capture `patches/bench-a2.nam` | `Model::from_bytes` (loaded, never regenerated) | `nam_6_12_bench_capture`, `bench_a2_block_time` (ignored) |
//! | nam.md 7.1 built off the audio thread, pre-touched, then reset | `Model::from_bytes`, `Model::prepare`, `engine::touched` | `prepare_pretouches_and_resets` |
//! | nam.md 7.2 per frame: model always runs, `clamp(model(dry·gain), −1, 1)` | `Model::process_live` | `process_live_gain_and_clamp` |
//! | nam.md 1.3/1.4/2.4 load texts (`NAM could not load …`, `NAM input amp loaded ← …`) | `could_not_load_message`, `loaded_message` | `load_message_texts` |
//! | markdown `comparison` (NAM error ≥ 60 dB below the output RMS) | `engine` (vs `reference`, tests only) | `comparable_*` |
//! | markdown `bounds` (a capture ≤ 64 MiB) | `Model::from_bytes` | `nam_c14_hostile_files_never_crash` |
//! | proofs "The audio callback never blocks", "The audio thread never waits on the kernel" (NAM part); requirements map row "Real time" | `Model::process*` (no allocation), `engine::touched` | `process_does_not_allocate`, `prepare_pretouches_and_resets` |
//! | proof "No missed audio deadline" (NAM share) | `kernels::Avx2`, `engine` | `bench_a2_block_time` (ignored: `cargo test -p maqam-nam --release -- --ignored --nocapture bench`) |

mod act;
mod config;
mod engine;
mod json;
mod kernels;

#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;

use std::fmt;

/// Block size the model is prepared for by [`Model::from_bytes`].
pub const DEFAULT_MAX_FRAMES: usize = 256;
/// The largest `.nam` file accepted (nam.md 2.3, 6.11): 64 MiB.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// Zero samples the builder runs before handing a model over (nam.md 7.1).
pub const PRETOUCH_SAMPLES: usize = 1024;

/// The category of a load failure (nam.md 6.11). The `Display` of [`LoadError`] is
/// `{category}{detail}`; the category prefix is exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadErrorKind {
    /// `failed to parse .nam JSON: …`
    Parse,
    /// `unsupported model architecture: "{a}"`
    Architecture,
    /// `unsupported model feature: …`
    Feature,
    /// `unsupported activation function: "{name}"`
    Activation,
    /// `weight count mismatch: config implies {expected} weights, file has {found}`
    WeightCount,
    /// `model config dimensions are too large to be valid…`
    TooLarge,
}

/// Why a `.nam` file did not build. `to_string()` is the exact `{err}` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    kind: LoadErrorKind,
    message: String,
}

impl LoadError {
    pub(crate) fn new(kind: LoadErrorKind, message: String) -> Self {
        LoadError { kind, message }
    }
    pub(crate) fn parse(detail: impl fmt::Display) -> Self {
        Self::new(LoadErrorKind::Parse, format!("failed to parse .nam JSON: {detail}"))
    }
    pub(crate) fn feature(detail: impl fmt::Display) -> Self {
        Self::new(LoadErrorKind::Feature, format!("unsupported model feature: {detail}"))
    }
    pub(crate) fn too_large(detail: impl fmt::Display) -> Self {
        Self::new(
            LoadErrorKind::TooLarge,
            format!("model config dimensions are too large to be valid: {detail}"),
        )
    }
    /// The failure's category.
    pub fn kind(&self) -> LoadErrorKind {
        self.kind
    }
    /// The full text (`{category}{detail}`), same as `to_string()`.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LoadError {}

/// The architecture named by the file's top level (nam.md 6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Architecture {
    WaveNet,
    Lstm,
    SlimmableContainer,
}

/// A built NAM model, ready for the audio thread.
pub struct Model {
    architecture: Architecture,
    sample_rate: f64,
    receptive_field: u64,
    engine: engine::Engine,
    /// Scratch for `process_live` (input times gain), `max_frames` long.
    staged: Vec<f32>,
}

impl Model {
    /// Parse, validate and build a `.nam` file (nam.md 6), prepared for
    /// [`DEFAULT_MAX_FRAMES`] and pre-touched (7.1). Not real time.
    pub fn from_bytes(bytes: &[u8]) -> Result<Model, LoadError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(LoadError::too_large(format!(
                "file is {} bytes, more than 64 MiB",
                bytes.len()
            )));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|e| LoadError::parse(format!("file is not UTF-8: {e}")))?;
        let value = json::parse(text).map_err(LoadError::parse)?;
        let spec = config::parse_model(&value)?;
        let mut model = Model {
            architecture: spec.architecture(),
            sample_rate: spec.sample_rate,
            receptive_field: spec.receptive_field(),
            engine: engine::Engine::build(&spec),
            staged: Vec::new(),
        };
        model.prepare(DEFAULT_MAX_FRAMES);
        Ok(model)
    }

    /// The architecture named at the top level.
    pub fn architecture(&self) -> Architecture {
        self.architecture
    }

    /// The model's expected sample rate in Hz: the top-level `sample_rate`, 48000 when absent or
    /// null (6.2). Printed with `{}` it is the shortest decimal (`48000`, `44100`).
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// The receptive field in samples (6.10, informative).
    pub fn receptive_field(&self) -> u64 {
        self.receptive_field
    }

    /// The block size the buffers are allocated for.
    pub fn max_frames(&self) -> usize {
        self.staged.len()
    }

    /// Allocate every buffer for blocks of up to `max_frames` frames (at least 1), run the model
    /// over [`PRETOUCH_SAMPLES`] zero samples so every buffer has been written, then reset.
    /// Allocates: call it off the audio thread, before handing the model over.
    pub fn prepare(&mut self, max_frames: usize) {
        let max_frames = self.engine.prepare(max_frames.max(1));
        self.staged = vec![0.0; max_frames];
        let zeros = vec![0.0f32; max_frames];
        let mut out = vec![0.0f32; max_frames];
        let mut left = PRETOUCH_SAMPLES;
        while left > 0 {
            let n = left.min(max_frames);
            self.engine.process(&zeros[..n], &mut out[..n]);
            left -= n;
        }
        self.reset();
    }

    /// Reset the state: every history to zero, LSTM states to `h0`, `c0` (6.3, 6.7).
    /// Real-time safe.
    pub fn reset(&mut self) {
        self.engine.reset();
    }

    /// Run the model over `input` into `output` (the raw model output, not clamped).
    /// Real-time safe: no allocation, lock or system call.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len().min(output.len());
        let chunk = self.staged.len().max(1);
        let mut start = 0;
        while start < n {
            let end = (start + chunk).min(n);
            self.engine.process(&input[start..end], &mut output[start..end]);
            start = end;
        }
    }

    /// nam.md 7.2 step 2: `output[i] = clamp(model(dry[i] * gain), -1, 1)`. Real-time safe.
    pub fn process_live(&mut self, dry: &[f32], gain: f32, output: &mut [f32]) {
        let n = dry.len().min(output.len());
        let chunk = self.staged.len().max(1);
        let mut start = 0;
        while start < n {
            let end = (start + chunk).min(n);
            let len = end - start;
            for (s, &d) in self.staged[..len].iter_mut().zip(&dry[start..end]) {
                *s = d * gain;
            }
            self.engine.process(&self.staged[..len], &mut output[start..end]);
            for y in &mut output[start..end] {
                // A NaN (never produced by a valid model) becomes silence rather than noise.
                *y = if y.is_nan() { 0.0 } else { y.clamp(-1.0, 1.0) };
            }
            start = end;
        }
    }
}

/// `NAM could not load {subject}: {err}; use a supported A1/A2 .nam file` (nam.md 1.3, 1.4,
/// 2.4 step 3): `subject` is the cache path for a load, the URL for a download. Without the
/// leading `✗ `, which the caller adds where the message is shown (a session load's detail keeps
/// the text and prefixes the whole message, nam.md 1.4).
pub fn could_not_load_message(subject: &str, err: &LoadError) -> String {
    format!("NAM could not load {subject}: {err}; use a supported A1/A2 .nam file")
}

/// `NAM input amp loaded ← {path} ({rate} Hz model; set your audio device to that rate if it
/// sounds wrong)` (nam.md 1.3), `rate` the model's expected rate as the shortest decimal.
pub fn loaded_message(path: &str, sample_rate: f64) -> String {
    format!("NAM input amp loaded ← {path} ({sample_rate} Hz model; set your audio device to that rate if it sounds wrong)")
}

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Model")
            .field("architecture", &self.architecture)
            .field("sample_rate", &self.sample_rate)
            .field("max_frames", &self.max_frames())
            .finish()
    }
}
