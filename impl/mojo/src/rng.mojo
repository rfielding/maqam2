# The random generators E and R (synthesis.md 2, tuning.md 7.1): one 64-bit LCG state.

comptime S0: UInt64 = 0xDEADBEEFCAFEF00D


struct Rng(Copyable, Movable):
    var s: UInt64

    def __init__(out self):
        self.s = S0

    def reset(mut self):
        self.s = S0

    def next(mut self) -> UInt64:
        self.s = self.s * 2862933555777941757 + 3037000493
        return self.s

    def rand_signed(mut self) -> Float32:
        """[-1, 0]: (u as f32) / 2^31 - 1 in f32."""
        var u = self.next() >> 33
        return Float32(u) / Float32(2147483648.0) - Float32(1.0)

    def rand_unit(mut self) -> Float32:
        """[0, 0.5]: (u as f32) / 2^32 in f32."""
        var u = self.next() >> 33
        return Float32(u) / Float32(4294967296.0)

    def rand_bool(mut self, p: Float32) -> Bool:
        return self.rand_unit() < p

    def rand_range(mut self, lo: UInt64, hi: UInt64) -> UInt64:
        if lo >= hi:
            return lo
        return lo + (self.next() % (hi - lo))
