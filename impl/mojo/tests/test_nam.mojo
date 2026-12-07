# Conformance tests of spec/behavior/nam.md section 11 about the model format, validation and
# inference (C1-C14). Exits nonzero naming the first failure.
#
# C1-C12 check the reference algorithm within 1e-6 absolute, sample by sample and as one buffer
# (this implementation follows 6.6-6.9 in f32 with the substitutions listed in src/nam.mojo).
# C13 and C14 are exact: the category prefix of every message.

from std.sys import exit
from std.collections import List
from std.os import remove
from std.math import sin, pi, tanh, log10
from nam import NamModel, nam_read_file
from nam_json import JsonDoc, json_parse, J_TRUE

def input_x() -> List[Float64]:
    """The input X of section 11."""
    return [0.5, -0.25, 0.75, 0.1, -0.6, 0.3, 0.0, -0.9, 0.2, 0.4, -0.1, 0.65, -0.35, 0.05, 0.8, -0.5]


def wval(i: Int) -> Float64:
    return Float64(2 * (i % 18) - 17) / 40.0


def wts(n: Int) -> String:
    """W(0..n-1) as a JSON array."""
    var s = String("[")
    for i in range(n):
        if i > 0:
            s += ","
        s += String(wval(i))
    return s + "]"


def a1(fields: String) -> String:
    """A1(...) of section 11: later keys override (the last occurrence wins, 6.2)."""
    return "{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false," + fields + "}"


def wavenet(config: String, weights: String, extra: String = "") -> String:
    return "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":" + config + ",\"weights\":" + weights + extra + "}"


def net1(layer: String) -> String:
    return "{\"layers\":[" + layer + "],\"head\":null,\"head_scale\":1.0}"


def parse_floats(s: String) raises -> List[Float64]:
    var out = List[Float64]()
    for p in s.split(" "):
        if p.byte_length() > 0:
            out.append(Float64(String(p)))
    return out^


def check(cond: Bool, what: String) raises:
    if not cond:
        raise Error(what)


def model_of(name: String, text: String) raises -> NamModel:
    try:
        return NamModel.from_string(text)
    except e:
        raise Error(name + ": did not load: " + String(e))


def run_both(name: String, text: String, expected: String) raises:
    """Process X one sample at a time and as one buffer; each within 1e-6 of expected."""
    var exp = parse_floats(expected)
    var m = model_of(name, text)
    var xs = input_x()
    for i in range(16):
        var y = Float64(m.process(Float32(xs[i])))
        check(abs(y - exp[i]) <= 1e-6, name + ": sample " + String(i) + " gave " + String(y) + ", expected " + String(exp[i]))
    var m2 = model_of(name, text)
    var buf = List[Float32]()
    for i in range(16):
        buf.append(Float32(xs[i]))
    m2.process_block(buf, 16)
    for i in range(16):
        var y = Float64(buf[i])
        check(abs(y - exp[i]) <= 1e-6, name + " (buffer): sample " + String(i) + " gave " + String(y) + ", expected " + String(exp[i]))
    # After a reset, the same input gives the same output.
    m.reset()
    for i in range(16):
        var y = Float64(m.process(Float32(xs[i])))
        check(abs(y - exp[i]) <= 1e-6, name + " (after reset): sample " + String(i))


def rejects(name: String, text: String, prefix: String) raises:
    try:
        _ = NamModel.from_string(text)
    except e:
        var msg = String(e)
        check(msg.startswith(prefix), name + ": message `" + msg + "` does not start with `" + prefix + "`")
        return
    raise Error(name + ": loaded, expected `" + prefix + "`")


def rejects_bytes(name: String, var data: List[UInt8], prefix: String) raises:
    try:
        _ = NamModel.from_bytes(data^)
    except e:
        var msg = String(e)
        check(msg.startswith(prefix), name + ": message `" + msg + "` does not start with `" + prefix + "`")
        return
    raise Error(name + ": loaded, expected `" + prefix + "`")


def replace1(s: String, old: String, new: String) raises -> String:
    var i = s.find(old)
    check(i >= 0, "test setup: `" + old + "` not found")
    return String(s[byte=0:i]) + new + String(s[byte=i + old.byte_length():])


