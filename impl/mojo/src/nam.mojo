# The .nam model format and inference (spec/behavior/nam.md 6, 7.1, 7.2).
#
# Written from spec/behavior/nam.md alone. The format, validation, bounds and messages are the
# exact tier (6.2-6.5, 6.7-6.9, 6.11); the forward pass is the comparable tier (6.6, 6.7, 6.9).
#
# SUBSTITUTIONS (comparable tier; for Implementation.lean)
#  S1 Summation order and FMA. Every conv and LSTM matrix product is evaluated output-row-
#     parallel with SIMD fused multiply-adds: an output starts at its bias (or 0), then adds
#     taps k ascending, then inputs j ascending, the reference order, but each step is one
#     fused multiply-add (one rounding instead of two). Allowed by nam.md 11 ("with or
#     without fused multiply-add").
#  S2 Dense groups. A grouped conv is stored densely with zero weights outside its group;
#     the extra products are 0 * x added to the sum, exact for finite x.
#  S3 Activations. tanh and exp (in sigmoid) are Mojo's f32 SIMD library functions (measured
#     maximum error of tanh against binary64: 2.7e-7 absolute). LeakyReLU is evaluated as
#     max(x, 0) + slope * min(x, 0), which equals the reference for every finite x.
#  S4 Block-wise inference. process_block runs the model stage by stage over chunks of up to
#     64 frames (each conv, activation and sum of a layer over every frame of the chunk before
#     the next stage; a layer without FiLM sites runs this way, one with FiLM frame by frame);
#     a conv evaluates 4 consecutive frames together so they share each weight load. The
#     per-frame arithmetic is the same as process(), so the output does not depend on the block
#     size (bit-identical to n calls of process, tested on the bench capture).
#  S5 Container. A SlimmableContainer validates and counts every submodel (6.8, 6.11) but
#     allocates and runs only the last one (the only one maqam runs).
#  Everything else follows 6.6 and 6.7 in binary32. Measured: C1-C12 within 1e-6; the bench
#  capture against a binary64 reference of 6.6 (tests/test_nam.mojo): RMS error -135 dB
#  relative to the output RMS (the criterion is -60 dB).
#
# REAL TIME (7.1, 7.2): load() allocates every buffer (one float arena per model, rings for
# every conv history, per-chunk scratch); process() and process_block() only read and write
# that arena: no allocation, free, lock or system call. A conv's history ring holds
# (K-1)*d + 4 frames (4 frames are written ahead); vectors are padded to 8 lanes, so the
# arena can exceed 6.11's float count (which is computed by 6.11's formula, not from it).
#
# ENGINE USE: prefer process_block (bench capture, 64 frames: ~21 us) to 64 calls of process
# (~100 us). To tell a read error from a build error, call nam_read_file(path) (raises
# "could not read {path}: {reason}", or 6.11's 64 MiB message) and then
# NamModel.from_bytes(data^) (raises 6.11's message); load(path) does both.

from std.math import tanh, exp, isfinite
from std.collections import List
from std.os.path import getsize
from nam_json import (
    JsonDoc, json_parse, J_NULL, J_FALSE, J_TRUE, J_NUM, J_INT, J_STR, J_ARR, J_OBJ,
)

comptime FP = Pointer[Float32, MutAnyOrigin]
comptime IP = Pointer[Int, MutAnyOrigin]

comptime P_PARSE = "failed to parse .nam JSON: "
comptime P_FEAT = "unsupported model feature: "
comptime P_LARGE = "model config dimensions are too large to be valid"

comptime MAX_FILE = 64 * 1024 * 1024
comptime MAX_WEIGHTS = 8388608
comptime MAX_DIM = 4096
comptime MAX_KERNEL = 4096
comptime MAX_DILATION = 65536
comptime MAX_COUNT = 1024
comptime MAX_DEPTH = 4
comptime MAX_FLOATS = 67108864

comptime ARCH_WAVENET = 0
comptime ARCH_LSTM = 1
comptime ARCH_CONTAINER = 2

comptime ACT_TANH = 0
comptime ACT_RELU = 1
comptime ACT_SIGMOID = 2
comptime ACT_LEAKY = 3

comptime GATE_NONE = 0
comptime GATE_GATED = 1
comptime GATE_BLENDED = 2

comptime MAXB = 64  # frames per internal chunk
comptime GROUP = 4  # frames a conv evaluates together (sharing each weight load)


def _err_parse(d: String) -> Error:
    return Error(String(P_PARSE) + d)


def _err_feat(d: String) -> Error:
    return Error(String(P_FEAT) + d)


def _err_large(d: String) -> Error:
    return Error(String(P_LARGE) + ": " + d)


@always_inline
def _pad8(n: Int) -> Int:
    return (n + 7) // 8 * 8


# ---------------------------------------------------------------------------------------------
# Validated configuration (6.2-6.9, 6.11)
# ---------------------------------------------------------------------------------------------


@fieldwise_init
struct Act(Copyable, ImplicitlyCopyable, Movable):
    var code: Int
    var slope: Float32


@fieldwise_init
struct LayerCfg(Copyable, ImplicitlyCopyable, Movable):
    var K: Int
    var d: Int
    var f: Act
    var g: Act


struct ArrayCfg(Copyable, Movable):
    var in_size: Int
    var cond: Int
    var C: Int
    var B: Int
    var gating: Int
    var gi: Int
    var gim: Int
    var H: Int
    var KH: Int
    var hbias: Bool
    var l1a: Bool
    var l1g: Int
    var h1a: Bool
    var HO: Int
    var h1g: Int
    var film_a: List[Bool]
    var film_s: List[Bool]
    var film_g: List[Int]
    var layers: List[LayerCfg]
    var M: Int
    var HC: Int

    def __init__(out self):
        self.in_size = 0
        self.cond = 0
        self.C = 0
        self.B = 0
        self.gating = GATE_NONE
        self.gi = 1
        self.gim = 1
        self.H = 0
        self.KH = 1
        self.hbias = False
        self.l1a = True
        self.l1g = 1
        self.h1a = False
        self.HO = 0
        self.h1g = 1
        self.film_a = List[Bool](length=8, fill=False)
        self.film_s = List[Bool](length=8, fill=False)
        self.film_g = List[Int](length=8, fill=1)
        self.layers = List[LayerCfg]()
        self.M = 0
        self.HC = 0

    def film_dim(self, s: Int) -> Int:
        """D[s] of 6.4: C, M, cond, M, M, B, C, HO."""
        if s == 0 or s == 6:
            return self.C
        if s == 1 or s == 3 or s == 4:
            return self.M
        if s == 2:
            return self.cond
        if s == 5:
            return self.B
        return self.HO

    def film_rows(self, s: Int) -> Int:
        return 2 * self.film_dim(s) if self.film_s[s] else self.film_dim(s)


struct ModelCfg(Copyable, Movable):
    var arch: Int
    var sr: Float64
    var wnode: Int
    var wlen: Int
    var arrays: List[ArrayCfg]
    var has_post: Bool
    var post_ch: Int
    var post_k: List[Int]
    var post_act: Act
    var cond: Int
    var N: Int
    var L: Int
    var subs: List[Int]
    var outch: Int
    var floats: Float64
    var wcount: Int

    def __init__(out self):
        self.arch = ARCH_WAVENET
        self.sr = 48000.0
        self.wnode = -1
        self.wlen = 0
        self.arrays = List[ArrayCfg]()
        self.has_post = False
        self.post_ch = 0
        self.post_k = List[Int]()
        self.post_act = Act(ACT_TANH, 0.01)
        self.cond = -1
        self.N = 0
        self.L = 0
        self.subs = List[Int]()
        self.outch = 1
        self.floats = 0.0
        self.wcount = 0


def _act_name(name: String, slope: Float32) raises -> Act:
    if name == "Tanh":
        return Act(ACT_TANH, slope)
    if name == "ReLU":
        return Act(ACT_RELU, slope)
    if name == "Sigmoid":
        return Act(ACT_SIGMOID, slope)
    if name == "LeakyReLU":
        return Act(ACT_LEAKY, slope)
    raise Error("unsupported activation function: \"" + name + "\"")


def _groups(inn: Int, outn: Int, g: Int) raises:
    if g < 1 or outn % g != 0 or inn % g != 0:
        raise _err_feat(
            "grouped conv: out (" + String(outn) + ") and in (" + String(inn)
            + ") must both be divisible by groups (" + String(g) + ")"
        )


