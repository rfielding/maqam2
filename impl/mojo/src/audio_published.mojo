# Values the audio side publishes for the terminal (signal-chain.md 8, timeline.md 4.6,
# terminal.md 3.10), through atomics only: the callback stores, the App loads, nobody waits.
# Meters, latency and the underrun count use relaxed ordering (8). The playback position and
# the jump counters form one snapshot guarded by a sequence counter (a seqlock: the writer never
# waits, a reader retries when the snapshot changed under it).

from std.atomic import Atomic, Ordering

comptime JUMP_CAP = 4096   # one counter per jump row (timeline.md 8)

comptime NAM_STATUS_NONE = 0
comptime NAM_STATUS_ON = 1
comptime NAM_STATUS_BYPASS = 5


@fieldwise_init
struct Meters(Copyable, Movable):
    """One meter publication: peaks as round_down(min(peak, 4) * 1e6), latency in us (0 unknown)."""
    var seq: Int
    var in_l: Int
    var in_r: Int
    var nam: Int
    var lat_l_us: Int
    var lat_r_us: Int


@fieldwise_init
struct Position(Copyable, Movable):
    """The playback snapshot (timeline.md 4.6): `cur` index, the id of that row (-1 none), the
    subdivision `sub`, completed `plays`, the `next` and `exit` row indices (-1 unknown), and the
    pass count of every jump row by id."""
    var seq: Int
    var cur: Int
    var cur_id: Int
    var sub: Int
    var plays: Int
    var next: Int
    var exit: Int
    var jump_ids: List[Int]
    var jump_counts: List[Int]
    var jump_last_id: Int
    var jump_last_value: Int


@fieldwise_init
struct LatencyReply(Copyable, Movable):
    """The answer to a NamLatencyProbe: `measured_ms`, or `ok` false with the incompatible-clocks
    error (signal-chain.md 8)."""
    var seq: Int
    var ok: Bool
    var ms: Float64


def meter_value(peak: Float32) -> Int:
    """8: round_down(min(peak, 4) * 1000000) as u32."""
    var p = Float64(min(peak, Float32(4.0)))
    if not (p > 0.0):
        return 0
    return Int(p * 1000000.0)


def latency_us(ms: Float64) -> Int:
    """8: max(1, round(ms * 1000))."""
    var x = ms * 1000.0
    var r = Int(x + 0.5) if x >= 0.0 else -Int(-x + 0.5)
    return max(1, r)


