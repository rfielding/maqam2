//! Conformance tests of nam.md 11 (C1–C14: model format, rejections, inference), the comparable
//! check against the f64 reference (registry markdown `comparison`), bounds, real-time safety,
//! and the ignored A2 benchmark.

use crate::reference::RNet;
use crate::{config, json, LoadErrorKind, Model};
use std::fmt::Write as _;

// ---------------------------------------------------------------------------------------------
// Builders

/// The input `X` of nam.md 11.
const X: [f32; 16] = [0.5, -0.25, 0.75, 0.1, -0.6, 0.3, 0.0, -0.9, 0.2, 0.4, -0.1, 0.65, -0.35, 0.05, 0.8, -0.5];

/// `W(i) = (2·(i mod 18) − 17) / 40`.
fn wi(i: usize) -> f64 {
    (2.0 * (i % 18) as f64 - 17.0) / 40.0
}

fn weights_w(count: usize) -> String {
    let v: Vec<String> = (0..count).map(|i| format!("{}", wi(i))).collect();
    format!("[{}]", v.join(","))
}

/// A JSON object: `defaults` overridden by `given` (no duplicate keys).
fn obj(defaults: &[(&str, &str)], given: &[(&str, &str)]) -> String {
    let mut members: Vec<(String, String)> = defaults.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    for (k, v) in given {
        match members.iter_mut().find(|(mk, _)| mk == k) {
            Some(m) => m.1 = v.to_string(),
            None => members.push((k.to_string(), v.to_string())),
        }
    }
    let inner: Vec<String> = members.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    format!("{{{}}}", inner.join(","))
}

/// `A1(…)` of nam.md 11.
fn a1(given: &[(&str, &str)]) -> String {
    obj(&[("input_size", "1"), ("condition_size", "1"), ("gated", "false"), ("head_bias", "false")], given)
}

fn wavenet_config(layers: &[String], extra: &[(&str, &str)]) -> String {
    let layers = format!("[{}]", layers.join(","));
    obj(&[("layers", &layers), ("head", "null"), ("head_scale", "1.0")], extra)
}

fn model(arch: &str, config: &str, weights: &str, extra: &[(&str, &str)]) -> String {
    let arch = format!("\"{arch}\"");
    obj(&[("version", "\"0.5.4\""), ("architecture", &arch), ("config", config), ("weights", weights)], extra)
}

fn nums(s: &str) -> Vec<f64> {
    s.split_whitespace().map(|t| t.parse().unwrap()).collect()
}

fn c1() -> String {
    let cfg = wavenet_config(
        &[a1(&[("channels", "1"), ("head_size", "1"), ("kernel_size", "1"), ("dilations", "[1]"), ("activation", "\"ReLU\"")])],
        &[],
    );
    model("WaveNet", &cfg, "[1, 2, 0, 0, 1, 0, 1, 1]", &[])
}

fn c2() -> String {
    let cfg = wavenet_config(
        &[a1(&[
            ("channels", "2"),
            ("head_size", "1"),
            ("kernel_size", "2"),
            ("dilations", "[1,2]"),
            ("activation", "\"Tanh\""),
            ("head_bias", "true"),
        ])],
        &[],
    );
    model("WaveNet", &cfg, &weights_w(42), &[])
}

fn c3() -> String {
    let cfg = wavenet_config(
        &[a1(&[
            ("channels", "1"),
            ("head_size", "1"),
            ("kernel_size", "2"),
            ("dilations", "[1]"),
            ("activation", "\"Tanh\""),
            ("gated", "true"),
        ])],
        &[],
    );
    model("WaveNet", &cfg, &weights_w(13), &[])
}

fn c4() -> String {
    let cfg = wavenet_config(
        &[
            a1(&[("channels", "2"), ("head_size", "1"), ("kernel_size", "3"), ("dilations", "[1,2]"), ("activation", "\"Tanh\"")]),
            a1(&[
                ("input_size", "2"),
                ("channels", "1"),
                ("head_size", "1"),
                ("kernel_size", "2"),
                ("dilations", "[4]"),
                ("activation", "\"Tanh\""),
                ("head_bias", "true"),
            ]),
        ],
        &[],
    );
    model("WaveNet", &cfg, &weights_w(59), &[("sample_rate", "44100")])
}