struct _Checker(Movable):
    """Runs the checks of 6.11 in their order and records each model's configuration."""

    var doc: JsonDoc
    var models: List[ModelCfg]

    def __init__(out self, var doc: JsonDoc):
        self.doc = doc^
        self.models = List[ModelCfg]()

    # --- field readers -------------------------------------------------------------------------

    def _toint(self, i: Int) -> Int:
        var v = self.doc.num(i)
        if v > 1.0e15:
            return 1000000000000000
        return Int(v)

    def _is_count(self, i: Int) -> Bool:
        """A JSON integer literal with a non-negative value (6.2)."""
        return self.doc.k(i) == J_INT and not (self.doc.num(i) < 0.0)

    def count(self, obj: Int, key: String, required: Bool, default: Int) raises -> Int:
        var i = self.doc.get(obj, key)
        if i < 0:
            if required:
                raise _err_parse("missing field `" + key + "`")
            return default
        if not self._is_count(i):
            raise _err_parse("`" + key + "` must be a non-negative integer, found " + _short(self.doc.dump(i)))
        return self._toint(i)

    def dim(self, v: Int, what: String, maxv: Int) raises:
        if v == 0:
            raise _err_parse("zero dimension: " + what)
        if v > maxv:
            raise _err_large(what + " = " + String(v) + " exceeds " + String(maxv))

    def boolean(self, obj: Int, key: String, default: Bool) raises -> Bool:
        var i = self.doc.get(obj, key)
        if i < 0:
            return default
        var kd = self.doc.k(i)
        if kd == J_TRUE:
            return True
        if kd == J_FALSE:
            return False
        raise _err_parse("`" + key + "` must be a boolean, found " + _short(self.doc.dump(i)))

    def int_list(self, node: Int, what: String, n: Int, maxv: Int, scalar_ok: Bool) raises -> List[Int]:
        """A scalar for all n entries (when scalar_ok) or a list of length n (n < 0: any
        non-empty length up to 1024). Phases: entry types, length, then each entry's bounds."""
        var out = List[Int]()
        if scalar_ok and self.doc.k(node) == J_INT:
            if not self._is_count(node):
                raise _err_parse("`" + what + "` must be a non-negative integer")
            var v = self._toint(node)
            self.dim(v, what, maxv)
            for _ in range(n):
                out.append(v)
            return out^
        if not self.doc.is_arr(node):
            raise _err_parse("`" + what + "` has the wrong type: " + _short(self.doc.dump(node)))
        var it = self.doc.items(node)
        for c in it:
            if not self._is_count(c):
                raise _err_parse("`" + what + "` entries must be non-negative integers")
        if n >= 0 and len(it) != n:
            raise _err_parse("`" + what + "` has " + String(len(it)) + " entries, expected " + String(n))
        if n < 0:
            if len(it) == 0:
                raise _err_parse("zero dimension: `" + what + "` is empty")
            if len(it) > MAX_COUNT:
                raise _err_large(what + " has " + String(len(it)) + " entries, over " + String(MAX_COUNT))
        for c in it:
            var v = self._toint(c)
            self.dim(v, what + " entry", maxv)
            out.append(v)
        return out^

    def act_type_ok(self, i: Int) raises:
        var kd = self.doc.k(i)
        if kd != J_STR and kd != J_OBJ:
            raise _err_feat("activation: " + _short(self.doc.dump(i)))

    def act_value(self, i: Int) raises -> Act:
        if self.doc.is_str(i):
            return _act_name(self.doc.str(i), 0.01)
        var t = self.doc.get(i, "type")
        if t < 0 or not self.doc.is_str(t):
            raise _err_feat("activation: " + _short(self.doc.dump(i)))
        var slope: Float32 = 0.01
        var s = self.doc.get(i, "negative_slope")
        if s >= 0:
            if not self.doc.is_num(s):
                raise _err_feat("activation: " + _short(self.doc.dump(i)))
            slope = Float32(self.doc.num(s))
        return _act_name(self.doc.str(t), slope)

    def act_list(self, node: Int, n: Int, null_is_sigmoid: Bool) raises -> List[Act]:
        var out = List[Act]()
        var sig = Act(ACT_SIGMOID, 0.01)
        if null_is_sigmoid and self.doc.is_null(node):
            for _ in range(n):
                out.append(sig)
            return out^
        if self.doc.is_arr(node):
            var it = self.doc.items(node)
            for c in it:
                if not (null_is_sigmoid and self.doc.is_null(c)):
                    self.act_type_ok(c)
            if len(it) != n:
                raise _err_parse("activation list has " + String(len(it)) + " entries, expected " + String(n))
            for c in it:
                if null_is_sigmoid and self.doc.is_null(c):
                    out.append(sig)
                else:
                    out.append(self.act_value(c))
            return out^
        self.act_type_ok(node)
        var a = self.act_value(node)
        for _ in range(n):
            out.append(a)
        return out^

    # --- models --------------------------------------------------------------------------------

    def model(mut self, node: Int, depth: Int, mono: Bool) raises -> Int:
        """Check the complete model at node in 6.11's order; return its index in self.models."""
        if not self.doc.is_obj(node):
            raise _err_parse("a model must be a JSON object, found " + _short(self.doc.dump(node)))
        var m = ModelCfg()
        var v = self.doc.get(node, "version")
        if v < 0:
            raise _err_parse("missing field `version`")
        if not self.doc.is_str(v):
            raise _err_parse("`version` must be a string")
        var a = self.doc.get(node, "architecture")
        if a < 0:
            raise _err_parse("missing field `architecture`")
        if not self.doc.is_str(a):
            raise _err_parse("`architecture` must be a string")
        var cfg = self.doc.get(node, "config")
        if cfg < 0:
            raise _err_parse("missing field `config`")
        if not self.doc.is_obj(cfg):
            raise _err_parse("`config` must be an object")
        var w = self.doc.get(node, "weights")
        if w < 0:
            raise _err_parse("missing field `weights`")
        if not self.doc.is_arr(w):
            raise _err_parse("`weights` must be an array")
        # The elements of a numbers-only array are the scalar nodes w+1 .. end-1.
        var wend = self.doc.end(w)
        var c = w + 1
        while c < wend:
            if not self.doc.is_num(c):
                raise _err_parse("weights must be numbers, found " + _short(self.doc.dump(c)))
            c = self.doc.next(c)
        var wlen = wend - w - 1
        if wlen > MAX_WEIGHTS:
            raise _err_large("weights has " + String(wlen) + " entries, over " + String(MAX_WEIGHTS))
        for c2 in range(w + 1, wend):
            if not isfinite(Float32(self.doc.num(c2))):
                raise _err_parse("weight out of range")
        m.wnode = w
        m.wlen = wlen
        var sr = self.doc.get(node, "sample_rate")
        if sr >= 0 and not self.doc.is_null(sr):
            if not self.doc.is_num(sr):
                raise _err_parse("`sample_rate` must be a number or null")
            m.sr = self.doc.num(sr)
        var arch = self.doc.str(a)
        if arch == "WaveNet":
            m.arch = ARCH_WAVENET
            self.wavenet(m, cfg, depth, mono)
        elif arch == "LSTM":
            m.arch = ARCH_LSTM
            self.lstm(m, cfg)
        elif arch == "SlimmableContainer":
            m.arch = ARCH_CONTAINER
            self.container(m, cfg, depth, mono)
        else:
            raise Error("unsupported model architecture: \"" + arch + "\"")
        # The floats bound (its own plus nested), then the weight count.
        if m.floats > Float64(MAX_FLOATS):
            raise _err_large(
                "built model needs " + String(Int(min(m.floats, 9.0e18))) + " floats, over " + String(MAX_FLOATS)
            )
        if m.arch != ARCH_CONTAINER and m.wcount != m.wlen:
            raise Error(
                "weight count mismatch: config implies " + String(m.wcount) + " weights, file has " + String(m.wlen)
            )
        self.models.append(m^)
        return len(self.models) - 1

    def nested(mut self, node: Int, depth: Int, mono: Bool, what: String) raises -> Int:
        if depth > MAX_DEPTH:
            raise _err_large(what + " nested deeper than " + String(MAX_DEPTH) + " levels")
        return self.model(node, depth, mono)

    def lstm(mut self, mut m: ModelCfg, cfg: Int) raises:
        var ins = self.count(cfg, "input_size", True, 0)
        if ins == 0:
            raise _err_parse("zero dimension: LSTM input_size")
        if ins != 1:
            raise _err_feat("LSTM input_size != 1")
        var N = self.count(cfg, "hidden_size", True, 0)
        self.dim(N, "hidden_size", MAX_DIM)
        var L = self.count(cfg, "num_layers", True, 0)
        self.dim(L, "num_layers", MAX_COUNT)
        m.N = N
        m.L = L
        m.outch = 1
        var wc = 0
        for l in range(L):
            var inn = 1 if l == 0 else N
            wc += 4 * N * (inn + N) + 4 * N + 2 * N
        wc += N + 1
        m.wcount = wc
        m.floats = Float64(wc) + Float64(L * 2 * N + 4 * N)

    def container(mut self, mut m: ModelCfg, cfg: Int, depth: Int, mono: Bool) raises:
        var s = self.doc.get(cfg, "submodels")
        if s < 0:
            raise _err_parse("missing field `submodels`")
        if not self.doc.is_arr(s):
            raise _err_parse("`submodels` must be an array")
        var it = self.doc.items(s)
        for c in it:
            if not self.doc.is_obj(c):
                raise _err_parse("a submodel must be an object")
        if len(it) == 0:
            raise _err_feat("empty SlimmableContainer")
        if len(it) > MAX_COUNT:
            raise _err_large("more than " + String(MAX_COUNT) + " submodels")
        var total: Float64 = 0.0
        for c in it:
            var mv = self.doc.get(c, "max_value")
            if mv < 0:
                raise _err_parse("missing field `max_value`")
            if not self.doc.is_num(mv):
                raise _err_parse("`max_value` must be a number")
            var mo = self.doc.get(c, "model")
            if mo < 0:
                raise _err_parse("missing field `model`")
            if not self.doc.is_obj(mo):
                raise _err_parse("`model` must be an object")
            var idx = self.nested(mo, depth + 1, mono, "submodel")
            m.subs.append(idx)
            total += self.models[idx].floats
        m.outch = self.models[m.subs[len(m.subs) - 1]].outch
        m.floats = total
        m.wcount = 0

    def wavenet(mut self, mut m: ModelCfg, cfg: Int, depth: Int, mono: Bool) raises:
        var cd_node = self.doc.get(cfg, "condition_dsp")
        var has_cond = cd_node >= 0 and not self.doc.is_null(cd_node)
        # layers
        var ln = self.doc.get(cfg, "layers")
        if ln < 0:
            raise _err_parse("missing field `layers`")
        if not self.doc.is_arr(ln):
            raise _err_parse("`layers` must be an array")
        var arrs = self.doc.items(ln)
        for c in arrs:
            if not self.doc.is_obj(c):
                raise _err_parse("a layer-array must be an object")
        if len(arrs) == 0:
            raise _err_parse("zero dimension: `layers` is empty")
        if len(arrs) > MAX_COUNT:
            raise _err_large("more than " + String(MAX_COUNT) + " layer-arrays")
        var prevC = 1
        for ai in range(len(arrs)):
            var ac = self.layer_array(arrs[ai], ai, prevC, has_cond)
            prevC = ac.C
            m.arrays.append(ac^)
        # post-stack head
        var hn = self.doc.get(cfg, "head")
        if hn >= 0 and not self.doc.is_null(hn):
            if not self.doc.is_obj(hn):
                raise _err_parse("`head` must be an object or null")
            m.has_post = True
            var ch = self.count(hn, "channels", True, 0)
            self.dim(ch, "post-stack head channels", MAX_DIM)
            m.post_ch = ch
            var oc = self.count(hn, "out_channels", True, 0)
            if oc != 1:
                raise _err_feat("post-stack head out_channels (" + String(oc) + ") != 1")
            var ks = self.doc.get(hn, "kernel_sizes")
            if ks < 0:
                raise _err_parse("missing field `kernel_sizes`")
            m.post_k = self.int_list(ks, "post-stack head kernel_sizes", -1, MAX_KERNEL, False)
            var an = self.doc.get(hn, "activation")
            if an < 0:
                raise _err_parse("missing field `activation`")
            self.act_type_ok(an)
            m.post_act = self.act_value(an)
        # head_scale
        var hs = self.doc.get(cfg, "head_scale")
        if hs < 0:
            raise _err_parse("missing field `head_scale`")
        if not self.doc.is_num(hs):
            raise _err_parse("`head_scale` must be a number")
        # in_channels
        var ic = self.doc.get(cfg, "in_channels")
        if ic >= 0:
            if not self._is_count(ic):
                raise _err_parse("`in_channels` must be a non-negative integer")
            if self._toint(ic) != 1:
                raise _err_feat("in_channels != 1")
        # condition_dsp
        var cond_out = 1
        var cond_floats: Float64 = 0.0
        if has_cond:
            if not self.doc.is_obj(cd_node):
                raise _err_parse("`condition_dsp` must be an object or null")
            var ci = self.nested(cd_node, depth + 1, False, "condition_dsp")
            m.cond = ci
            cond_out = self.models[ci].outch
            cond_floats = self.models[ci].floats
        # derived checks: condition_dsp channels, head carry, groups, mono output
        if has_cond:
            for ai in range(len(m.arrays)):
                if m.arrays[ai].cond != cond_out:
                    raise _err_feat(
                        "condition_size of layer-array " + String(ai) + " (" + String(m.arrays[ai].cond)
                        + ") != condition_dsp output channels (" + String(cond_out) + ")"
                    )
        for ai in range(1, len(m.arrays)):
            if m.arrays[ai].HC != m.arrays[ai - 1].H:
                raise _err_feat(
                    "layer-array head-carry width mismatch: layer-array " + String(ai) + " carries "
                    + String(m.arrays[ai].HC) + " but layer-array " + String(ai - 1) + " heads "
                    + String(m.arrays[ai - 1].H)
                )
        for ai in range(len(m.arrays)):
            ref ac = m.arrays[ai]
            _groups(ac.C, ac.M, ac.gi)
            _groups(ac.cond, ac.M, ac.gim)
            if ac.l1a:
                _groups(ac.B, ac.C, ac.l1g)
            if ac.h1a:
                _groups(ac.B, ac.HO, ac.h1g)
            for s in range(8):
                if ac.film_a[s]:
                    _groups(ac.cond, ac.film_rows(s), ac.film_g[s])
        var lastH = m.arrays[len(m.arrays) - 1].H
        if m.has_post:
            m.outch = 1
        else:
            m.outch = lastH
            if mono and lastH != 1:
                raise _err_feat(
                    "top-level WaveNet must be mono-output, but produces " + String(lastH)
                    + " channels (a multi-channel WaveNet is only valid as a nested condition_dsp)"
                )
        # weights, histories, scratch (6.11), in binary64 so no count can overflow
        var wc: Float64 = 0.0
        var hist: Float64 = 0.0
        var scr: Float64 = 0.0
        for ai in range(len(m.arrays)):
            ref ac = m.arrays[ai]
            var C = Float64(ac.C)
            var M = Float64(ac.M)
            var B = Float64(ac.B)
            var cnd = Float64(ac.cond)
            wc += C * Float64(ac.in_size)
            for ly in ac.layers:
                wc += M * C * Float64(ly.K) / Float64(ac.gi) + M
                hist += Float64(ly.K - 1) * Float64(ly.d) * C
                wc += M * cnd / Float64(ac.gim)
                if ac.l1a:
                    wc += C * B / Float64(ac.l1g) + C
                if ac.h1a:
                    wc += Float64(ac.HO) * B / Float64(ac.h1g) + Float64(ac.HO)
                for s in range(8):
                    if ac.film_a[s]:
                        var R = Float64(ac.film_rows(s))
                        wc += R * cnd / Float64(ac.film_g[s]) + R
            wc += Float64(ac.H) * Float64(ac.HC) * Float64(ac.KH) + (Float64(ac.H) if ac.hbias else 0.0)
            hist += Float64(ac.KH - 1) * Float64(ac.HC)
            scr += Float64(ac.in_size) + C + 2.0 * M + B + Float64(ac.HO) + Float64(ac.HC) + Float64(ac.H)
            for s in range(8):
                if ac.film_a[s]:
                    scr += Float64(ac.film_rows(s))
        if m.has_post:
            var cin = Float64(lastH)
            for i in range(len(m.post_k)):
                var cout = 1.0 if i == len(m.post_k) - 1 else Float64(m.post_ch)
                wc += cout * cin * Float64(m.post_k[i]) + cout
                hist += Float64(m.post_k[i] - 1) * cin
                scr += cout
                cin = Float64(m.post_ch)
        wc += 1.0
        m.floats = wc + hist + scr + cond_floats
        m.wcount = Int(min(wc, 9.0e18))

    def layer_array(mut self, o: Int, ai: Int, prevC: Int, has_cond: Bool) raises -> ArrayCfg:
        var ac = ArrayCfg()
        var ins = self.count(o, "input_size", True, 0)
        if ins == 0:
            raise _err_parse("zero dimension: input_size of layer-array " + String(ai))
        var expect = 1 if ai == 0 else prevC
        if ins != expect:
            raise _err_feat(
                "input_size of layer-array " + String(ai) + " (" + String(ins) + ") != " + String(expect)
            )
        ac.in_size = ins
        var cs = self.count(o, "condition_size", True, 0)
        self.dim(cs, "condition_size", MAX_DIM)
        if not has_cond and cs != 1:
            raise _err_feat("condition_size of layer-array " + String(ai) + " (" + String(cs) + ") != 1")
        ac.cond = cs
        var C = self.count(o, "channels", True, 0)
        self.dim(C, "channels", MAX_DIM)
        ac.C = C
        var B = self.count(o, "bottleneck", False, C)
        self.dim(B, "bottleneck", MAX_DIM)
        ac.B = B
        var dn = self.doc.get(o, "dilations")
        if dn < 0:
            raise _err_parse("missing field `dilations`")
        var dil = self.int_list(dn, "dilations", -1, MAX_DILATION, False)
        var n = len(dil)
        var k1 = self.doc.get(o, "kernel_size")
        var k2 = self.doc.get(o, "kernel_sizes")
        if (k1 >= 0) == (k2 >= 0):
            raise _err_parse("exactly one of `kernel_size` and `kernel_sizes` is required")
        var kn = k1 if k1 >= 0 else k2
        var ks = self.int_list(kn, "kernel_size", n, MAX_KERNEL, True)
        var an = self.doc.get(o, "activation")
        if an < 0:
            raise _err_parse("missing field `activation`")
        var acts = self.act_list(an, n, False)
        var gm = self.doc.get(o, "gating_mode")
        var gating = GATE_NONE
        if gm >= 0:
            var names = List[String]()
            if self.doc.is_str(gm):
                for _ in range(n):
                    names.append(self.doc.str(gm))
            elif self.doc.is_arr(gm):
                var it = self.doc.items(gm)
                for c in it:
                    if not self.doc.is_str(c):
                        raise _err_parse("`gating_mode` entries must be strings")
                if len(it) != n:
                    raise _err_parse("`gating_mode` has " + String(len(it)) + " entries, expected " + String(n))
                for c in it:
                    names.append(self.doc.str(c))
            else:
                raise _err_parse("`gating_mode` must be a string or a list of strings")
            for nm in names:
                if nm != "none" and nm != "gated" and nm != "blended":
                    raise _err_feat("gating_mode \"" + nm + "\"")
            for nm in names:
                if nm != names[0]:
                    raise _err_feat("mixed gating modes")
            var g0 = names[0]
            gating = GATE_NONE if g0 == "none" else (GATE_GATED if g0 == "gated" else GATE_BLENDED)
        else:
            if self.boolean(o, "gated", False):
                gating = GATE_GATED
        ac.gating = gating
        var sn = self.doc.get(o, "secondary_activation")
        var secs: List[Act]
        if sn < 0:
            secs = List[Act](length=n, fill=Act(ACT_SIGMOID, 0.01))
        else:
            secs = self.act_list(sn, n, True)
        ac.gi = self.count(o, "groups_input", False, 1)
        ac.gim = self.count(o, "groups_input_mixin", False, 1)
        var hn = self.doc.get(o, "head")
        if hn >= 0 and not self.doc.is_null(hn):
            if not self.doc.is_obj(hn):
                raise _err_parse("layer `head` must be an object or null")
            var H = self.count(hn, "out_channels", True, 0)
            self.dim(H, "head out_channels", MAX_DIM)
            var KH = self.count(hn, "kernel_size", True, 0)
            self.dim(KH, "head kernel_size", MAX_KERNEL)
            ac.H = H
            ac.KH = KH
            ac.hbias = self.boolean(hn, "bias", True)
        else:
            var H = self.count(o, "head_size", True, 0)
            self.dim(H, "head_size", MAX_DIM)
            ac.H = H
            ac.KH = 1
            ac.hbias = self.boolean(o, "head_bias", False)
        var l1 = self.doc.get(o, "layer1x1")
        if l1 >= 0 and not self.doc.is_null(l1):
            if not self.doc.is_obj(l1):
                raise _err_parse("`layer1x1` must be an object or null")
            ac.l1a = self.boolean(l1, "active", True)
            ac.l1g = self.count(l1, "groups", False, 1)
        var h1 = self.doc.get(o, "head1x1")
        ac.HO = C
        if h1 >= 0 and not self.doc.is_null(h1):
            if not self.doc.is_obj(h1):
                raise _err_parse("`head1x1` must be an object or null")
            ac.h1a = self.boolean(h1, "active", False)
            var ho = self.count(h1, "out_channels", False, C)
            self.dim(ho, "head1x1 out_channels", MAX_DIM)
            ac.HO = ho
            ac.h1g = self.count(h1, "groups", False, 1)
        var sites = List[String]()
        sites.append("conv_pre_film")
        sites.append("conv_post_film")
        sites.append("input_mixin_pre_film")
        sites.append("input_mixin_post_film")
        sites.append("activation_pre_film")
        sites.append("activation_post_film")
        sites.append("layer1x1_post_film")
        sites.append("head1x1_post_film")
        for s in range(8):
            var f = self.doc.get(o, sites[s])
            if f < 0 or self.doc.is_null(f) or self.doc.k(f) == J_FALSE:
                continue
            if not self.doc.is_obj(f):
                raise _err_parse("`" + sites[s] + "` must be an object, null or false")
            ac.film_a[s] = self.boolean(f, "active", True)
            ac.film_s[s] = self.boolean(f, "shift", True)
            ac.film_g[s] = self.count(f, "groups", False, 1)
        ac.M = B if gating == GATE_NONE else 2 * B
        ac.HC = ac.HO if ac.h1a else B
        for l in range(n):
            ac.layers.append(LayerCfg(ks[l], dil[l], acts[l], secs[l]))
        return ac^