comptime PARSE = "failed to parse .nam JSON: "
comptime FEAT = "unsupported model feature: "
comptime LARGE = "model config dimensions are too large to be valid"


def c1_text() -> String:
    return wavenet(
        net1(a1("\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\"")),
        "[1, 2, 0, 0, 1, 0, 1, 1]",
    )


def c3_text() -> String:
    return wavenet(
        net1(a1("\"channels\":1,\"head_size\":1,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\",\"gated\":true")),
        wts(13),
    )


comptime C3_EXP = "-0.001488348 -0.001159187 -0.001723278 -0.000529081 -0.001961375 -0.002462250 -0.001321481 -0.002256828 -0.002895182 -0.001236259 -0.001225384 -0.001553608 -0.000982103 -0.002249249 -0.001229086 -0.000834131"


def nested_cond(depth: Int) -> String:
    """A WaveNet with a condition_dsp chain `depth` deep (each level a 1-channel C1-like model)."""
    var inner = c1_text()
    for _ in range(depth):
        inner = wavenet(
            "{\"layers\":[" + a1("\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\"") + "],\"head\":null,\"head_scale\":1.0,\"condition_dsp\":" + inner + "}",
            "[1, 2, 0, 0, 1, 0, 1, 1]",
        )
    return inner


def bytes_of(s: String) -> List[UInt8]:
    var out = List[UInt8](capacity=s.byte_length())
    for b in s.as_bytes():
        out.append(b)
    return out^