struct Published(Movable):
    # meters (8)
    var meter_seq: Atomic[Int64]
    var in_l: Atomic[Int64]
    var in_r: Atomic[Int64]
    var nam_level: Atomic[Int64]
    var lat_l: Atomic[Int64]
    var lat_r: Atomic[Int64]
    # NAM (nam.md 7.3)
    var nam_active: Atomic[Int64]
    var nam_status: Atomic[Int64]
    # underruns (6.3): never reset while the app runs
    var underruns: Atomic[Int64]
    # stream health
    var blocks: Atomic[Int64]
    var frames: Atomic[Int64]
    var error_code: Atomic[Int64]
    # latency probe replies
    var probe_seq: Atomic[Int64]
    var probe_ok: Atomic[Int64]
    var probe_ns: Atomic[Int64]     # measured_ms * 1e6 (the integer ns difference it came from)
    # the position snapshot (seqlock)
    var pos_seq: Atomic[Int64]
    var cur: Atomic[Int64]
    var cur_id: Atomic[Int64]
    var sub: Atomic[Int64]
    var plays: Atomic[Int64]
    var next: Atomic[Int64]
    var exit: Atomic[Int64]
    var jump_n: Atomic[Int64]
    var jump_ids: List[Atomic[Int64]]
    var jump_counts: List[Atomic[Int64]]
    var jump_last_id: Atomic[Int64]
    var jump_last_value: Atomic[Int64]

    def __init__(out self):
        self.meter_seq = Atomic[Int64](0)
        self.in_l = Atomic[Int64](0)
        self.in_r = Atomic[Int64](0)
        self.nam_level = Atomic[Int64](0)
        self.lat_l = Atomic[Int64](0)
        self.lat_r = Atomic[Int64](0)
        self.nam_active = Atomic[Int64](0)
        self.nam_status = Atomic[Int64](0)
        self.underruns = Atomic[Int64](0)
        self.blocks = Atomic[Int64](0)
        self.frames = Atomic[Int64](0)
        self.error_code = Atomic[Int64](0)
        self.probe_seq = Atomic[Int64](0)
        self.probe_ok = Atomic[Int64](0)
        self.probe_ns = Atomic[Int64](0)
        self.pos_seq = Atomic[Int64](0)
        self.cur = Atomic[Int64](0)
        self.cur_id = Atomic[Int64](-1)
        self.sub = Atomic[Int64](0)
        self.plays = Atomic[Int64](0)
        self.next = Atomic[Int64](-1)
        self.exit = Atomic[Int64](-1)
        self.jump_n = Atomic[Int64](0)
        self.jump_ids = List[Atomic[Int64]](capacity=JUMP_CAP)
        self.jump_counts = List[Atomic[Int64]](capacity=JUMP_CAP)
        for _ in range(JUMP_CAP):
            self.jump_ids.append(Atomic[Int64](0))
            self.jump_counts.append(Atomic[Int64](0))
        self.jump_last_id = Atomic[Int64](-1)
        self.jump_last_value = Atomic[Int64](0)

    # ------------------------------------------------------------ writer (audio thread)

    def publish_meters(mut self, l: Int, r: Int, nam: Int, lat_us: Int):
        self.in_l.store[ordering=Ordering.RELAXED](Int64(l))
        self.in_r.store[ordering=Ordering.RELAXED](Int64(r))
        self.nam_level.store[ordering=Ordering.RELAXED](Int64(nam))
        if lat_us > 0:
            self.lat_l.store[ordering=Ordering.RELAXED](Int64(lat_us))
            self.lat_r.store[ordering=Ordering.RELAXED](Int64(lat_us))
        _ = self.meter_seq.fetch_add[ordering=Ordering.RELEASE](1)

    def publish_nam(mut self, active: Bool, status: Int):
        self.nam_active.store[ordering=Ordering.RELAXED](Int64(1) if active else Int64(0))
        self.nam_status.store[ordering=Ordering.RELEASE](Int64(status))

    def count_underrun(mut self):
        _ = self.underruns.fetch_add[ordering=Ordering.RELAXED](1)

    def publish_probe(mut self, ok: Bool, ms: Float64):
        self.probe_ok.store[ordering=Ordering.RELAXED](Int64(1) if ok else Int64(0))
        var x = ms * 1.0e6
        self.probe_ns.store[ordering=Ordering.RELAXED](Int64(Int(x + 0.5) if x >= 0.0 else -Int(-x + 0.5)))
        _ = self.probe_seq.fetch_add[ordering=Ordering.RELEASE](1)

    def begin_position(mut self):
        _ = self.pos_seq.fetch_add(1)   # odd: a snapshot is being written

    def end_position(mut self):
        _ = self.pos_seq.fetch_add(1)   # even: consistent

    # ------------------------------------------------------------ readers (App thread)

    def read_meters(self) -> Meters:
        var s = Int(self.meter_seq.load[ordering=Ordering.ACQUIRE]())
        return Meters(s, Int(self.in_l.load[ordering=Ordering.RELAXED]()),
            Int(self.in_r.load[ordering=Ordering.RELAXED]()),
            Int(self.nam_level.load[ordering=Ordering.RELAXED]()),
            Int(self.lat_l.load[ordering=Ordering.RELAXED]()),
            Int(self.lat_r.load[ordering=Ordering.RELAXED]()))

    def read_probe(self) -> LatencyReply:
        var s = Int(self.probe_seq.load[ordering=Ordering.ACQUIRE]())
        var ok = self.probe_ok.load[ordering=Ordering.RELAXED]() != 0
        var ms = Float64(self.probe_ns.load[ordering=Ordering.RELAXED]()) / 1.0e6
        return LatencyReply(s, ok, ms)

    def read_position(self) -> Position:
        """A consistent snapshot; retries while the writer is inside one (it never waits on us)."""
        var p = Position(0, 0, -1, 0, 0, -1, -1, List[Int](), List[Int](), -1, 0)
        while True:
            var s0 = Int(self.pos_seq.load())
            if s0 % 2 == 1:
                continue
            p.cur = Int(self.cur.load())
            p.cur_id = Int(self.cur_id.load())
            p.sub = Int(self.sub.load())
            p.plays = Int(self.plays.load())
            p.next = Int(self.next.load())
            p.exit = Int(self.exit.load())
            var n = min(Int(self.jump_n.load()), JUMP_CAP)
            p.jump_ids.clear()
            p.jump_counts.clear()
            for i in range(n):
                p.jump_ids.append(Int(self.jump_ids[i].load()))
                p.jump_counts.append(Int(self.jump_counts[i].load()))
            p.jump_last_id = Int(self.jump_last_id.load())
            p.jump_last_value = Int(self.jump_last_value.load())
            if Int(self.pos_seq.load()) == s0:
                p.seq = s0
                return p^