def _short(s: String) -> String:
    if s.byte_length() <= 80:
        return s
    var b = s.as_bytes()
    var cut = 80
    while cut > 0 and (Int(b[cut]) & 0xC0) == 0x80:
        cut -= 1
    return String(unsafe_from_utf8=b[0:cut]) + "…"


# ---------------------------------------------------------------------------------------------
# Runtime layout
# ---------------------------------------------------------------------------------------------


@fieldwise_init
struct ConvD(Copyable, ImplicitlyCopyable, Movable):
    """A conv packed for SIMD: weight (k, j) is a column of opad output slots at w + (k*nin + j)*opad."""

    var w: Int
    var b: Int  # bias offset or -1
    var nin: Int
    var opad: Int
    var K: Int
    var d: Int
    var ring: Int  # history ring offset (K > 1) or -1
    var rsize: Int  # ring frames: (K-1)*d + GROUP
    var rstride: Int  # floats per ring frame
    var pos_i: Int  # index of the ring position in NamModel.pos
    var half: Int  # FiLM: offset of the shift half (0: no shift)


@fieldwise_init
struct LayerD(Copyable, ImplicitlyCopyable, Movable):
    var conv: Int
    var mixin: Int
    var l1: Int
    var h1: Int
    var film: Int  # base index into NamModel.films (8 entries, -1 inactive)
    var nfilm: Int  # number of active sites
    var f: Act
    var g: Act