def run_tests() raises:
    # C1
    var c1 = model_of("C1", c1_text())
    check(c1.sample_rate() == 48000.0, "C1: expected rate 48000")
    run_both("C1", c1_text(), "1 0 1.5 0.2 0 0.6 0 0 0.4 0.8 0 1.3 0 0.1 1.6 0")
    # C2
    run_both(
        "C2",
        wavenet(net1(a1("\"channels\":2,\"head_size\":1,\"kernel_size\":2,\"dilations\":[1,2],\"activation\":\"Tanh\",\"head_bias\":true")), wts(42)),
        "0.097398974 0.061252210 0.120894581 0.093166254 0.054788325 0.088213287 0.080550000 0.034007687 0.079226404 0.099583805 0.085039623 0.116735190 0.067886725 0.083975248 0.120433979 0.064833641",
    )
    # C3
    run_both("C3", c3_text(), C3_EXP)
    # C4
    var c4 = wavenet(
        "{\"layers\":[" + a1("\"channels\":2,\"head_size\":1,\"kernel_size\":3,\"dilations\":[1,2],\"activation\":\"Tanh\"") + ","
        + a1("\"input_size\":2,\"channels\":1,\"head_size\":1,\"kernel_size\":2,\"dilations\":[4],\"activation\":\"Tanh\",\"head_bias\":true")
        + "],\"head\":null,\"head_scale\":1.0}",
        wts(59),
        ",\"sample_rate\":44100",
    )
    check(model_of("C4", c4).sample_rate() == 44100.0, "C4: expected rate 44100")
    # receptive field 11, measured: a change to input 0 reaches output 10 and no later output
    var ma = model_of("C4", c4)
    var mb = model_of("C4", c4)
    var differs = List[Bool]()
    for i in range(24):
        var x = Float32(0.25) if i % 3 == 0 else Float32(-0.1)
        var ya = ma.process(x + (Float32(0.5) if i == 0 else Float32(0.0)))
        var yb = mb.process(x)
        differs.append(abs(ya - yb) > 1e-7)
    check(differs[10], "C4: receptive field reaches 10 samples back")
    for i in range(11, 24):
        check(not differs[i], "C4: receptive field 11: output " + String(i) + " ignores input 0")
    run_both("C4", c4, "0.093363337 0.077059075 0.097650670 0.084117226 0.060813267 0.087281890 0.076266862 0.056129985 0.086828709 0.088265710 0.076945476 0.097302079 0.070040941 0.078699052 0.097637378 0.063230917")
    # C5
    run_both(
        "C5",
        "{\"version\":\"0.5.4\",\"architecture\":\"LSTM\",\"config\":{\"input_size\":1,\"hidden_size\":2,\"num_layers\":1},\"weights\":" + wts(39) + "}",
        "-0.451379180 -0.430867791 -0.420955777 -0.416893482 -0.384370774 -0.390304685 -0.389696032 -0.344820082 -0.364789456 -0.383875936 -0.382372081 -0.397061139 -0.384106129 -0.384309858 -0.400133967 -0.381166279",
    )
    # C6
    run_both(
        "C6",
        "{\"version\":\"0.5.4\",\"architecture\":\"LSTM\",\"config\":{\"input_size\":1,\"hidden_size\":1,\"num_layers\":2},\"weights\":" + wts(30) + "}",
        "0.123320065 0.122013159 0.121873625 0.121753469 0.121333234 0.121423215 0.121448465 0.120980866 0.121145003 0.121443510 0.121453315 0.121694982 0.121496961 0.121461965 0.121740445 0.121461980",
    )
    # C7
    run_both(
        "C7",
        wavenet(
            net1("{\"input_size\":1,\"condition_size\":1,\"channels\":2,\"bottleneck\":2,\"kernel_sizes\":[2,3],\"dilations\":[1,2],\"activation\":{\"type\":\"LeakyReLU\",\"negative_slope\":0.1},\"gating_mode\":\"blended\",\"secondary_activation\":null,\"head\":{\"out_channels\":1,\"kernel_size\":2,\"bias\":true},\"head1x1\":{\"active\":true,\"out_channels\":2,\"groups\":1},\"layer1x1\":{\"active\":true,\"groups\":2},\"groups_input\":2,\"groups_input_mixin\":1}"),
            wts(64),
        ),
        "0.002375771 0.005760283 0.005883237 0.006572877 0.005543292 0.005230036 0.005750107 0.005037217 0.004650101 0.005744434 0.006029890 0.006113111 0.006104315 0.005376512 0.006284300 0.006281924",
    )
    # C8
    run_both(
        "C8",
        wavenet(
            net1("{\"input_size\":1,\"condition_size\":1,\"channels\":2,\"bottleneck\":1,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"ReLU\",\"gating_mode\":\"gated\",\"head_size\":1,\"head1x1\":{\"active\":true,\"out_channels\":1},\"conv_pre_film\":{\"shift\":true},\"activation_pre_film\":{\"active\":true,\"shift\":false},\"activation_post_film\":{},\"layer1x1_post_film\":{},\"head1x1_post_film\":{\"shift\":true},\"input_mixin_pre_film\":false}"),
            wts(50),
        ),
        "0.003865696 0.003007313 0.004186317 0.003388724 0.002655942 0.003626574 0.003276841 0.002380102 0.003511167 0.003741836 0.003167033 0.004055512 0.002904056 0.003335257 0.004250109 0.002753327",
    )
    # C9
    run_both(
        "C9",
        wavenet(
            "{\"layers\":[" + a1("\"channels\":2,\"head_size\":2,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\"") + "],\"head\":{\"channels\":3,\"out_channels\":1,\"kernel_sizes\":[2,1],\"activation\":\"Tanh\"},\"head_scale\":1.0}",
            wts(44),
        ),
        "0.119380742 0.119332969 0.118775949 0.118316352 0.120404914 0.120577082 0.119635597 0.121425636 0.121456340 0.119295396 0.119145475 0.118700132 0.119267702 0.120184094 0.118581429 0.119164795",
    )
    # C10
    var d = wavenet(net1(a1("\"channels\":2,\"head_size\":2,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\"")), wts(25))
    run_both(
        "C10",
        wavenet(
            "{\"layers\":[" + a1("\"condition_size\":2,\"channels\":1,\"head_size\":1,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\"") + "],\"head\":null,\"head_scale\":1.0,\"condition_dsp\":" + d + "}",
            wts(10),
        ),
        "0.000130699 0.000142625 0.000134430 0.000091652 0.000204727 0.000200045 0.000141753 0.000234674 0.000232864 0.000119853 0.000140257 0.000128284 0.000136507 0.000196497 0.000102307 0.000134249",
    )
    rejects("C10 (D top-level)", d, FEAT + "top-level WaveNet must be mono-output, ")
    # C11
    run_both(
        "C11",
        "{\"version\":\"0.5.4\",\"architecture\":\"SlimmableContainer\",\"weights\":[],\"sample_rate\":48000,\"config\":{\"submodels\":[{\"max_value\":0.5,\"model\":" + c1_text() + "},{\"max_value\":1.0,\"model\":" + c3_text() + "}]}}",
        C3_EXP,
    )
    # C12
    run_both(
        "C12",
        wavenet(net1("{\"input_size\":1,\"condition_size\":1,\"channels\":1,\"kernel_size\":2,\"dilations\":[1,1],\"activation\":\"Tanh\",\"head_size\":1,\"layer1x1\":{\"active\":false}}"), wts(11)),
        "-0.000691792 -0.000406283 -0.000815776 -0.000335817 -0.000540508 -0.000914705 -0.000517494 -0.000551789 -0.001023079 -0.000599575 -0.000464742 -0.000746516 -0.000331044 -0.000792028 -0.000699599 -0.000249830",
    )

    # C13: rejections, starting from C1.
    var c1t = c1_text()
    rejects("C13 weights cut to 7", replace1(c1t, "[1, 2, 0, 0, 1, 0, 1, 1]", "[1, 2, 0, 0, 1, 0, 1]"),
            "weight count mismatch: config implies 8 weights, file has 7")
    rejects("C13 ConvNet", replace1(c1t, "\"WaveNet\"", "\"ConvNet\""), "unsupported model architecture: \"ConvNet\"")
    rejects("C13 Swish", replace1(c1t, "\"ReLU\"", "\"Swish\""), "unsupported activation function: \"Swish\"")
    rejects("C13 both kernel keys", replace1(c1t, "\"kernel_size\":1,", "\"kernel_size\":1,\"kernel_sizes\":[1],"), PARSE)
    rejects("C13 empty dilations", replace1(c1t, "\"dilations\":[1]", "\"dilations\":[]"), PARSE)
    rejects("C13 mixed gating", replace1(c1t, "\"dilations\":[1]", "\"dilations\":[1,1],\"gating_mode\":[\"none\",\"gated\"]"),
            FEAT + "mixed gating modes")
    rejects("C13 version removed", replace1(c1t, "\"version\":\"0.5.4\",", ""), PARSE)
    rejects("C13 weight \"a\"", replace1(c1t, "[1, 2,", "[\"a\", 2,"), PARSE)
    rejects("C13 LSTM input_size 2",
            "{\"version\":\"0.5.4\",\"architecture\":\"LSTM\",\"config\":{\"input_size\":2,\"hidden_size\":2,\"num_layers\":1},\"weights\":" + wts(39) + "}",
            FEAT + "LSTM input_size != 1")
    rejects("C13 weight 1e40", replace1(c1t, "[1, 2,", "[1e40, 2,"), PARSE + "weight out of range")

    # C14: hostile files never crash.
    rejects("C14 empty file", "", PARSE)
    rejects("C14 []", "[]", PARSE)
    rejects("C14 {weights:{}}", "{\"weights\":{}}", PARSE)
    rejects("C14 channels 100000", replace1(c1t, "\"channels\":1", "\"channels\":100000"), LARGE)
    _ = model_of("C14 condition_dsp nested 4 deep", nested_cond(4))
    rejects("C14 condition_dsp nested 5 deep", nested_cond(5), LARGE)
    rejects("C14 condition_dsp nested 6 deep", nested_cond(6), LARGE)
    var deep = List[UInt8](capacity=1000000)
    for _ in range(1000000):
        deep.append(0x5B)
    try:
        _ = NamModel.from_bytes(deep^)
        raise Error("C14 1 000 000 [: loaded")
    except e:
        var msg = String(e)
        check(msg.startswith(PARSE) and msg.find("nesting too deep") >= 0, "C14 1 000 000 [: got `" + msg + "`")
    var big = List[UInt8](length=65 * 1024 * 1024, fill=0x20)
    rejects_bytes("C14 65 MiB bytes", big^, LARGE)
    var path = String("build/test_nam_65mib.nam")
    try:
        with open(path, "w") as f:
            var chunk = String(" ") * (1024 * 1024)
            for _ in range(65):
                f.write(chunk)
        try:
            _ = NamModel.load(path)
            raise Error("C14 65 MiB file: loaded")
        except e:
            check(String(e).startswith(LARGE), "C14 65 MiB file: got `" + String(e) + "`")
        remove(path)
    except e:
        if String(e).startswith("C14"):
            raise e^
        print("note: could not write", path, "(", e, "); the 65 MiB file case ran from memory only")
    # metadata nesting: level 128 fails, level 127 loads (the top-level object is level 1).
    var m127 = String("[") * 126 + String("]") * 126
    var m128 = String("[") * 127 + String("]") * 127
    _ = model_of("C14 metadata level 127", replace1(c1t, "\"version\":", "\"metadata\":" + m127 + ",\"version\":"))
    try:
        _ = NamModel.from_string(replace1(c1t, "\"version\":", "\"metadata\":" + m128 + ",\"version\":"))
        raise Error("C14 metadata level 128: loaded")
    except e:
        var msg = String(e)
        check(msg.startswith(PARSE) and msg.find("nesting too deep") >= 0, "C14 metadata level 128: got `" + msg + "`")
    # The missing file: a read error, not a build error.
    try:
        _ = NamModel.load("build/does-not-exist.nam")
        raise Error("missing file: loaded")
    except e:
        check(String(e).startswith("could not read build/does-not-exist.nam: "), "missing file: got `" + String(e) + "`")

    # Further 6.11 checks.
    rejects("BOM", "\xef\xbb\xbf" + c1t, PARSE)
    rejects("integer literal 1.0", replace1(c1t, "\"channels\":1", "\"channels\":1.0"), PARSE)
    rejects("integer literal 1e0", replace1(c1t, "\"channels\":1", "\"channels\":1e0"), PARSE)
    rejects("negative channels", replace1(c1t, "\"channels\":1", "\"channels\":-1"), PARSE)
    rejects("zero channels", replace1(c1t, "\"channels\":1", "\"channels\":0"), PARSE)
    rejects("dilation 65537", replace1(c1t, "\"dilations\":[1]", "\"dilations\":[65537]"), LARGE)
    rejects("kernel 4097", replace1(c1t, "\"kernel_size\":1", "\"kernel_size\":4097"), LARGE)
    rejects("in_channels 2", replace1(c1t, "\"head_scale\":1.0", "\"head_scale\":1.0,\"in_channels\":2"), FEAT + "in_channels != 1")
    rejects("in_channels 0", replace1(c1t, "\"head_scale\":1.0", "\"head_scale\":1.0,\"in_channels\":0"), FEAT + "in_channels != 1")
    rejects("groups 0", replace1(c1t, "\"dilations\":[1]", "\"dilations\":[1],\"groups_input\":0"), FEAT + "grouped conv: out (1) and in (1) must both be divisible by groups (0)")
    rejects("condition_size 2 without condition_dsp", replace1(c1t, "\"condition_size\":1", "\"condition_size\":2"), FEAT + "condition_size of layer-array 0 (2) != 1")
    rejects("gating_mode foo", replace1(c1t, "\"dilations\":[1]", "\"dilations\":[1],\"gating_mode\":\"foo\""), FEAT + "gating_mode \"foo\"")
    rejects("activation null", replace1(c1t, "\"ReLU\"", "null"), FEAT + "activation: ")
    rejects("negative_slope null", replace1(c1t, "\"ReLU\"", "{\"type\":\"LeakyReLU\",\"negative_slope\":null}"), FEAT + "activation: ")
    rejects("empty container", "{\"version\":\"0.5.4\",\"architecture\":\"SlimmableContainer\",\"weights\":[],\"config\":{\"submodels\":[]}}", FEAT + "empty SlimmableContainer")
    rejects("post head out_channels 0",
            wavenet("{\"layers\":[" + a1("\"channels\":2,\"head_size\":2,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\"") + "],\"head\":{\"channels\":3,\"out_channels\":0,\"kernel_sizes\":[2,1],\"activation\":\"Tanh\"},\"head_scale\":1.0}", wts(44)),
            FEAT + "post-stack head out_channels (0) != 1")
    rejects("too many weights", replace1(c1t, "[1, 2, 0, 0, 1, 0, 1, 1]", "[" + String("0,") * 8388609 + "0]"), LARGE)
    rejects("floats bound", replace1(c1t, "\"channels\":1,", "\"channels\":4096,\"bottleneck\":4096,").replace("\"dilations\":[1]", "\"dilations\":[" + String("1,") * 3 + "1]"), LARGE)
    var sr0 = model_of("sample_rate null", replace1(c1t, "\"weights\"", "\"sample_rate\":null,\"weights\""))
    check(sr0.sample_rate() == 48000.0, "sample_rate null: expected 48000")
    var srf = model_of("sample_rate 0.5", replace1(c1t, "\"weights\"", "\"sample_rate\":-0.5,\"weights\""))
    check(srf.sample_rate() == -0.5, "sample_rate -0.5 kept")

    # The bench capture loads (6.12) and its output peaks near 0.1 on the 82.4069 Hz sine.
    try:
        var bench = NamModel.load("../../patches/bench-a2.nam")
        check(bench.sample_rate() == 48000.0, "bench: rate")
        var peak: Float32 = 0.0
        for i in range(48000):
            var y = bench.process(Float32(0.5 * sin(2.0 * pi * 82.4069 * Float64(i) / 48000.0)))
            peak = max(peak, abs(y))
        check(peak > 0.02 and peak < 0.5, "bench: peak " + String(peak) + " not near 0.1")
        # Block size does not change the output: blocks of 64 equal one sample at a time.
        var b1 = NamModel.load("../../patches/bench-a2.nam")
        var b2 = NamModel.load("../../patches/bench-a2.nam")
        var buf = List[Float32](length=64, fill=0.0)
        for blk in range(20):
            for i in range(64):
                buf[i] = Float32(0.5 * sin(2.0 * pi * 82.4069 * Float64(blk * 64 + i) / 48000.0))
            var ref1 = List[Float32]()
            for i in range(64):
                ref1.append(b1.process(buf[i]))
            b2.process_block(buf, 64)
            for i in range(64):
                check(buf[i] == ref1[i], "bench: block output differs from per-sample output")
        bench_reference_check("../../patches/bench-a2.nam")
    except e:
        raise Error("bench: " + String(e))