fn c5() -> String {
    model("LSTM", r#"{"input_size":1,"hidden_size":2,"num_layers":1}"#, &weights_w(39), &[])
}

fn c6() -> String {
    model("LSTM", r#"{"input_size":1,"hidden_size":1,"num_layers":2}"#, &weights_w(30), &[])
}

const C7_ARRAY: &str = r#"{"input_size":1,"condition_size":1,"channels":2,"bottleneck":2,"kernel_sizes":[2,3],"dilations":[1,2],"activation":{"type":"LeakyReLU","negative_slope":0.1},"gating_mode":"blended","secondary_activation":null,"head":{"out_channels":1,"kernel_size":2,"bias":true},"head1x1":{"active":true,"out_channels":2,"groups":1},"layer1x1":{"active":true,"groups":2},"groups_input":2,"groups_input_mixin":1}"#;
const C8_ARRAY: &str = r#"{"input_size":1,"condition_size":1,"channels":2,"bottleneck":1,"kernel_size":2,"dilations":[1],"activation":"ReLU","gating_mode":"gated","head_size":1,"head1x1":{"active":true,"out_channels":1},"conv_pre_film":{"shift":true},"activation_pre_film":{"active":true,"shift":false},"activation_post_film":{},"layer1x1_post_film":{},"head1x1_post_film":{"shift":true},"input_mixin_pre_film":false}"#;
const C12_ARRAY: &str = r#"{"input_size":1,"condition_size":1,"channels":1,"kernel_size":2,"dilations":[1,1],"activation":"Tanh","head_size":1,"layer1x1":{"active":false}}"#;

fn c7() -> String {
    model("WaveNet", &wavenet_config(&[C7_ARRAY.to_string()], &[]), &weights_w(64), &[])
}

fn c8() -> String {
    model("WaveNet", &wavenet_config(&[C8_ARRAY.to_string()], &[]), &weights_w(50), &[])
}

fn c9() -> String {
    let cfg = wavenet_config(
        &[a1(&[("channels", "2"), ("head_size", "2"), ("kernel_size", "2"), ("dilations", "[1]"), ("activation", "\"Tanh\"")])],
        &[("head", r#"{"channels":3,"out_channels":1,"kernel_sizes":[2,1],"activation":"Tanh"}"#)],
    );
    model("WaveNet", &cfg, &weights_w(44), &[])
}

fn c10_d() -> String {
    let cfg = wavenet_config(
        &[a1(&[("channels", "2"), ("head_size", "2"), ("kernel_size", "2"), ("dilations", "[1]"), ("activation", "\"Tanh\"")])],
        &[],
    );
    model("WaveNet", &cfg, &weights_w(25), &[])
}

fn c10() -> String {
    let cfg = wavenet_config(
        &[a1(&[
            ("condition_size", "2"),
            ("channels", "1"),
            ("head_size", "1"),
            ("kernel_size", "2"),
            ("dilations", "[1]"),
            ("activation", "\"Tanh\""),
        ])],
        &[("condition_dsp", &c10_d())],
    );
    model("WaveNet", &cfg, &weights_w(10), &[])
}

fn c11() -> String {
    let cfg = format!(r#"{{"submodels":[{{"max_value":0.5,"model":{}}},{{"max_value":1.0,"model":{}}}]}}"#, c1(), c3());
    model("SlimmableContainer", &cfg, "[]", &[("sample_rate", "48000")])
}

fn c12() -> String {
    model("WaveNet", &wavenet_config(&[C12_ARRAY.to_string()], &[]), &weights_w(11), &[])
}

fn load(text: &str) -> Model {
    match Model::from_bytes(text.as_bytes()) {
        Ok(m) => m,
        Err(e) => panic!("model failed to load: {e}\n{text}"),
    }
}

fn load_err(text: &str) -> crate::LoadError {
    match Model::from_bytes(text.as_bytes()) {
        Ok(_) => panic!("model should not load: {text}"),
        Err(e) => e,
    }
}

fn reference_outputs(text: &str, input: &[f32]) -> Vec<f64> {
    let spec = config::parse_model(&json::parse(text).unwrap()).unwrap();
    let mut r = RNet::new(&spec.net);
    input.iter().map(|&x| r.step(x as f64)[0]).collect()
}

fn assert_close(got: &[f32], want: &[f64], tol: f64, what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((*g as f64 - w).abs() <= tol, "{what}: sample {i}: got {g:.9}, want {w:.9}");
    }
}

/// C1–C12: the optimized path (as one buffer and one sample at a time, with the run-time
/// selected kernels and with the portable ones) and the f64 reference meet the vector to 1e-6.
fn check_vector(text: &str, expected: &str) {
    let want = nums(expected);
    for portable in [false, true] {
        let mut m = load(text);
        if portable {
            m.engine.force_portable();
        }
        let mut y = [0.0f32; 16];
        m.process(&X, &mut y);
        assert_close(&y, &want, 1e-6, &format!("buffer (portable {portable})"));
        m.reset();
        let mut y1 = [0.0f32; 16];
        for i in 0..16 {
            m.process(&X[i..i + 1], &mut y1[i..i + 1]);
        }
        assert_close(&y1, &want, 1e-6, &format!("one at a time (portable {portable})"));
        // A model prepared for 3-frame blocks processes 16 frames in chunks.
        m.prepare(3);
        let mut y3 = [0.0f32; 16];
        m.process(&X, &mut y3);
        assert_close(&y3, &want, 1e-6, &format!("3-frame chunks (portable {portable})"));
    }
    let r = reference_outputs(text, &X);
    for (i, (g, w)) in r.iter().zip(&want).enumerate() {
        assert!((g - w).abs() <= 1e-6, "reference sample {i}: got {g:.9}, want {w:.9}");
    }
}

// ---------------------------------------------------------------------------------------------
// C1–C12

#[test]
fn nam_c1_minimal_wavenet() {
    check_vector(&c1(), "1 0 1.5 0.2 0 0.6 0 0 0.4 0.8 0 1.3 0 0.1 1.6 0");
    let m = load(&c1());
    assert_eq!(m.sample_rate(), 48000.0);
    assert_eq!(format!("{}", m.sample_rate()), "48000");
    assert_eq!(m.architecture(), crate::Architecture::WaveNet);
}

#[test]
fn nam_c2_a1_dilated_head_bias() {
    check_vector(&c2(), "0.097398974 0.061252210 0.120894581 0.093166254 0.054788325 0.088213287 0.080550000 0.034007687 0.079226404 0.099583805 0.085039623 0.116735190 0.067886725 0.083975248 0.120433979 0.064833641");
}

#[test]
fn nam_c3_a1_gated() {
    check_vector(&c3(), "-0.001488348 -0.001159187 -0.001723278 -0.000529081 -0.001961375 -0.002462250 -0.001321481 -0.002256828 -0.002895182 -0.001236259 -0.001225384 -0.001553608 -0.000982103 -0.002249249 -0.001229086 -0.000834131");
}

#[test]
fn nam_c4_two_layer_arrays_sample_rate() {
    check_vector(&c4(), "0.093363337 0.077059075 0.097650670 0.084117226 0.060813267 0.087281890 0.076266862 0.056129985 0.086828709 0.088265710 0.076945476 0.097302079 0.070040941 0.078699052 0.097637378 0.063230917");
    let m = load(&c4());
    assert_eq!(m.sample_rate(), 44100.0);
    assert_eq!(format!("{}", m.sample_rate()), "44100");
    assert_eq!(m.receptive_field(), 11);
}

const C5_OUT: &str = "-0.451379180 -0.430867791 -0.420955777 -0.416893482 -0.384370774 -0.390304685 -0.389696032 -0.344820082 -0.364789456 -0.383875936 -0.382372081 -0.397061139 -0.384106129 -0.384309858 -0.400133967 -0.381166279";

#[test]
fn nam_c5_lstm_one_layer() {
    check_vector(&c5(), C5_OUT);
    let mut m = load(&c5());
    assert_eq!(m.architecture(), crate::Architecture::Lstm);
    assert_eq!(m.receptive_field(), 0);
    let mut a = [0.0f32; 16];
    let mut b = [0.0f32; 16];
    m.process(&X, &mut a);
    m.reset();
    m.process(&X, &mut b);
    assert_eq!(a, b, "after a reset the same input gives the same output");
    assert_close(&b, &nums(C5_OUT), 1e-6, "after reset");
}

#[test]
fn nam_c6_lstm_two_layers() {
    check_vector(&c6(), "0.123320065 0.122013159 0.121873625 0.121753469 0.121333234 0.121423215 0.121448465 0.120980866 0.121145003 0.121443510 0.121453315 0.121694982 0.121496961 0.121461965 0.121740445 0.121461980");
}

#[test]
fn nam_c7_a2_blended_bottleneck_grouped_head1x1_conv_head() {
    check_vector(&c7(), "0.002375771 0.005760283 0.005883237 0.006572877 0.005543292 0.005230036 0.005750107 0.005037217 0.004650101 0.005744434 0.006029890 0.006113111 0.006104315 0.005376512 0.006284300 0.006281924");
}

#[test]
fn nam_c8_film_sites() {
    check_vector(&c8(), "0.003865696 0.003007313 0.004186317 0.003388724 0.002655942 0.003626574 0.003276841 0.002380102 0.003511167 0.003741836 0.003167033 0.004055512 0.002904056 0.003335257 0.004250109 0.002753327");
}

#[test]
fn nam_c9_post_stack_head() {
    check_vector(&c9(), "0.119380742 0.119332969 0.118775949 0.118316352 0.120404914 0.120577082 0.119635597 0.121425636 0.121456340 0.119295396 0.119145475 0.118700132 0.119267702 0.120184094 0.118581429 0.119164795");
}

#[test]
fn nam_c10_nested_condition_dsp() {
    check_vector(&c10(), "0.000130699 0.000142625 0.000134430 0.000091652 0.000204727 0.000200045 0.000141753 0.000234674 0.000232864 0.000119853 0.000140257 0.000128284 0.000136507 0.000196497 0.000102307 0.000134249");
    let e = load_err(&c10_d());
    assert_eq!(e.kind(), LoadErrorKind::Feature);
    assert!(
        e.to_string().starts_with("unsupported model feature: top-level WaveNet must be mono-output, "),
        "{e}"
    );
    assert_eq!(
        e.to_string(),
        "unsupported model feature: top-level WaveNet must be mono-output, but produces 2 channels (a multi-channel WaveNet is only valid as a nested condition_dsp)"
    );
}

#[test]
fn nam_c11_slimmable_container_runs_last_submodel() {
    check_vector(&c11(), "-0.001488348 -0.001159187 -0.001723278 -0.000529081 -0.001961375 -0.002462250 -0.001321481 -0.002256828 -0.002895182 -0.001236259 -0.001225384 -0.001553608 -0.000982103 -0.002249249 -0.001229086 -0.000834131");
    let m = load(&c11());
    assert_eq!(m.architecture(), crate::Architecture::SlimmableContainer);
    assert_eq!(m.sample_rate(), 48000.0);
}

#[test]
fn nam_c12_residual_1x1_inactive() {
    check_vector(&c12(), "-0.000691792 -0.000406283 -0.000815776 -0.000335817 -0.000540508 -0.000914705 -0.000517494 -0.000551789 -0.001023079 -0.000599575 -0.000464742 -0.000746516 -0.000331044 -0.000792028 -0.000699599 -0.000249830");
}

// ---------------------------------------------------------------------------------------------
// C13, C14

const CATEGORIES: [&str; 6] = [
    "failed to parse .nam JSON: ",
    "unsupported model architecture: \"",
    "unsupported model feature: ",
    "unsupported activation function: \"",
    "weight count mismatch: config implies ",
    "model config dimensions are too large to be valid",
];

fn assert_category(e: &crate::LoadError) {
    let s = e.to_string();
    assert!(CATEGORIES.iter().any(|c| s.starts_with(c)), "not a 6.11 category: {s}");
}

fn c1_layer(extra: &[(&str, &str)]) -> String {
    let mut given = vec![("channels", "1"), ("head_size", "1"), ("kernel_size", "1"), ("dilations", "[1]"), ("activation", "\"ReLU\"")];
    given.extend_from_slice(extra);
    a1(&given)
}

fn c1_with(extra: &[(&str, &str)], weights: &str) -> String {
    model("WaveNet", &wavenet_config(&[c1_layer(extra)], &[]), weights, &[])
}

const C1_W: &str = "[1, 2, 0, 0, 1, 0, 1, 1]";

#[test]
fn nam_c13_rejections() {
    let e = load_err(&c1_with(&[], "[1, 2, 0, 0, 1, 0, 1]"));
    assert_eq!(e.to_string(), "weight count mismatch: config implies 8 weights, file has 7");
    assert_eq!(e.kind(), LoadErrorKind::WeightCount);

    let cfg = wavenet_config(&[c1_layer(&[])], &[]);
    let e = load_err(&model("ConvNet", &cfg, C1_W, &[]));
    assert_eq!(e.to_string(), "unsupported model architecture: \"ConvNet\"");

    let e = load_err(&c1_with(&[("activation", "\"Swish\"")], C1_W));
    assert_eq!(e.to_string(), "unsupported activation function: \"Swish\"");

    let e = load_err(&c1_with(&[("kernel_sizes", "[1]")], C1_W));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");

    let e = load_err(&c1_with(&[("dilations", "[]")], C1_W));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");

    let e = load_err(&c1_with(&[("dilations", "[1,1]"), ("gating_mode", r#"["none","gated"]"#)], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: mixed gating modes");

    let no_version = c1().replace("\"version\":\"0.5.4\",", "");
    assert!(!no_version.contains("version"));
    let e = load_err(&no_version);
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");

    let e = load_err(&c1_with(&[], r#"[1, 2, 0, "a", 1, 0, 1, 1]"#));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");

    let e = load_err(&model("LSTM", r#"{"input_size":2,"hidden_size":2,"num_layers":1}"#, &weights_w(39), &[]));
    assert_eq!(e.to_string(), "unsupported model feature: LSTM input_size != 1");

    let e = load_err(&c1_with(&[], "[1, 2, 0, 0, 1e40, 0, 1, 1]"));
    assert_eq!(e.to_string(), "failed to parse .nam JSON: weight out of range");
}

fn nested_chain(levels: usize) -> String {
    // A C1-shaped WaveNet whose condition_dsp is the same, `levels` deep.
    let mut m = c1();
    for _ in 0..levels {
        let cfg = wavenet_config(&[c1_layer(&[])], &[("condition_dsp", &m)]);
        m = model("WaveNet", &cfg, C1_W, &[]);
    }
    m
}

#[test]
fn nam_c14_hostile_files_never_crash() {
    let mut hostile: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"[]".to_vec(),
        br#"{"weights":{}}"#.to_vec(),
        c1_with(&[("channels", "100000")], C1_W).into_bytes(),
        nested_chain(6).into_bytes(),
        "[".repeat(1_000_000).into_bytes(),
    ];
    let mut big = vec![b' '; 65 * 1024 * 1024];
    big[0] = b'{';
    *big.last_mut().unwrap() = b'}';
    hostile.push(big);
    for bytes in &hostile {
        match Model::from_bytes(bytes) {
            Ok(_) => panic!("hostile file of {} bytes loaded", bytes.len()),
            Err(e) => assert_category(&e),
        }
    }
    let e = Model::from_bytes(&hostile[3]).unwrap_err();
    assert_eq!(e.kind(), LoadErrorKind::TooLarge);
    let e = Model::from_bytes(&hostile[4]).unwrap_err();
    assert_eq!(e.kind(), LoadErrorKind::TooLarge);
    let e = Model::from_bytes(&hostile[6]).unwrap_err();
    assert_eq!(e.kind(), LoadErrorKind::TooLarge);
    // Four levels of nesting are allowed.
    load(&nested_chain(4));
    // Invalid UTF-8 and garbage.
    for bytes in [&b"\xff\xfe{}"[..], b"<html>not found</html>", b"{\"version\":", b"null", b"{}"] {
        assert_category(&Model::from_bytes(bytes).unwrap_err());
    }
}

/// Truncations and byte flips of valid files never panic (proof "No input crashes the app").
#[test]
fn fuzz_truncations_and_mutations_never_panic() {
    let files = [c1(), c4(), c5(), c7(), c8(), c9(), c10(), c11()];
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for f in &files {
        let b = f.as_bytes();
        for cut in (0..b.len()).step_by(7) {
            if let Err(e) = Model::from_bytes(&b[..cut]) {
                assert_category(&e);
            }
        }
        for _ in 0..300 {
            let mut m = b.to_vec();
            for _ in 0..1 + next() % 3 {
                let i = (next() as usize) % m.len();
                m[i] = b"0123456789[]{},:\"-.e ntfa"[(next() % 25) as usize];
            }
            match Model::from_bytes(&m) {
                Ok(mut model) => {
                    let mut y = [0.0f32; 16];
                    model.process(&X, &mut y);
                }
                Err(e) => assert_category(&e),
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Validation messages and bounds beyond C13/C14

#[test]
fn validation_messages() {
    // input_size of array 0 must be 1; of array i > 0 the previous channels.
    let e = load_err(&c1_with(&[("input_size", "2")], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: input_size of layer-array 0 (2) != 1");
    let cfg = wavenet_config(
        &[c1_layer(&[("channels", "2")]), c1_layer(&[("input_size", "1")])],
        &[],
    );
    let e = load_err(&model("WaveNet", &cfg, "[]", &[]));
    assert_eq!(e.to_string(), "unsupported model feature: input_size of layer-array 1 (1) != 2");
    // condition_size without condition_dsp.
    let e = load_err(&c1_with(&[("condition_size", "3")], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: condition_size of layer-array 0 (3) != 1");
    // condition_size against the nested model's channels.
    let cfg = wavenet_config(&[c1_layer(&[("condition_size", "1")])], &[("condition_dsp", &c10_d())]);
    let e = load_err(&model("WaveNet", &cfg, C1_W, &[]));
    assert_eq!(
        e.to_string(),
        "unsupported model feature: condition_size of layer-array 0 (1) != condition_dsp output channels (2)"
    );
    // in_channels.
    let cfg = wavenet_config(&[c1_layer(&[])], &[("in_channels", "2")]);
    let e = load_err(&model("WaveNet", &cfg, C1_W, &[]));
    assert_eq!(e.to_string(), "unsupported model feature: in_channels != 1");
    let cfg = wavenet_config(&[c1_layer(&[])], &[("in_channels", "1")]);
    load(&model("WaveNet", &cfg, C1_W, &[]));
    // Grouped conv.
    let e = load_err(&c1_with(&[("channels", "3"), ("groups_input", "2")], "[]"));
    assert_eq!(
        e.to_string(),
        "unsupported model feature: grouped conv: out (3) and in (3) must both be divisible by groups (2)"
    );
    let e = load_err(&c1_with(&[("groups_input_mixin", "2"), ("channels", "2")], "[]"));
    assert_eq!(
        e.to_string(),
        "unsupported model feature: grouped conv: out (2) and in (1) must both be divisible by groups (2)"
    );
    // Head carry.
    let cfg = wavenet_config(
        &[c1_layer(&[("channels", "2"), ("head_size", "2")]), c1_layer(&[("input_size", "2")])],
        &[("head", r#"{"channels":2,"out_channels":1,"kernel_sizes":[1],"activation":"Tanh"}"#)],
    );
    let e = load_err(&model("WaveNet", &cfg, "[]", &[]));
    assert!(e.to_string().starts_with("unsupported model feature: layer-array head-carry width mismatch: "), "{e}");
    // Empty container.
    let e = load_err(&model("SlimmableContainer", r#"{"submodels":[]}"#, "[]", &[]));
    assert_eq!(e.to_string(), "unsupported model feature: empty SlimmableContainer");
    // Activations: object shapes.
    let e = load_err(&c1_with(&[("activation", r#"{"type":"LeakyReLU","negative_slope":"x"}"#)], C1_W));
    assert_eq!(e.to_string(), r#"unsupported model feature: activation: {"type":"LeakyReLU","negative_slope":"x"}"#);
    let e = load_err(&c1_with(&[("activation", "3")], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: activation: 3");
    let e = load_err(&c1_with(&[("activation", r#"{"type":"Mish"}"#)], C1_W));
    assert_eq!(e.to_string(), "unsupported activation function: \"Mish\"");
    let e = load_err(&c1_with(&[("activation", r#"["ReLU","Tanh"]"#)], C1_W));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    // The secondary activation is checked even when unused.
    let e = load_err(&c1_with(&[("secondary_activation", "\"Swish\"")], C1_W));
    assert_eq!(e.to_string(), "unsupported activation function: \"Swish\"");
    // Object activations, lists, LeakyReLU default slope.
    load(&c1_with(&[("activation", r#"{"type":"ReLU"}"#)], C1_W));
    load(&c1_with(&[("activation", r#"["ReLU"]"#), ("secondary_activation", "[null]")], C1_W));
    // Types.
    for (k, v) in [("channels", "1.0"), ("channels", "\"1\""), ("channels", "-1"), ("gated", "1"), ("dilations", "[1.5]")] {
        let e = load_err(&c1_with(&[(k, v)], C1_W));
        assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{k}={v}: {e}");
    }
    let e = load_err(&c1_with(&[("channels", "0")], C1_W));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    let e = load_err(&model("WaveNet", r#"{"layers":[],"head":null,"head_scale":1}"#, "[1]", &[]));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    let e = load_err(&c1().replace("\"head_scale\":1.0", "\"head_scale\":\"x\""));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    let e = load_err(&c1().replace("}", ",\"sample_rate\":\"fast\"}"));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    // Ignored members and null sample_rate.
    let m = load(&model(
        "WaveNet",
        &wavenet_config(&[c1_layer(&[])], &[]),
        C1_W,
        &[("sample_rate", "null"), ("metadata", r#"{"loudness":-20,"gain":3,"name":"x"}"#), ("extra", "[1,{}]")],
    ));
    assert_eq!(m.sample_rate(), 48000.0);
    // Post-stack head out_channels.
    let cfg = wavenet_config(
        &[c1_layer(&[])],
        &[("head", r#"{"channels":2,"out_channels":2,"kernel_sizes":[1],"activation":"Tanh"}"#)],
    );
    let e = load_err(&model("WaveNet", &cfg, "[]", &[]));
    assert!(e.to_string().starts_with("unsupported model feature: "), "{e}");
    let cfg = wavenet_config(
        &[c1_layer(&[])],
        &[("head", r#"{"channels":2,"out_channels":1,"kernel_sizes":[],"activation":"Tanh"}"#)],
    );
    let e = load_err(&model("WaveNet", &cfg, "[]", &[]));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
}

#[test]
fn bounds_too_large() {
    let too_large = |text: String| {
        let e = load_err(&text);
        assert_eq!(e.kind(), LoadErrorKind::TooLarge, "{e}");
        assert!(e.to_string().starts_with("model config dimensions are too large to be valid"), "{e}");
    };
    too_large(c1_with(&[("channels", "4097")], C1_W));
    too_large(c1_with(&[("bottleneck", "4097")], C1_W));
    too_large(c1_with(&[("head_size", "4097")], C1_W));
    too_large(c1_with(&[("kernel_size", "4097")], C1_W));
    too_large(c1_with(&[("dilations", "[65537]")], C1_W));
    let many: Vec<String> = (0..1025).map(|_| "1".to_string()).collect();
    too_large(c1_with(&[("dilations", &format!("[{}]", many.join(",")))], C1_W));
    too_large(model("LSTM", r#"{"input_size":1,"hidden_size":4097,"num_layers":1}"#, "[]", &[]));
    too_large(model("LSTM", r#"{"input_size":1,"hidden_size":1,"num_layers":1025}"#, "[]", &[]));
    // More than 8 388 608 weights implied.
    too_large(c1_with(&[("channels", "4096"), ("kernel_size", "1")], "[]"));
    // More than 8 388 608 weights in the file.
    let w = format!("[{}0]", "0,".repeat(8_388_608));
    too_large(c1_with(&[], &w));
    // Histories over 67 108 864 floats: 64 channels, kernel 4096, dilation 65536 (few weights? no: the
    // weight bound comes first for big kernels), so: channels 1, kernel 2, dilation 65536, 1024 layers ×
    // 1024 arrays is too many weights; use 4096 channels with groups to keep weights small.
    let dil: Vec<String> = (0..64).map(|_| "65536".to_string()).collect();
    too_large(c1_with(
        &[("channels", "64"), ("kernel_size", "17"), ("groups_input", "64"), ("dilations", &format!("[{}]", dil.join(",")))],
        "[]",
    ));
    // Nesting deeper than 4.
    too_large(nested_chain(5));
    // Accepted near the bounds: one dilation of 65536.
    let cfg = wavenet_config(&[c1_layer(&[("kernel_size", "2"), ("dilations", "[65536]")])], &[]);
    let n = implied_count(&cfg, "WaveNet");
    let mut m = load(&model("WaveNet", &cfg, &weights_w(n), &[]));
    let mut y = vec![0.0f32; 1000];
    m.process(&vec![0.1f32; 1000], &mut y);
}

/// The weight count a config implies (from the exact mismatch message).
fn implied_count(cfg: &str, arch: &str) -> usize {
    let e = load_err(&model(arch, cfg, "[]", &[]));
    let s = e.to_string();
    let rest = s.strip_prefix("weight count mismatch: config implies ").unwrap_or_else(|| panic!("{s}"));
    rest.split(' ').next().unwrap().parse().unwrap()
}

// ---------------------------------------------------------------------------------------------
// Comparable tier: optimized vs the f64 reference (registry markdown `comparison`)

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64) * 2.0 - 1.0
    }
}

fn random_weights(n: usize, scale: f64, seed: u64) -> String {
    let mut r = Rng(seed);
    let mut s = String::with_capacity(n * 12);
    s.push('[');
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{:.7}", r.next() * scale);
    }
    s.push(']');
    s
}

/// A nested model (may be multi-channel): its weight count is read from the mismatch message of
/// the nested parse inside a wrapper.
fn build_nested(arch: &str, cfg: &str, scale: f64, seed: u64) -> String {
    let inner = model(arch, cfg, "[]", &[]);
    let outer = wavenet_config(&[c1_layer(&[])], &[("condition_dsp", &inner)]);
    let e = load_err(&model("WaveNet", &outer, C1_W, &[]));
    let s = e.to_string();
    let rest = s.strip_prefix("weight count mismatch: config implies ").unwrap_or_else(|| panic!("{s}"));
    let n: usize = rest.split(' ').next().unwrap().parse().unwrap();
    model(arch, cfg, &random_weights(n, scale, seed), &[])
}

fn build(arch: &str, cfg: &str, scale: f64, seed: u64) -> String {
    let n = implied_count(cfg, arch);
    model(arch, cfg, &random_weights(n, scale, seed), &[])
}

/// 0.1 s of a guitar-like test signal at 48 kHz: two partials, an envelope and noise.
fn test_signal(len: usize) -> Vec<f32> {
    let mut r = Rng(99);
    (0..len)
        .map(|i| {
            let t = i as f64 / 48000.0;
            let env = 0.2 + 0.6 * (-(t * 20.0) % 1.0).abs();
            (env * (0.6 * (2.0 * std::f64::consts::PI * 110.0 * t).sin() + 0.3 * (2.0 * std::f64::consts::PI * 331.0 * t).sin())
                + 0.05 * r.next()) as f32
        })
        .collect()
}

/// Error of the optimized path against the reference, in dB relative to the output's RMS.
fn comparable_db(text: &str, blocks: &[usize]) -> f64 {
    let input = test_signal(4800);
    let want = reference_outputs(text, &input);
    let mut m = load(text);
    let mut got = vec![0.0f32; input.len()];
    let mut i = 0;
    let mut bi = 0;
    while i < input.len() {
        let n = blocks[bi % blocks.len()].min(input.len() - i);
        m.process(&input[i..i + n], &mut got[i..i + n]);
        i += n;
        bi += 1;
    }
    let sig: f64 = want.iter().map(|w| w * w).sum::<f64>() / want.len() as f64;
    let err: f64 = got.iter().zip(&want).map(|(g, w)| (*g as f64 - w).powi(2)).sum::<f64>() / want.len() as f64;
    assert!(sig > 1e-12, "test model output is silent");
    10.0 * (err.max(1e-300) / sig).log10()
}

fn assert_comparable(name: &str, text: &str) {
    for blocks in [&[64usize][..], &[1, 7, 64, 250, 3]] {
        let db = comparable_db(text, blocks);
        eprintln!("{name}: blocks {blocks:?}: error {db:.1} dB re output RMS");
        assert!(db <= -60.0, "{name}: error {db:.1} dB is not 60 dB below the output");
    }
}

fn dil(list: &[u32]) -> String {
    format!("[{}]", list.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(","))
}

fn standard_dilations() -> Vec<u32> {
    (0..10).map(|i| 1 << i).collect()
}

#[test]
fn comparable_a1_standard_shape() {
    let d = dil(&standard_dilations());
    let cfg = wavenet_config(
        &[
            a1(&[("channels", "8"), ("head_size", "4"), ("kernel_size", "3"), ("dilations", &d), ("activation", "\"Tanh\"")]),
            a1(&[
                ("input_size", "8"),
                ("channels", "4"),
                ("head_size", "1"),
                ("kernel_size", "3"),
                ("dilations", &d),
                ("activation", "\"Tanh\""),
                ("head_bias", "true"),
            ]),
        ],
        &[("head_scale", "0.02")],
    );
    assert_comparable("a1", &build("WaveNet", &cfg, 0.35, 1));
}

#[test]
fn comparable_a2_every_feature() {
    // condition_dsp: a 2-channel WaveNet; outer array 0 blended with bottleneck, groups, FiLM at
    // every site, head 1×1 and a conv head; array 1 gated with per-layer activations; a post-stack
    // head; all inside a SlimmableContainer.
    let inner_cfg = wavenet_config(
        &[a1(&[("channels", "3"), ("head_size", "2"), ("kernel_size", "2"), ("dilations", "[1,3]"), ("activation", "\"Tanh\"")])],
        &[],
    );
    let inner = build_nested("WaveNet", &inner_cfg, 0.5, 7);
    let arr0 = r#"{"input_size":1,"condition_size":2,"channels":4,"bottleneck":2,"kernel_sizes":[2,3,2],"dilations":[1,2,5],"activation":[{"type":"LeakyReLU","negative_slope":0.05},"Tanh","ReLU"],"gating_mode":"blended","secondary_activation":["Sigmoid",null,"Tanh"],"head":{"out_channels":3,"kernel_size":2,"bias":true},"head1x1":{"active":true,"out_channels":2,"groups":2},"layer1x1":{"active":true,"groups":2},"groups_input":2,"groups_input_mixin":2,"conv_pre_film":{"shift":true},"conv_post_film":{"shift":false},"input_mixin_pre_film":{},"input_mixin_post_film":{"groups":2},"activation_pre_film":{"active":true},"activation_post_film":{"shift":false},"layer1x1_post_film":{},"head1x1_post_film":{"shift":true}}"#;
    let arr1 = r#"{"input_size":4,"condition_size":2,"channels":3,"bottleneck":3,"kernel_size":3,"dilations":[2,4],"activation":["Tanh","Sigmoid"],"gating_mode":["gated","gated"],"head_size":1,"head_bias":true,"layer1x1_post_film":{"shift":true},"head1x1":{"active":true,"out_channels":3},"head1x1_post_film":false}"#;
    let wn_cfg = wavenet_config(
        &[arr0.to_string(), arr1.to_string()],
        &[
            ("condition_dsp", &inner),
            ("head", r#"{"channels":3,"out_channels":1,"kernel_sizes":[3,1],"activation":"Tanh"}"#),
            ("head_scale", "0.5"),
        ],
    );
    let wn = build("WaveNet", &wn_cfg, 0.5, 11);
    let cont_cfg = format!(r#"{{"submodels":[{{"max_value":0.3,"model":{}}},{{"max_value":1,"model":{wn}}}]}}"#, c1());
    let text = model("SlimmableContainer", &cont_cfg, "[]", &[("sample_rate", "96000")]);
    assert_eq!(load(&text).sample_rate(), 96000.0);
    assert_comparable("a2", &text);
}

#[test]
fn comparable_lstm() {
    let cfg = r#"{"input_size":1,"hidden_size":12,"num_layers":2}"#;
    assert_comparable("lstm", &build("LSTM", cfg, 0.4, 3));
}

#[test]
fn comparable_wavenet_conditioned_by_lstm_and_plain_gating() {
    let lstm = build("LSTM", r#"{"input_size":1,"hidden_size":5,"num_layers":1}"#, 0.5, 5);
    let cfg = wavenet_config(
        &[a1(&[
            ("channels", "5"),
            ("head_size", "1"),
            ("kernel_size", "4"),
            ("dilations", "[1,8,2]"),
            ("activation", r#"["Sigmoid","ReLU","Tanh"]"#),
            ("head_bias", "true"),
        ])],
        &[("condition_dsp", &lstm)],
    );
    assert_comparable("wavenet+lstm", &build("WaveNet", &cfg, 0.4, 9));
}

/// The portable kernels and the run-time selected ones agree, and chunking changes nothing
/// beyond f32 rounding (6.6: the output does not depend on the block size).
#[test]
fn block_size_and_kernel_independence() {
    let d = dil(&standard_dilations());
    let cfg = wavenet_config(
        &[a1(&[("channels", "6"), ("head_size", "1"), ("kernel_size", "3"), ("dilations", &d), ("activation", "\"Tanh\"")])],
        &[],
    );
    let text = build("WaveNet", &cfg, 0.4, 21);
    let input = test_signal(3000);
    let run = |chunks: &[usize], portable: bool| {
        let mut m = load(&text);
        if portable {
            m.engine.force_portable();
        }
        let mut y = vec![0.0f32; input.len()];
        let (mut i, mut k) = (0, 0);
        while i < input.len() {
            let n = chunks[k % chunks.len()].min(input.len() - i);
            m.process(&input[i..i + n], &mut y[i..i + n]);
            i += n;
            k += 1;
        }
        y
    };
    let a = run(&[64], false);
    for (chunks, portable) in [(&[64usize][..], true), (&[1], false), (&[17, 300, 2], false), (&[5000], true)] {
        let b = run(chunks, portable);
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).abs() <= 1e-5 * (1.0 + x.abs()), "{chunks:?} portable {portable}: {x} vs {y}");
        }
    }
    // Deterministic: the same samples on every run.
    assert_eq!(run(&[64], false), a);
}

// ---------------------------------------------------------------------------------------------
// Real-time behavior

mod alloc_track {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub struct Tracking;
    pub static COUNT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        pub static ON: Cell<bool> = const { Cell::new(false) };
    }

    fn note() {
        if ON.with(|c| c.get()) {
            COUNT.fetch_add(1, Ordering::SeqCst);
        }
    }

    unsafe impl GlobalAlloc for Tracking {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            note();
            System.alloc(l)
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            note();
            System.dealloc(p, l)
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            note();
            System.realloc(p, l, n)
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            note();
            System.alloc_zeroed(l)
        }
    }

    #[global_allocator]
    static A: Tracking = Tracking;

    /// Allocations and frees made by `f` on this thread.
    pub fn count<R>(f: impl FnOnce() -> R) -> (usize, R) {
        let before = COUNT.load(Ordering::SeqCst);
        ON.with(|c| c.set(true));
        let r = f();
        ON.with(|c| c.set(false));
        (COUNT.load(Ordering::SeqCst) - before, r)
    }
}

/// nam.md 7.1/7.2, proof "The audio callback never blocks": `process`, `process_live` and
/// `reset` never allocate or free, for every architecture and any block length.
#[test]
fn process_does_not_allocate() {
    let texts = [c1(), c4(), c5(), c6(), c7(), c8(), c9(), c10(), c11(), c12()];
    let input = test_signal(1000);
    let mut out = vec![0.0f32; 1000];
    for t in &texts {
        let mut m = load(t);
        let (n, _) = alloc_track::count(|| {
            m.process(&input, &mut out);
            m.process(&input[..64], &mut out[..64]);
            m.process(&input[..1], &mut out[..1]);
            m.process_live(&input, 3.0, &mut out);
            m.reset();
            m.process(&input[..300], &mut out[..300]);
        });
        assert_eq!(n, 0, "allocations in the audio path");
    }
    // The tracker works.
    let (n, v) = alloc_track::count(|| vec![1u8; 10]);
    assert!(n >= 1 && v.len() == 10);
}

/// nam.md 7.2 step 2: `clamp(model(dry · gain), −1, 1)`.
#[test]
fn process_live_gain_and_clamp() {
    let mut m = load(&c1()); // y = relu(2x)
    let dry = [0.1f32, 0.3, -0.4, 0.6, 2.0, 0.2];
    let mut y = [0.0f32; 6];
    m.process_live(&dry, 2.0, &mut y);
    let want = [0.4f32, 1.0, 0.0, 1.0, 1.0, 0.8];
    for (a, b) in y.iter().zip(&want) {
        assert!((a - b).abs() < 1e-6, "{y:?}");
    }
    // Mismatched lengths process the common prefix only.
    let mut short = [9.0f32; 2];
    m.process(&dry, &mut short);
    assert_eq!(short, [0.2, 0.6]);
}

/// nam.md 7.1: the model is built ready for the audio thread (prepared and pre-touched, the
/// state reset afterwards), and `prepare` can change the block size.
#[test]
fn prepare_pretouches_and_resets() {
    let text = c4();
    let mut a = load(&text);
    assert_eq!(a.max_frames(), crate::DEFAULT_MAX_FRAMES);
    let mut y = [0.0f32; 16];
    a.process(&X, &mut y);
    a.prepare(64);
    assert_eq!(a.max_frames(), 64);
    let mut y2 = [0.0f32; 16];
    a.process(&X, &mut y2);
    assert_eq!(y, y2, "prepare leaves a fresh state");
    a.prepare(0);
    assert_eq!(a.max_frames(), 1);
    fn is_send<T: Send>() {}
    is_send::<Model>();
}

// ---------------------------------------------------------------------------------------------
// Benchmark (ignored): `cargo test -p maqam-nam --release -- --ignored --nocapture bench`

/// A synthetic NAM A2 capture as the bench uses it: a SlimmableContainer whose last submodel is
/// a two-array WaveNet with the A2 fields (bottleneck, head 1×1, kernel_sizes, gating_mode,
/// layer1x1 groups, conv layer heads), 20 layers per array with dilations 1..512 twice,
/// kernel 3, widths 16 and 8 (`wide` doubles the widths and gates both arrays): heavier than
/// the bench capture of nam.md 6.12 (`patches/bench-a2.nam`, timed first), as a margin.
fn a2_bench_model(wide: bool) -> String {
    let mut d = standard_dilations();
    d.extend(standard_dilations());
    let dl = dil(&d);
    let ks = format!("[{}]", vec!["3"; d.len()].join(","));
    let (c0, c1w, gate) = if wide { (32, 16, "gated") } else { (16, 8, "none") };
    let arr0 = format!(
        r#"{{"input_size":1,"condition_size":1,"channels":{c0},"bottleneck":{c0},"kernel_sizes":{ks},"dilations":{dl},"activation":"Tanh","gating_mode":"{gate}","secondary_activation":"Sigmoid","head":{{"out_channels":{c1w},"kernel_size":1,"bias":false}},"head1x1":{{"active":true,"out_channels":{c1w},"groups":1}},"layer1x1":{{"active":true,"groups":1}},"groups_input":1,"groups_input_mixin":1}}"#
    );
    let arr1 = format!(
        r#"{{"input_size":{c0},"condition_size":1,"channels":{c1w},"bottleneck":{c1w},"kernel_sizes":{ks},"dilations":{dl},"activation":"Tanh","gating_mode":"{gate}","head":{{"out_channels":1,"kernel_size":1,"bias":true}},"head1x1":{{"active":false}},"layer1x1":{{"active":true,"groups":1}}}}"#
    );
    let cfg = wavenet_config(&[arr0, arr1], &[("head_scale", "0.02")]);
    let full = build("WaveNet", &cfg, 0.25, 77);
    let small_cfg = wavenet_config(
        &[a1(&[("channels", "4"), ("head_size", "1"), ("kernel_size", "3"), ("dilations", "[1,2,4]"), ("activation", "\"Tanh\"")])],
        &[],
    );
    let small = build("WaveNet", &small_cfg, 0.25, 78);
    let cont = format!(r#"{{"submodels":[{{"max_value":0.5,"model":{small}}},{{"max_value":1.0,"model":{full}}}]}}"#);
    model("SlimmableContainer", &cont, "[]", &[("sample_rate", "48000")])
}

fn bench_one(name: &str, text: &str, blocks: usize) {
    bench_with(name, text, blocks, 64);
}

/// `per_call` frames per `process_live` call inside each 64-frame block (1 = frame by frame).
fn bench_with(name: &str, text: &str, blocks: usize, per_call: usize) {
    let mut m = load(text);
    m.prepare(64);
    let sr = 48000.0;
    let mut input = vec![0.0f32; 64];
    let mut out = vec![0.0f32; 64];
    let mut times = Vec::with_capacity(blocks);
    let mut n = 0u64;
    for _ in 0..blocks {
        for x in input.iter_mut() {
            *x = (0.5 * (2.0 * std::f64::consts::PI * 82.4069 * n as f64 / sr).sin()) as f32;
            n += 1;
        }
        let t0 = std::time::Instant::now();
        for (i, o) in input.chunks(per_call).zip(out.chunks_mut(per_call)) {
            m.process_live(i, 1.0, o);
        }
        times.push(t0.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(&out);
    }
    let mut sorted = times.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = sorted[sorted.len() / 2];
    let p99 = sorted[sorted.len() * 99 / 100];
    let max = sorted[sorted.len() - 1];
    let simd = if m.engine.uses_avx2() { "avx2+fma" } else { "portable" };
    println!(
        "{name}: {blocks} blocks of 64 frames at 48 kHz ({simd}, {per_call} frames per call): median {med:.1} us, p99 {p99:.1} us, max {max:.1} us per block (deadline 1333.3 us)"
    );
}

#[test]
#[ignore]
fn bench_a2_block_time() {
    let bench = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches/bench-a2.nam")).unwrap();
    bench_one("patches/bench-a2.nam (nam.md 6.12)", &bench, 5000);
    bench_one("A2 (16/8 channels, 2x20 layers)", &a2_bench_model(false), 5000);
    bench_one("A2 wide (32/16 channels, gated)", &a2_bench_model(true), 3000);
    bench_with("A2 (16/8 channels, 2x20 layers)", &a2_bench_model(false), 1000, 1);
    bench_one("A1-shaped LSTM (hidden 24, 2 layers)", &build("LSTM", r#"{"input_size":1,"hidden_size":24,"num_layers":2}"#, 0.3, 5), 3000);
}

/// The load texts of nam.md 1.3 / C13 / C17 built from a model and an error.
#[test]
fn load_message_texts() {
    let e = load_err(&c1_with(&[], "[1, 2, 0, 0, 1, 0, 1]"));
    assert_eq!(
        crate::could_not_load_message(".nam/bad.nam", &e),
        "NAM could not load .nam/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file"
    );
    let m = load(&c1());
    assert_eq!(
        crate::loaded_message(".nam/up.nam", m.sample_rate()),
        "NAM input amp loaded ← .nam/up.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)"
    );
    assert_eq!(
        crate::loaded_message("x.nam", load(&c4()).sample_rate()),
        "NAM input amp loaded ← x.nam (44100 Hz model; set your audio device to that rate if it sounds wrong)"
    );
}

// ---------------------------------------------------------------------------------------------
// nam.md 6.2 (strict JSON, nesting, integer literals), 6.4 field rules, 6.11 floats and order of
// checks

/// `m` wrapped `levels` times as the `condition_dsp` of a C1-shaped WaveNet.
fn wrap_condition(mut m: String, levels: usize) -> String {
    for _ in 0..levels {
        let cfg = wavenet_config(&[c1_layer(&[])], &[("condition_dsp", &m)]);
        m = model("WaveNet", &cfg, C1_W, &[]);
    }
    m
}

#[test]
fn nam_c14_json_nesting_limit() {
    // The top-level object is level 1, `metadata`'s outer array level 2: 126 arrays reach level
    // 127 and load; 127 arrays reach level 128 and fail.
    let meta = |k: usize| format!("{}{}", "[".repeat(k), "]".repeat(k));
    load(&model("WaveNet", &wavenet_config(&[c1_layer(&[])], &[]), C1_W, &[("metadata", &meta(126))]));
    let e = load_err(&model("WaveNet", &wavenet_config(&[c1_layer(&[])], &[]), C1_W, &[("metadata", &meta(127))]));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    assert!(e.to_string().ends_with("nesting too deep"), "{e}");
    let e = Model::from_bytes("[".repeat(1_000_000).as_bytes()).unwrap_err();
    assert!(e.to_string().starts_with("failed to parse .nam JSON: ") && e.to_string().ends_with("nesting too deep"), "{e}");
}

#[test]
fn nam_6_2_strict_json_and_integer_literals() {
    // A leading byte order mark is invalid JSON.
    let e = load_err(&format!("\u{feff}{}", c1()));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    // A repeated key: the last occurrence wins.
    let m = model("WaveNet", &wavenet_config(&[c1_layer(&[])], &[]), C1_W, &[("sample_rate", "22050")]);
    let dup = format!("{{\"sample_rate\":44100,{}", &m[1..]);
    assert_eq!(load(&dup).sample_rate(), 22050.0);
    // sample_rate: any number, kept as binary64, printed with SHORT64.
    for (v, shown) in [("0", "0"), ("-1", "-1"), ("0.5", "0.5"), ("1e20", "100000000000000000000"), ("-0.0", "-0")] {
        let m = load(&model("WaveNet", &wavenet_config(&[c1_layer(&[])], &[]), C1_W, &[("sample_rate", v)]));
        assert_eq!(
            crate::loaded_message("x.nam", m.sample_rate()),
            format!("NAM input amp loaded ← x.nam ({shown} Hz model; set your audio device to that rate if it sounds wrong)")
        );
    }
    // Counts and widths must be integer literals with a non-negative value.
    for (k, v) in [("channels", "16.0"), ("channels", "1.6e1"), ("channels", "1e0"), ("kernel_size", "1.0"), ("dilations", "[1e0]"), ("head_size", "-1")] {
        let e = load_err(&c1_with(&[(k, v)], C1_W));
        assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{k}={v}: {e}");
    }
    let e = load_err(&model("LSTM", r#"{"input_size":1.0,"hidden_size":2,"num_layers":1}"#, &weights_w(39), &[]));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
}

#[test]
fn nam_6_4_field_rules() {
    // kernel_size / kernel_sizes: exactly one; either holds a scalar or a list.
    let e = load_err(&c1_with(&[("kernel_sizes", "1")], C1_W));
    assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{e}");
    let neither = c1_with(&[], C1_W).replace("\"kernel_size\":1,", "");
    assert!(!neither.contains("kernel_size"));
    assert!(load_err(&neither).to_string().starts_with("failed to parse .nam JSON: "));
    load(&c1_with(&[], C1_W).replace("\"kernel_size\":1", "\"kernel_sizes\":1"));
    load(&c1_with(&[], C1_W).replace("\"kernel_size\":1", "\"kernel_size\":[1]"));
    // gating_mode: another string, a non-string value or entry.
    let e = load_err(&c1_with(&[("gating_mode", "\"fancy\"")], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: gating_mode \"fancy\"");
    for v in ["5", "[5]", "{}", "true"] {
        let e = load_err(&c1_with(&[("gating_mode", v)], C1_W));
        assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{v}: {e}");
    }
    // The layer head object: out_channels and kernel_size required.
    for v in [r#"{"kernel_size":1}"#, r#"{"out_channels":1}"#, r#"{"out_channels":1,"kernel_size":null}"#] {
        let e = load_err(&c1_with(&[("head", v)], C1_W));
        assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{v}: {e}");
    }
    // layer1x1 / head1x1: absent and null the same, an object takes the defaults, false fails.
    load(&c1_with(&[("layer1x1", "null"), ("head1x1", "null")], C1_W));
    load(&c1_with(&[("layer1x1", "{}"), ("head1x1", r#"{"out_channels":1}"#)], C1_W));
    for (k, v) in [("layer1x1", "false"), ("head1x1", "false"), ("layer1x1", "true"), ("head1x1", "1")] {
        let e = load_err(&c1_with(&[(k, v)], C1_W));
        assert!(e.to_string().starts_with("failed to parse .nam JSON: "), "{k}={v}: {e}");
    }
    // A group count of 0 gets the grouped-conv message with (0).
    let e = load_err(&c1_with(&[("groups_input", "0")], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: grouped conv: out (1) and in (1) must both be divisible by groups (0)");
    let e = load_err(&c1_with(&[("layer1x1", r#"{"groups":0}"#)], C1_W));
    assert_eq!(e.to_string(), "unsupported model feature: grouped conv: out (1) and in (1) must both be divisible by groups (0)");
    // A null negative_slope is not numeric.
    let e = load_err(&c1_with(&[("activation", r#"{"type":"LeakyReLU","negative_slope":null}"#)], C1_W));
    assert_eq!(e.to_string(), r#"unsupported model feature: activation: {"type":"LeakyReLU","negative_slope":null}"#);
    // Post-stack head out_channels.
    let cfg = wavenet_config(&[c1_layer(&[])], &[("head", r#"{"channels":2,"out_channels":2,"kernel_sizes":[1],"activation":"Tanh"}"#)]);
    assert_eq!(load_err(&model("WaveNet", &cfg, "[]", &[])).to_string(), "unsupported model feature: post-stack head out_channels (2) != 1");
    let cfg = wavenet_config(&[c1_layer(&[])], &[("head", r#"{"channels":2,"out_channels":1,"kernel_sizes":[0],"activation":"Tanh"}"#)]);
    assert!(load_err(&model("WaveNet", &cfg, "[]", &[])).to_string().starts_with("failed to parse .nam JSON: "));
    // The container's submodel order is not checked.
    let cfg = format!(r#"{{"submodels":[{{"max_value":1.0,"model":{}}},{{"max_value":0.5,"model":{}}}]}}"#, c1(), c3());
    load(&model("SlimmableContainer", &cfg, "[]", &[]));
}

#[test]
fn nam_6_11_order_of_checks() {
    let kind = |text: &str| load_err(text).kind();
    // Fields before derived checks: a group count of array 0 loses to a too-large field of array 1.
    let arr0 = c1_layer(&[("channels", "3"), ("groups_input", "2")]);
    let arr1 = |d: &str| c1_layer(&[("input_size", "3"), ("dilations", d)]);
    assert_eq!(kind(&model("WaveNet", &wavenet_config(&[arr0.clone(), arr1("[65537]")], &[]), "[]", &[])), LoadErrorKind::TooLarge);
    assert_eq!(kind(&model("WaveNet", &wavenet_config(&[arr0, arr1("[1]")], &[]), "[]", &[])), LoadErrorKind::Feature);
    // The layer arrays come before condition_dsp (whose depth bound would fail).
    let cfg = wavenet_config(&[c1_layer(&[("activation", "\"Swish\"")])], &[("condition_dsp", &nested_chain(5))]);
    assert_eq!(kind(&model("WaveNet", &cfg, C1_W, &[])), LoadErrorKind::Activation);
    // The post-stack head comes before head_scale; its out_channels before its kernel_sizes.
    let cfg = wavenet_config(&[c1_layer(&[])], &[("head", r#"{"channels":2,"out_channels":2,"kernel_sizes":"x","activation":"Tanh"}"#)])
        .replace(",\"head_scale\":1.0", "");
    assert!(!cfg.contains("head_scale"));
    assert_eq!(load_err(&model("WaveNet", &cfg, "[]", &[])).to_string(), "unsupported model feature: post-stack head out_channels (2) != 1");
    // A field's type before its zero and too-large checks: 1025 dilations with a string entry.
    let mut many: Vec<String> = (0..1025).map(|_| "1".to_string()).collect();
    many[1024] = "\"x\"".to_string();
    assert_eq!(kind(&c1_with(&[("dilations", &format!("[{}]", many.join(",")))], C1_W)), LoadErrorKind::Parse);
    // Every entry's shape before any entry's name.
    assert_eq!(kind(&c1_with(&[("dilations", "[1,1]"), ("activation", r#"["Swish",3]"#)], C1_W)), LoadErrorKind::Feature);
    // A nested model meets the depth bound when its field is reached: a submodel's max_value first.
    let bad = format!(r#"{{"submodels":[{{"max_value":"x","model":{}}}]}}"#, c1());
    let inner = model("SlimmableContainer", &bad, "[]", &[]);
    assert_eq!(kind(&wrap_condition(inner, 4)), LoadErrorKind::Parse);
    let ok = format!(r#"{{"submodels":[{{"max_value":1,"model":{}}}]}}"#, c1());
    assert_eq!(kind(&wrap_condition(model("SlimmableContainer", &ok, "[]", &[]), 4)), LoadErrorKind::TooLarge);
    load(&wrap_condition(model("SlimmableContainer", &ok, "[]", &[]), 3));
    // The top-level members before the config: weights' type before the architecture name.
    assert_eq!(kind(&model("ConvNet", "{}", "[\"a\"]", &[])), LoadErrorKind::Parse);
    assert_eq!(kind(&model("ConvNet", "{}", "[1]", &[("sample_rate", "\"x\"")])), LoadErrorKind::Parse);
}

#[test]
fn nam_6_11_floats_per_model() {
    // A WaveNet of about 42 M floats of history (ten layers of dilation 65536 over 64 channels)
    // and few weights.
    let d: Vec<String> = (0..10).map(|_| "65536".to_string()).collect();
    let cfg = wavenet_config(
        &[c1_layer(&[("channels", "64"), ("kernel_size", "2"), ("groups_input", "64"), ("dilations", &format!("[{}]", d.join(",")))])],
        &[],
    );
    let n = implied_count(&cfg, "WaveNet");
    let good = model("WaveNet", &cfg, &weights_w(n), &[]);
    let short = model("WaveNet", &cfg, "[]", &[]);
    // Each model's own total is checked: the second submodel's weight count is reported, not the
    // container's sum.
    let both = |a: &str, b: &str| {
        model("SlimmableContainer", &format!(r#"{{"submodels":[{{"max_value":0.5,"model":{a}}},{{"max_value":1,"model":{b}}}]}}"#), "[]", &[])
    };
    assert_eq!(load_err(&both(&good, &short)).kind(), LoadErrorKind::WeightCount);
    // Two valid submodels whose sum exceeds 67 108 864 floats: the container's total fails.
    assert_eq!(load_err(&both(&good, &good)).kind(), LoadErrorKind::TooLarge);
}

/// nam.md 6.12: the bench capture loads, is the specified A2 container (13 802 weights in its
/// one WaveNet submodel) and peaks near 0.1 on an 82.4069 Hz sine of amplitude 0.5.
#[test]
fn nam_6_12_bench_capture() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches/bench-a2.nam");
    let bytes = std::fs::read(path).expect("patches/bench-a2.nam");
    let v = json::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let sub = v.get("config").and_then(|c| c.get("submodels")).and_then(|s| s.array_ref(0)).and_then(|s| s.get("model")).unwrap();
    assert_eq!(sub.get("weights").and_then(|w| w.array_len()), Some(13_802));
    let mut m = Model::from_bytes(&bytes).unwrap();
    assert_eq!(m.architecture(), crate::Architecture::SlimmableContainer);
    assert_eq!(m.sample_rate(), 48000.0);
    assert_eq!(m.receptive_field(), 1 + 2 * (2 * 1023));
    let x: Vec<f32> = (0..48000).map(|i| (0.5 * (2.0 * std::f64::consts::PI * 82.4069 * i as f64 / 48000.0).sin()) as f32).collect();
    let mut y = vec![0.0f32; x.len()];
    m.process(&x, &mut y);
    let peak = y[4800..].iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(peak > 0.03 && peak < 0.3, "peak {peak}");
}