@fieldwise_init
struct ArrayD(Copyable, ImplicitlyCopyable, Movable):
    var rech: Int
    var head: Int
    var l0: Int
    var nl: Int
    var gating: Int
    var Cs: Int
    var Bs: Int
    var Ms: Int
    var HCs: Int
    var HOs: Int
    var Hs: Int
    var conds: Int
    var u: Int
    var acc: Int
    var hout: Int
    var z: Int
    var q: Int
    var a: Int
    var e: Int
    var r: Int
    var fr: Int
    var ft: Int


@fieldwise_init
struct LstmD(Copyable, ImplicitlyCopyable, Movable):
    var w: Int
    var b: Int
    var h: Int
    var c: Int
    var gam: Int
    var nin: Int


@fieldwise_init
struct NetD(Copyable, ImplicitlyCopyable, Movable):
    var kind: Int
    var cond: Int  # condition net or -1
    var cbuf: Int  # [x] conditioning when no condition net
    var a0: Int  # first layer-array (WaveNet) or LSTM layer
    var na: Int
    var p0: Int  # post-stack head convs: indices into NamModel.posts
    var np: Int
    var pact: Act
    var ps: Int  # post buffer size
    var pa: Int
    var pb: Int
    var scale: Float32
    var out: Int
    var outs: Int
    var N: Int
    var Ns: Int
    var hw: Int
    var hb: Float32


struct _Cursor:
    var base: Int
    var i: Int

    def __init__(out self, wnode: Int):
        self.base = wnode + 1
        self.i = 0