# --- An independent binary64 reference for the bench capture (6.5, 6.6 written out directly) ---
# It covers the features the bench uses (gating "none", Tanh, layer1x1 active, head1x1 inactive,
# a layer head object, groups 1) and checks the registry's NAM comparison criterion: the RMS error
# of the implementation against it is at least 60 dB below the output's RMS.


struct RefConv(Movable):
    var nin: Int
    var nout: Int
    var K: Int
    var d: Int
    var w: List[Float64]
    var b: List[Float64]
    var hist: List[Float64]
    var size: Int
    var pos: Int

    def __init__(out self, doc: JsonDoc, mut cur: Int, nin: Int, nout: Int, K: Int, d: Int, bias: Bool):
        self.nin = nin
        self.nout = nout
        self.K = K
        self.d = d
        self.w = List[Float64]()
        for _ in range(nout * nin * K):
            self.w.append(Float64(Float32(doc.num(cur))))
            cur += 1
        self.b = List[Float64]()
        if bias:
            for _ in range(nout):
                self.b.append(Float64(Float32(doc.num(cur))))
                cur += 1
        self.size = (K - 1) * d + 1
        self.hist = List[Float64](length=self.size * nin, fill=0.0)
        self.pos = 0

    def step(mut self, x: List[Float64]) -> List[Float64]:
        for j in range(self.nin):
            self.hist[self.pos * self.nin + j] = x[j]
        var y = List[Float64](length=self.nout, fill=0.0)
        for o in range(self.nout):
            var acc = self.b[o] if len(self.b) > 0 else 0.0
            for k in range(self.K):
                var idx = self.pos - (self.K - 1 - k) * self.d
                if idx < 0:
                    idx += self.size
                for j in range(self.nin):
                    acc += self.w[(o * self.nin + j) * self.K + k] * self.hist[idx * self.nin + j]
            y[o] = acc
        self.pos = (self.pos + 1) % self.size
        return y^