struct NamModel(Movable):
    var sr: Float64
    var arena: List[Float32]
    var convs: List[ConvD]
    var layers: List[LayerD]
    var films: List[Int]
    var arrays: List[ArrayD]
    var lstml: List[LstmD]
    var nets: List[NetD]
    var posts: List[Int]
    var pos: List[Int]
    var spans: List[Int]  # (offset, length) pairs zeroed by reset
    var inits: List[Int]  # (src, dst, length) copies done by reset (LSTM h0, c0)
    var top: Int
    var xin: Int

    def __init__(out self):
        self.sr = 48000.0
        self.arena = List[Float32]()
        self.convs = List[ConvD]()
        self.layers = List[LayerD]()
        self.films = List[Int]()
        self.arrays = List[ArrayD]()
        self.lstml = List[LstmD]()
        self.nets = List[NetD]()
        self.posts = List[Int]()
        self.pos = List[Int]()
        self.spans = List[Int]()
        self.inits = List[Int]()
        self.top = -1
        self.xin = 0

    # --- public interface ------------------------------------------------------------------------

    @staticmethod
    def load(path: String) raises -> NamModel:
        """Parse and build the model at path (nam.md 6), run it over 1024 zeros, then reset it.
        Raises with the message nam.md 6.11 gives when the file does not build; a file that
        cannot be read raises `could not read {path}: {reason}` (nam_read_file)."""
        var data = nam_read_file(path)
        return NamModel.from_bytes(data^)

    @staticmethod
    def from_bytes(var data: List[UInt8]) raises -> NamModel:
        """Build a model from the bytes of a .nam file: 6.11's checks, then 7.1's warm-up."""
        if len(data) > MAX_FILE:
            raise _err_large("file is " + String(len(data)) + " bytes, over 64 MiB")
        var doc: JsonDoc
        try:
            doc = json_parse(data^)
        except e:
            raise _err_parse(String(e))
        var ck = _Checker(doc^)
        var root = ck.model(0, 0, True)
        var m = NamModel()
        m.sr = ck.models[root].sr
        m.build(ck, root)
        for _ in range(1024):
            _ = m.process(0.0)
        m.reset()
        return m^

    @staticmethod
    def from_string(text: String) raises -> NamModel:
        var data = List[UInt8](capacity=text.byte_length())
        for b in text.as_bytes():
            data.append(b)
        return NamModel.from_bytes(data^)

    def sample_rate(self) -> Float64:
        """The model's expected sample rate (nam.md 6.2)."""
        return self.sr

    def reset(mut self):
        """Zero every piece of state, as after building."""
        var A = self.arena.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        var i = 0
        while i < len(self.spans):
            var off = self.spans[i]
            var n = self.spans[i + 1]
            for j in range(n):
                A[unsafe_offset=off + j] = 0.0
            i += 2
        i = 0
        while i < len(self.inits):
            var src = self.inits[i]
            var dst = self.inits[i + 1]
            for j in range(self.inits[i + 2]):
                A[unsafe_offset=dst + j] = A[unsafe_offset=src + j]
            i += 3
        for j in range(len(self.pos)):
            self.pos[j] = 0

    def process(mut self, x: Float32) -> Float32:
        """One sample of inference, unclamped (the caller clamps, nam.md 7.2). Never allocates."""
        var A = self.arena.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        A[unsafe_offset=self.xin] = x
        self._run(self.top, A.unsafe_offset(self.xin), 1)
        return A[unsafe_offset=self.nets[self.top].out]

    def process_block(mut self, mut buf: List[Float32], n: Int):
        """Inference over buf[0:n] in place; equal to n calls of process. Never allocates."""
        var A = self.arena.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        var B = buf.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        var total = min(n, len(buf))
        var out = self.nets[self.top].out
        var outs = self.nets[self.top].outs
        var s = 0
        while s < total:
            var m = min(MAXB, total - s)
            var X = A.unsafe_offset(self.xin)
            for t in range(m):
                X[unsafe_offset=t] = B[unsafe_offset=s + t]
            self._run(self.top, X, m)
            for t in range(m):
                B[unsafe_offset=s + t] = A[unsafe_offset=out + t * outs]
            s += m

    # --- building ------------------------------------------------------------------------------

    def _alloc(mut self, n: Int) -> Int:
        var off = (len(self.arena) + 15) // 16 * 16
        self.arena.resize(off + n + 16, 0.0)
        return off

    def _state(mut self, n: Int) -> Int:
        var off = self._alloc(n)
        self.spans.append(off)
        self.spans.append(n)
        return off

    def _conv(
        mut self,
        ck: _Checker,
        mut cur: _Cursor,
        nin: Int,
        nout: Int,
        K: Int,
        d: Int,
        groups: Int,
        bias: Bool,
        segN: Int,
        nseg: Int,
    ) -> Int:
        """Pack Conv(nin, nout, K, d, groups, bias?) of 6.3, consuming its weights. Output row o
        goes to slot (o / segN) * pad8(segN) + o % segN, so gated and FiLM halves start on a
        SIMD lane."""
        var segP = _pad8(segN)
        var opad = nseg * segP
        var w = self._alloc(K * nin * opad)
        var b = -1
        var ipg = nin // groups
        var opg = nout // groups
        var A = self.arena.unsafe_ptr()
        for o in range(nout):
            var g = o // opg
            var slot = (o // segN) * segP + o % segN
            for jl in range(ipg):
                for k in range(K):
                    var v = Float32(ck.doc.num(cur.base + cur.i))
                    cur.i += 1
                    A[unsafe_offset=w + (k * nin + g * ipg + jl) * opad + slot] = v
        if bias:
            b = self._alloc(opad)
            A = self.arena.unsafe_ptr()
            for o in range(nout):
                var slot = (o // segN) * segP + o % segN
                A[unsafe_offset=b + slot] = Float32(ck.doc.num(cur.base + cur.i))
                cur.i += 1
        var ring = -1
        var rsize = 0
        var rstride = nin if nin < 8 else _pad8(nin)
        var pos_i = -1
        if K > 1:
            rsize = (K - 1) * d + GROUP  # room for a group of frames written ahead
            ring = self._state(rsize * rstride)
            pos_i = len(self.pos)
            self.pos.append(0)
        self.convs.append(ConvD(w, b, nin, opad, K, d, ring, rsize, rstride, pos_i, 0))
        return len(self.convs) - 1

    def build(mut self, ck: _Checker, root: Int) raises:
        self.xin = self._alloc(MAXB)
        self.top = self._net(ck, _resolve(ck, root))

    def _net(mut self, ck: _Checker, mi: Int) raises -> Int:
        ref m = ck.models[mi]
        var cur = _Cursor(m.wnode)
        if m.arch == ARCH_LSTM:
            return self._lstm(ck, mi, cur)
        var cond = -1
        var cbuf = -1
        if m.cond >= 0:
            cond = self._net(ck, _resolve(ck, m.cond))
        else:
            cbuf = self._state(MAXB * 8)
        var a0 = len(self.arrays)
        for ai in range(len(m.arrays)):
            ref ac = m.arrays[ai]
            var Cs = _pad8(ac.C)
            var Bs = _pad8(ac.B)
            var Ms = Bs if ac.gating == GATE_NONE else 2 * Bs
            var HOs = _pad8(ac.HO)
            var HCs = _pad8(ac.HC)
            var Hs = _pad8(ac.H)
            var conds = _pad8(ac.cond)
            var rech = self._conv(ck, cur, ac.in_size, ac.C, 1, 1, 1, False, ac.C, 1)
            var l0 = len(self.layers)
            var maxfr = 8
            for ly in ac.layers:
                var conv = self._conv(ck, cur, ac.C, ac.M, ly.K, ly.d, ac.gi, True, ac.B, ac.M // ac.B)
                var mixin = self._conv(ck, cur, ac.cond, ac.M, 1, 1, ac.gim, False, ac.B, ac.M // ac.B)
                var l1 = -1
                if ac.l1a:
                    l1 = self._conv(ck, cur, ac.B, ac.C, 1, 1, ac.l1g, True, ac.C, 1)
                var h1 = -1
                if ac.h1a:
                    h1 = self._conv(ck, cur, ac.B, ac.HO, 1, 1, ac.h1g, True, ac.HO, 1)
                var fb = len(self.films)
                var nf = 0
                for s in range(8):
                    if not ac.film_a[s]:
                        self.films.append(-1)
                        continue
                    nf += 1
                    var D = ac.film_dim(s)
                    var segN = D
                    var nseg = 1
                    if (s == 1 or s == 3 or s == 4) and ac.gating != GATE_NONE:
                        segN = ac.B
                        nseg = 2
                    var R = ac.film_rows(s)
                    if ac.film_s[s]:
                        nseg *= 2
                    var fc = self._conv(ck, cur, ac.cond, R, 1, 1, ac.film_g[s], True, segN, nseg)
                    if ac.film_s[s]:
                        self.convs[fc].half = self.convs[fc].opad // 2
                    maxfr = max(maxfr, self.convs[fc].opad)
                    self.films.append(fc)
                self.layers.append(LayerD(conv, mixin, l1, h1, fb, nf, ly.f, ly.g))
            var head = self._conv(ck, cur, ac.HC, ac.H, ac.KH, 1, 1, ac.hbias, ac.H, 1)
            var u = self._state(MAXB * Cs)
            var acc = self._state(MAXB * HCs)
            var hout = self._state(MAXB * Hs)
            var z = self._state(MAXB * Ms)
            var q = self._state(MAXB * Ms)
            var a = self._state(MAXB * Bs)
            var e = self._state(MAXB * HOs)
            var r = self._state(MAXB * Cs)
            var fr = self._state(maxfr)
            var ft = self._state(max(Cs, conds))
            self.arrays.append(
                ArrayD(rech, head, l0, len(ac.layers), ac.gating, Cs, Bs, Ms, HCs, HOs, Hs, conds,
                       u, acc, hout, z, q, a, e, r, fr, ft)
            )
        var lastH = m.arrays[len(m.arrays) - 1].H
        var p0 = len(self.posts)
        var ps = 8
        var pa = -1
        var pb = -1
        if m.has_post:
            var cin = lastH
            ps = max(_pad8(lastH), _pad8(m.post_ch))
            for i in range(len(m.post_k)):
                var cout = 1 if i == len(m.post_k) - 1 else m.post_ch
                self.posts.append(self._conv(ck, cur, cin, cout, m.post_k[i], 1, 1, True, cout, 1))
                cin = m.post_ch
            pa = self._state(ps)
            pb = self._state(ps)
        var scale = Float32(ck.doc.num(cur.base + cur.i))
        cur.i += 1
        if cur.i != m.wlen:
            raise Error("weight count mismatch: config implies " + String(cur.i) + " weights, file has " + String(m.wlen))
        var outs = 8 if m.has_post else _pad8(lastH)
        var out = self._state(MAXB * outs)
        self.nets.append(
            NetD(ARCH_WAVENET, cond, cbuf, a0, len(m.arrays), p0, len(self.posts) - p0, m.post_act, ps, pa, pb,
                 scale, out, outs, 0, 0, -1, 0.0)
        )
        return len(self.nets) - 1

    def _lstm(mut self, ck: _Checker, mi: Int, mut cur: _Cursor) raises -> Int:
        ref m = ck.models[mi]
        var N = m.N
        var Ns = _pad8(N)
        var G = 4 * Ns
        var l0 = len(self.lstml)
        for l in range(m.L):
            var nin = 1 if l == 0 else N
            var cols = nin + N
            var w = self._alloc(cols * G)
            var A = self.arena.unsafe_ptr()
            for r in range(4 * N):
                var slot = (r // N) * Ns + r % N
                for k in range(cols):
                    A[unsafe_offset=w + k * G + slot] = Float32(ck.doc.num(cur.base + cur.i))
                    cur.i += 1
            var b = self._alloc(G)
            A = self.arena.unsafe_ptr()
            for r in range(4 * N):
                A[unsafe_offset=b + (r // N) * Ns + r % N] = Float32(ck.doc.num(cur.base + cur.i))
                cur.i += 1
            var h0 = self._alloc(Ns)
            A = self.arena.unsafe_ptr()
            for j in range(N):
                A[unsafe_offset=h0 + j] = Float32(ck.doc.num(cur.base + cur.i))
                cur.i += 1
            var c0 = self._alloc(Ns)
            A = self.arena.unsafe_ptr()
            for j in range(N):
                A[unsafe_offset=c0 + j] = Float32(ck.doc.num(cur.base + cur.i))
                cur.i += 1
            var h = self._state(Ns)
            var c = self._state(Ns)
            var gam = self._state(G)
            self.inits.append(h0)
            self.inits.append(h)
            self.inits.append(Ns)
            self.inits.append(c0)
            self.inits.append(c)
            self.inits.append(Ns)
            self.lstml.append(LstmD(w, b, h, c, gam, nin))
        var hw = self._alloc(Ns)
        var A = self.arena.unsafe_ptr()
        for j in range(N):
            A[unsafe_offset=hw + j] = Float32(ck.doc.num(cur.base + cur.i))
            cur.i += 1
        var hb = Float32(ck.doc.num(cur.base + cur.i))
        cur.i += 1
        if cur.i != m.wlen:
            raise Error("weight count mismatch: config implies " + String(cur.i) + " weights, file has " + String(m.wlen))
        var out = self._state(MAXB * 8)
        self.nets.append(
            NetD(ARCH_LSTM, -1, -1, l0, m.L, 0, 0, Act(ACT_TANH, 0.0), 0, -1, -1, 1.0, out, 8, N, Ns, hw, hb)
        )
        return len(self.nets) - 1

    # --- inference -----------------------------------------------------------------------------

    def _run(mut self, ni: Int, X: FP, n: Int):
        """Run net ni over X[0:n] (n <= MAXB); its output vectors go to its out buffer."""
        var A = self.arena.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        var P = self.pos.unsafe_ptr().unsafe_origin_cast[MutAnyOrigin]()
        var nd = self.nets[ni]
        if nd.kind == ARCH_LSTM:
            self._run_lstm(nd, A, X, n)
            return
        var cp: FP
        var cstride: Int
        if nd.cond >= 0:
            self._run(nd.cond, X, n)
            var cn = self.nets[nd.cond]
            cp = A.unsafe_offset(cn.out)
            cstride = cn.outs
        else:
            cp = A.unsafe_offset(nd.cbuf)
            cstride = 8
            for t in range(n):
                cp[unsafe_offset=t * 8] = X[unsafe_offset=t]
        var sp = X
        var sstride = 1
        var hprev = X
        var hprev_s = 0
        for ai in range(nd.a0, nd.a0 + nd.na):
            var ad = self.arrays[ai]
            var U = A.unsafe_offset(ad.u)
            var ACC = A.unsafe_offset(ad.acc)
            var rech = self.convs[ad.rech]
            _conv_frames(A, P, rech, sp, sstride, U, ad.Cs, n)
            if ai == nd.a0:
                for i in range(n * ad.HCs):
                    ACC[unsafe_offset=i] = 0.0
            else:
                for t in range(n):
                    for i in range(ad.HCs):
                        ACC[unsafe_offset=t * ad.HCs + i] = hprev[unsafe_offset=t * hprev_s + i]
            for li in range(ad.l0, ad.l0 + ad.nl):
                var ld = self.layers[li]
                if ld.nfilm == 0:
                    var l1 = self.convs[ld.l1] if ld.l1 >= 0 else self.convs[ld.conv]
                    var h1 = self.convs[ld.h1] if ld.h1 >= 0 else self.convs[ld.conv]
                    _layer_plain(A, P, self.convs[ld.conv], self.convs[ld.mixin], ld, ad, l1, h1,
                                 U, ACC, cp, cstride, n)
                else:
                    self._layer_film(A, P, ld, ad, U, ACC, cp, cstride, n)
            var head = self.convs[ad.head]
            var HO = A.unsafe_offset(ad.hout)
            _conv_frames(A, P, head, ACC, ad.HCs, HO, ad.Hs, n)
            sp = U
            sstride = ad.Cs
            hprev = HO
            hprev_s = ad.Hs
        var OUT = A.unsafe_offset(nd.out)
        var scale = SIMD[DType.float32, 8](nd.scale)
        if nd.np == 0:
            for t in range(n):
                var i = 0
                while i < nd.outs:
                    OUT.unsafe_store(t * nd.outs + i, hprev.unsafe_load[width=8](t * hprev_s + i) * scale)
                    i += 8
            return
        var PA = A.unsafe_offset(nd.pa)
        var PB = A.unsafe_offset(nd.pb)
        for t in range(n):
            var i = 0
            while i < hprev_s:
                PB.unsafe_store(i, hprev.unsafe_load[width=8](t * hprev_s + i) * scale)
                i += 8
            for pi in range(nd.p0, nd.p0 + nd.np):
                var pc = self.convs[self.posts[pi]]
                _act_inplace(PB, nd.ps, nd.pact)
                _conv_frame(A, P, pc, PB, PA)
                for j in range(0, nd.ps, 8):
                    PB.unsafe_store(j, PA.unsafe_load[width=8](j))
            OUT[unsafe_offset=t * nd.outs] = PB[unsafe_offset=0]

    def _layer_film(mut self, A: FP, P: IP, ld: LayerD, ad: ArrayD, U: FP, ACC: FP, cp: FP, cstride: Int, n: Int):
        """Layer (6.6) over n frames, with FiLM sites."""
        var conv = self.convs[ld.conv]
        var mixin = self.convs[ld.mixin]
        var Z = A.unsafe_offset(ad.z)
        var Q = A.unsafe_offset(ad.q)
        var AV = A.unsafe_offset(ad.a)
        var E = A.unsafe_offset(ad.e)
        var R = A.unsafe_offset(ad.r)
        var FR = A.unsafe_offset(ad.fr)
        var FT = A.unsafe_offset(ad.ft)
        var fv = SIMD[DType.int64, 8](-1)
        for s in range(8):
            fv[s] = Int64(self.films[ld.film + s])
        var f0 = Int(fv[0])
        var f1 = Int(fv[1])
        var f2 = Int(fv[2])
        var f3 = Int(fv[3])
        var f4 = Int(fv[4])
        var f5 = Int(fv[5])
        var f6 = Int(fv[6])
        var f7 = Int(fv[7])
        for t in range(n):
            var ut = U.unsafe_offset(t * ad.Cs)
            var ct = cp.unsafe_offset(t * cstride)
            var at = ACC.unsafe_offset(t * ad.HCs)
            var xin = ut
            if f0 >= 0:
                for j in range(0, ad.Cs, 8):
                    FT.unsafe_store(j, ut.unsafe_load[width=8](j))
                _film(A, P, self.convs[f0], ct, FT, ad.Cs, FR)
                xin = FT
            _conv_frame(A, P, conv, xin, Z)
            if f1 >= 0:
                _film(A, P, self.convs[f1], ct, Z, ad.Ms, FR)
            var cin = ct
            if f2 >= 0:
                for j in range(0, ad.conds, 8):
                    FT.unsafe_store(j, ct.unsafe_load[width=8](j))
                _film(A, P, self.convs[f2], ct, FT, ad.conds, FR)
                cin = FT
            _conv_frame(A, P, mixin, cin, Q)
            if f3 >= 0:
                _film(A, P, self.convs[f3], ct, Q, ad.Ms, FR)
            for j in range(0, ad.Ms, 8):
                Z.unsafe_store(j, Z.unsafe_load[width=8](j) + Q.unsafe_load[width=8](j))
            if f4 >= 0:
                _film(A, P, self.convs[f4], ct, Z, ad.Ms, FR)
            _activate(Z, AV, ad.Bs, ad.gating, ld.f, ld.g)
            if f5 >= 0:
                _film(A, P, self.convs[f5], ct, AV, ad.Bs, FR)
            if ld.h1 >= 0:
                _conv_frame(A, P, self.convs[ld.h1], AV, E)
                if f7 >= 0:
                    _film(A, P, self.convs[f7], ct, E, ad.HOs, FR)
                for j in range(0, ad.HCs, 8):
                    at.unsafe_store(j, at.unsafe_load[width=8](j) + E.unsafe_load[width=8](j))
            else:
                for j in range(0, ad.HCs, 8):
                    at.unsafe_store(j, at.unsafe_load[width=8](j) + AV.unsafe_load[width=8](j))
            if ld.l1 >= 0:
                _conv_frame(A, P, self.convs[ld.l1], AV, R)
                if ad.gating == GATE_BLENDED and f6 >= 0:
                    _film(A, P, self.convs[f6], ct, R, ad.Cs, FR)
                for j in range(0, ad.Cs, 8):
                    ut.unsafe_store(j, ut.unsafe_load[width=8](j) + R.unsafe_load[width=8](j))

    def _run_lstm(mut self, nd: NetD, A: FP, X: FP, n: Int):
        """LSTM (6.7) over n frames."""
        var Ns = nd.Ns
        var N = nd.N
        var OUT = A.unsafe_offset(nd.out)
        for t in range(n):
            var v = X.unsafe_offset(t)
            for li in range(nd.a0, nd.a0 + nd.na):
                var ld = self.lstml[li]
                var G = A.unsafe_offset(ld.gam)
                var W = A.unsafe_offset(ld.w)
                var Bv = A.unsafe_offset(ld.b)
                var H = A.unsafe_offset(ld.h)
                var Cc = A.unsafe_offset(ld.c)
                var g4 = 4 * Ns
                var c0 = 0
                while c0 < g4:
                    var acc = Bv.unsafe_load[width=8](c0)
                    for k in range(ld.nin):
                        acc = W.unsafe_load[width=8](k * g4 + c0).fma(
                            SIMD[DType.float32, 8](v[unsafe_offset=k]), acc)
                    for k in range(N):
                        acc = W.unsafe_load[width=8]((ld.nin + k) * g4 + c0).fma(
                            SIMD[DType.float32, 8](H[unsafe_offset=k]), acc)
                    G.unsafe_store(c0, acc)
                    c0 += 8
                var j = 0
                while j < Ns:
                    var ig = _sigmoid(G.unsafe_load[width=8](j))
                    var fg = _sigmoid(G.unsafe_load[width=8](Ns + j))
                    var gg = tanh(G.unsafe_load[width=8](2 * Ns + j))
                    var og = _sigmoid(G.unsafe_load[width=8](3 * Ns + j))
                    var c = fg * Cc.unsafe_load[width=8](j) + ig * gg
                    Cc.unsafe_store(j, c)
                    H.unsafe_store(j, og * tanh(c))
                    j += 8
                v = H
            var y = nd.hb
            var HW = A.unsafe_offset(nd.hw)
            for j2 in range(N):
                y += HW[unsafe_offset=j2] * v[unsafe_offset=j2]
            OUT[unsafe_offset=t * nd.outs] = y


def _resolve(ck: _Checker, mi: Int) -> Int:
    """The model that runs: a container's last submodel, recursively (6.8)."""
    var i = mi
    while ck.models[i].arch == ARCH_CONTAINER:
        i = ck.models[i].subs[len(ck.models[i].subs) - 1]
    return i


def nam_read_file(path: String) raises -> List[UInt8]:
    """The bytes of a .nam file. A file over 64 MiB fails with 6.11's size message without being
    read; an unreadable file raises `could not read {path}: {reason}`."""
    var size: Int
    try:
        size = getsize(path)
    except e:
        raise Error("could not read " + path + ": " + _reason(String(e)))
    if size > MAX_FILE:
        raise _err_large("file is " + String(size) + " bytes, over 64 MiB")
    try:
        var f = open(path, "r")
        var data = f.read_bytes()
        f.close()
        return data^
    except e:
        raise Error("could not read " + path + ": " + _reason(String(e)))


def _reason(msg: String) -> String:
    """The OS text at the end of a Mojo file error (after the last ': ')."""
    var parts = msg.split(": ")
    if len(parts) > 1:
        return String(parts[len(parts) - 1])
    return msg


# ---------------------------------------------------------------------------------------------
# Kernels
# ---------------------------------------------------------------------------------------------


comptime F8 = SIMD[DType.float32, 8]


@always_inline
def _sigmoid(x: F8) -> F8:
    return 1.0 / (1.0 + exp(-x))


@always_inline
def _act(a: Act, x: F8) -> F8:
    if a.code == ACT_TANH:
        return tanh(x)
    if a.code == ACT_RELU:
        return max(x, 0.0)
    if a.code == ACT_SIGMOID:
        return _sigmoid(x)
    return max(x, 0.0) + F8(a.slope) * min(x, F8(0.0))


@always_inline
def _act_inplace(v: FP, n: Int, a: Act):
    for j in range(0, n, 8):
        v.unsafe_store(j, _act(a, v.unsafe_load[width=8](j)))


@always_inline
def _activate(Z: FP, AV: FP, Bs: Int, gating: Int, f: Act, g: Act):
    """Step 4 of Layer (6.6): z (gated halves at 0 and Bs) to a (Bs)."""
    if gating == GATE_NONE:
        for j in range(0, Bs, 8):
            AV.unsafe_store(j, _act(f, Z.unsafe_load[width=8](j)))
    elif gating == GATE_GATED:
        for j in range(0, Bs, 8):
            AV.unsafe_store(j, _act(f, Z.unsafe_load[width=8](j)) * _act(g, Z.unsafe_load[width=8](Bs + j)))
    else:
        for j in range(0, Bs, 8):
            var z = Z.unsafe_load[width=8](j)
            var al = _act(g, Z.unsafe_load[width=8](Bs + j))
            AV.unsafe_store(j, al * _act(f, z) + (1.0 - al) * z)


@always_inline
def _mv[W: Int](w: FP, opad: Int, x: FP, nin: Int, c0: Int, acc0: SIMD[DType.float32, W]) -> SIMD[DType.float32, W]:
    var acc = acc0
    for j in range(nin):
        acc = w.unsafe_load[width=W](j * opad + c0).fma(SIMD[DType.float32, W](x[unsafe_offset=j]), acc)
    return acc


@always_inline
def _conv_chunk[W: Int](A: FP, cd: ConvD, x: FP, pos: Int, c0: Int, dst: FP):
    var acc = SIMD[DType.float32, W](0.0)
    if cd.b >= 0:
        acc = A.unsafe_load[width=W](cd.b + c0)
    if cd.K == 1:
        acc = _mv[W](A.unsafe_offset(cd.w), cd.opad, x, cd.nin, c0, acc)
    else:
        for k in range(cd.K):
            var idx = pos - (cd.K - 1 - k) * cd.d
            if idx < 0:
                idx += cd.rsize
            acc = _mv[W](A.unsafe_offset(cd.w + k * cd.nin * cd.opad), cd.opad, A.unsafe_offset(cd.ring + idx * cd.rstride), cd.nin, c0, acc)
    dst.unsafe_store(c0, acc)


@always_inline
def _conv_frame(A: FP, P: IP, cd: ConvD, x: FP, dst: FP):
    """One frame of a conv (6.3): x (nin, plain) to out (opad slots). A conv with K > 1 first
    stores x into its history ring."""
    var pos = 0
    if cd.K > 1:
        pos = P[unsafe_offset=cd.pos_i]
        var slot = A.unsafe_offset(cd.ring + pos * cd.rstride)
        if cd.rstride < 8:
            for j in range(cd.nin):
                slot[unsafe_offset=j] = x[unsafe_offset=j]
        else:
            for j in range(0, cd.rstride, 8):
                slot.unsafe_store(j, x.unsafe_load[width=8](j))
    var c0 = 0
    while c0 + 16 <= cd.opad:
        _conv_chunk[16](A, cd, x, pos, c0, dst)
        c0 += 16
    if c0 < cd.opad:
        _conv_chunk[8](A, cd, x, pos, c0, dst)
    if cd.K > 1:
        pos += 1
        if pos == cd.rsize:
            pos = 0
        P[unsafe_offset=cd.pos_i] = pos


@always_inline
def _film(A: FP, P: IP, cd: ConvD, c: FP, v: FP, L: Int, FR: FP):
    """F_s(v) of 6.6: v * r (+ shift) with r = the site's 1x1 conv of c."""
    _conv_frame(A, P, cd, c, FR)
    if cd.half > 0:
        for j in range(0, L, 8):
            v.unsafe_store(j, v.unsafe_load[width=8](j) * FR.unsafe_load[width=8](j) + FR.unsafe_load[width=8](cd.half + j))
    else:
        for j in range(0, L, 8):
            v.unsafe_store(j, v.unsafe_load[width=8](j) * FR.unsafe_load[width=8](j))


@always_inline
def _conv4_chunk[W: Int](A: FP, cd: ConvD, X: FP, xs: Int, pos: Int, c0: Int, D: FP, ds: Int):
    """Output slots c0..c0+W of GROUP consecutive frames. Per frame and slot the arithmetic is
    _conv_chunk's (bias, then k ascending, then j ascending, one FMA each)."""
    var a0 = SIMD[DType.float32, W](0.0)
    if cd.b >= 0:
        a0 = A.unsafe_load[width=W](cd.b + c0)
    var a1 = a0
    var a2 = a0
    var a3 = a0
    for k in range(cd.K):
        var x0: FP
        var x1: FP
        var x2: FP
        var x3: FP
        if cd.K == 1:
            x0 = X
            x1 = X.unsafe_offset(xs)
            x2 = X.unsafe_offset(2 * xs)
            x3 = X.unsafe_offset(3 * xs)
        else:
            var i0 = pos - (cd.K - 1 - k) * cd.d
            if i0 < 0:
                i0 += cd.rsize
            var i1 = i0 + 1
            if i1 >= cd.rsize:
                i1 -= cd.rsize
            var i2 = i1 + 1
            if i2 >= cd.rsize:
                i2 -= cd.rsize
            var i3 = i2 + 1
            if i3 >= cd.rsize:
                i3 -= cd.rsize
            x0 = A.unsafe_offset(cd.ring + i0 * cd.rstride)
            x1 = A.unsafe_offset(cd.ring + i1 * cd.rstride)
            x2 = A.unsafe_offset(cd.ring + i2 * cd.rstride)
            x3 = A.unsafe_offset(cd.ring + i3 * cd.rstride)
        var w = A.unsafe_offset(cd.w + k * cd.nin * cd.opad + c0)
        for j in range(cd.nin):
            var wv = w.unsafe_load[width=W](j * cd.opad)
            a0 = wv.fma(SIMD[DType.float32, W](x0[unsafe_offset=j]), a0)
            a1 = wv.fma(SIMD[DType.float32, W](x1[unsafe_offset=j]), a1)
            a2 = wv.fma(SIMD[DType.float32, W](x2[unsafe_offset=j]), a2)
            a3 = wv.fma(SIMD[DType.float32, W](x3[unsafe_offset=j]), a3)
    D.unsafe_store(c0, a0)
    D.unsafe_store(ds + c0, a1)
    D.unsafe_store(2 * ds + c0, a2)
    D.unsafe_store(3 * ds + c0, a3)


def _conv_frames(A: FP, P: IP, cd: ConvD, X: FP, xs: Int, D: FP, ds: Int, n: Int):
    """A conv over n frames: frame t reads X + t*xs and writes D + t*ds. Groups of GROUP frames
    share every weight load; the rest go one at a time. Same result as n calls of _conv_frame."""
    var t = 0
    while t + GROUP <= n:
        var pos = 0
        if cd.K > 1:
            pos = P[unsafe_offset=cd.pos_i]
            var p = pos
            for f in range(GROUP):
                var slot = A.unsafe_offset(cd.ring + p * cd.rstride)
                var x = X.unsafe_offset((t + f) * xs)
                if cd.rstride < 8:
                    for j in range(cd.nin):
                        slot[unsafe_offset=j] = x[unsafe_offset=j]
                else:
                    for j in range(0, cd.rstride, 8):
                        slot.unsafe_store(j, x.unsafe_load[width=8](j))
                p += 1
                if p == cd.rsize:
                    p = 0
        var xg = X.unsafe_offset(t * xs)
        var dg = D.unsafe_offset(t * ds)
        var c0 = 0
        while c0 + 16 <= cd.opad:
            _conv4_chunk[16](A, cd, xg, xs, pos, c0, dg, ds)
            c0 += 16
        if c0 < cd.opad:
            _conv4_chunk[8](A, cd, xg, xs, pos, c0, dg, ds)
        if cd.K > 1:
            pos += GROUP
            if pos >= cd.rsize:
                pos -= cd.rsize
            P[unsafe_offset=cd.pos_i] = pos
        t += GROUP
    while t < n:
        _conv_frame(A, P, cd, X.unsafe_offset(t * xs), D.unsafe_offset(t * ds))
        t += 1


def _layer_plain(
    A: FP, P: IP, conv: ConvD, mixin: ConvD, ld: LayerD, ad: ArrayD, l1: ConvD, h1: ConvD,
    U: FP, ACC: FP, cp: FP, cstride: Int, n: Int,
):
    """Layer (6.6) over n frames, without FiLM: each stage over every frame, then the next."""
    var Z = A.unsafe_offset(ad.z)
    var Q = A.unsafe_offset(ad.q)
    var AV = A.unsafe_offset(ad.a)
    var E = A.unsafe_offset(ad.e)
    var R = A.unsafe_offset(ad.r)
    _conv_frames(A, P, conv, U, ad.Cs, Z, ad.Ms, n)
    _conv_frames(A, P, mixin, cp, cstride, Q, ad.Ms, n)
    for t in range(n):
        var zt = Z.unsafe_offset(t * ad.Ms)
        var qt = Q.unsafe_offset(t * ad.Ms)
        for j in range(0, ad.Ms, 8):
            zt.unsafe_store(j, zt.unsafe_load[width=8](j) + qt.unsafe_load[width=8](j))
        _activate(zt, AV.unsafe_offset(t * ad.Bs), ad.Bs, ad.gating, ld.f, ld.g)
    var CONTRIB = AV
    var cs = ad.Bs
    if ld.h1 >= 0:
        _conv_frames(A, P, h1, AV, ad.Bs, E, ad.HOs, n)
        CONTRIB = E
        cs = ad.HOs
    for t in range(n):
        var at = ACC.unsafe_offset(t * ad.HCs)
        var et = CONTRIB.unsafe_offset(t * cs)
        for j in range(0, ad.HCs, 8):
            at.unsafe_store(j, at.unsafe_load[width=8](j) + et.unsafe_load[width=8](j))
    if ld.l1 >= 0:
        _conv_frames(A, P, l1, AV, ad.Bs, R, ad.Cs, n)
        for t in range(n):
            var ut = U.unsafe_offset(t * ad.Cs)
            var rt = R.unsafe_offset(t * ad.Cs)
            for j in range(0, ad.Cs, 8):
                ut.unsafe_store(j, ut.unsafe_load[width=8](j) + rt.unsafe_load[width=8](j))