def bench_reference_check(path: String) raises:
    var data = nam_read_file(path)
    var doc = json_parse(data^)
    var sub = doc.get(doc.items(doc.get(doc.get(0, "config"), "submodels"))[0], "model")
    var cfg = doc.get(sub, "config")
    var cur = doc.get(sub, "weights") + 1
    var convs = List[RefConv]()
    var shape = List[Int]()  # per array: number of layers, C, H
    for arr in doc.items(doc.get(cfg, "layers")):
        var ins = Int(doc.num(doc.get(arr, "input_size")))
        var C = Int(doc.num(doc.get(arr, "channels")))
        var dil = doc.items(doc.get(arr, "dilations"))
        var ks = doc.items(doc.get(arr, "kernel_sizes"))
        var hd = doc.get(arr, "head")
        var H = Int(doc.num(doc.get(hd, "out_channels")))
        var KH = Int(doc.num(doc.get(hd, "kernel_size")))
        var hb = doc.k(doc.get(hd, "bias")) == J_TRUE
        convs.append(RefConv(doc, cur, ins, C, 1, 1, False))
        for l in range(len(dil)):
            convs.append(RefConv(doc, cur, C, C, Int(doc.num(ks[l])), Int(doc.num(dil[l])), True))
            convs.append(RefConv(doc, cur, 1, C, 1, 1, False))
            convs.append(RefConv(doc, cur, C, C, 1, 1, True))
        convs.append(RefConv(doc, cur, C, H, KH, 1, hb))
        shape.append(len(dil))
        shape.append(C)
        shape.append(H)
    var scale = Float64(Float32(doc.num(cur)))
    cur += 1
    check(cur == doc.end(doc.get(sub, "weights")), "bench reference: weight count")
    var m = NamModel.load(path)
    var err2: Float64 = 0.0
    var out2: Float64 = 0.0
    var maxd: Float64 = 0.0
    for t in range(48000):
        var x = Float64(Float32(0.5 * sin(2.0 * pi * 82.4069 * Float64(t) / 48000.0)))
        var s = List[Float64]()
        s.append(x)
        var c = List[Float64]()
        c.append(x)
        var hprev = List[Float64](length=shape[1], fill=0.0)
        var ci = 0
        for ai in range(len(shape) // 3):
            var nl = shape[ai * 3]
            var u = convs[ci].step(s)
            ci += 1
            var acc = hprev.copy()
            for _ in range(nl):
                var p = convs[ci].step(u)
                var q = convs[ci + 1].step(c)
                var a = List[Float64]()
                for i in range(len(p)):
                    a.append(tanh(p[i] + q[i]))
                for i in range(len(a)):
                    acc[i] += a[i]
                var r = convs[ci + 2].step(a)
                for i in range(len(u)):
                    u[i] += r[i]
                ci += 3
            hprev = convs[ci].step(acc)
            ci += 1
            s = u^
        var yref = scale * hprev[0]
        var y = Float64(m.process(Float32(x)))
        err2 += (y - yref) * (y - yref)
        out2 += yref * yref
        maxd = max(maxd, abs(y - yref))
    var db = 10.0 * log10(err2 / out2)
    print("bench capture vs binary64 reference: RMS error", db, "dB relative to the output RMS; max |diff|", maxd)
    check(db <= -60.0, "bench reference: RMS error " + String(db) + " dB, not 60 dB below the output")


def main():
    try:
        run_tests()
    except e:
        print("FAIL:", e)
        exit(1)
    print("test_nam: all checks passed")
