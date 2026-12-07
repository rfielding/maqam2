# Single-producer single-consumer rings between the App (or a capture thread) and the audio
# callback (signal-chain.md 5.3, 7; timeline.md 5.7). Both ends are non-blocking: a push into a
# full ring returns False, a pop from an empty one finds nothing. The slots are allocated once;
# the consumer never allocates or frees.
#
# CmdRing hands each command over by value: the producer copies it into a slot, the consumer
# applies it in place (moving heap data in or out of the slot with swaps), and whatever the
# consumer leaves in the slot (a spent command, a released row, a replaced NAM model) is freed by
# the producer when it writes that slot again or reaps it (`reap`), on the producer's thread.

from std.atomic import Atomic, Ordering
from timeline import AudioCmd, A_CLEAR, A_SET_NAM_MODEL

comptime CMD_CAP = 512         # Requirements "bounds": the app-to-audio channel
comptime INPUT_CAP = 16384     # signal-chain.md 5.3: the input queue


struct CmdRing(Movable):
    var slots: List[AudioCmd]
    var head: Atomic[Int64]    # pushes so far (written by the producer)
    var tail: Atomic[Int64]    # pops so far (written by the consumer)
    var reaped: Int            # producer side: slots before this have been reaped
    var cap: Int

    def __init__(out self, cap: Int = CMD_CAP):
        self.cap = cap
        self.slots = List[AudioCmd](capacity=cap)
        for _ in range(cap):
            self.slots.append(AudioCmd(A_CLEAR))
        self.head = Atomic[Int64](0)
        self.tail = Atomic[Int64](0)
        self.reaped = 0

    # ------------------------------------------------------------ producer

    def try_push(mut self, cmd: AudioCmd) -> Bool:
        """Copies cmd into the next slot; False (nothing changed) when the ring is full."""
        var h = Int(self.head.load[ordering=Ordering.RELAXED]())
        var t = Int(self.tail.load[ordering=Ordering.ACQUIRE]())
        if h - t >= self.cap:
            return False
        self.slots[h % self.cap] = cmd.copy()
        if self.reaped < h + 1 - self.cap:
            self.reaped = h + 1 - self.cap
        self.head.store[ordering=Ordering.RELEASE](Int64(h + 1))
        return True

    def free_slots(self) -> Int:
        var h = Int(self.head.load[ordering=Ordering.RELAXED]())
        var t = Int(self.tail.load[ordering=Ordering.ACQUIRE]())
        return self.cap - (h - t)

    def reap(mut self) -> Int:
        """Producer: releases the NAM models the consumer has finished with (the replaced model
        swapped into a SetNamModel slot), so they are freed now on this thread rather than when
        the slot is next written. Returns how many model slots were released."""
        var t = Int(self.tail.load[ordering=Ordering.ACQUIRE]())
        var n = 0
        while self.reaped < t:
            ref s = self.slots[self.reaped % self.cap]
            if s.kind == A_SET_NAM_MODEL and s.model:
                s.model = None
                n += 1
            self.reaped += 1
        return n

    # ------------------------------------------------------------ consumer

    def peek(self) -> Int:
        """Consumer: the slot index of the oldest command, or -1 when the ring is empty."""
        var t = Int(self.tail.load[ordering=Ordering.RELAXED]())
        var h = Int(self.head.load[ordering=Ordering.ACQUIRE]())
        if t == h:
            return -1
        return t % self.cap

    def pop_done(mut self):
        """Consumer: the oldest command has been applied; its slot goes back to the producer."""
        var t = self.tail.load[ordering=Ordering.RELAXED]()
        self.tail.store[ordering=Ordering.RELEASE](t + 1)

    def pending(self) -> Int:
        var t = Int(self.tail.load[ordering=Ordering.ACQUIRE]())
        var h = Int(self.head.load[ordering=Ordering.ACQUIRE]())
        return h - t


struct FrameRing(Movable):
    """The live input queue (signal-chain.md 5.3): stereo frames with the capture time of their
    chunk (monotonic ns, 0 when unknown). The capture side pushes, dropping a frame that does not
    fit; the callback pops one frame per output frame and trims the backlog from the old end."""
    var l: List[Float32]
    var r: List[Float32]
    var t: List[Int]
    var head: Atomic[Int64]
    var tail: Atomic[Int64]
    var last_chunk: Atomic[Int64]   # I: frames in the last capture chunk
    var dropped: Atomic[Int64]      # frames dropped because the queue was full (diagnostic)
    var cap: Int

    def __init__(out self, cap: Int = INPUT_CAP):
        self.cap = cap
        self.l = List[Float32](length=cap, fill=0.0)
        self.r = List[Float32](length=cap, fill=0.0)
        self.t = List[Int](length=cap, fill=0)
        self.head = Atomic[Int64](0)
        self.tail = Atomic[Int64](0)
        self.last_chunk = Atomic[Int64](0)
        self.dropped = Atomic[Int64](0)

    # ------------------------------------------------------------ producer (capture)

    def push(mut self, l: Float32, r: Float32, t_ns: Int) -> Bool:
        """Never waits: False (the frame is dropped) when the queue is full."""
        var h = Int(self.head.load[ordering=Ordering.RELAXED]())
        var tl = Int(self.tail.load[ordering=Ordering.ACQUIRE]())
        if h - tl >= self.cap:
            _ = self.dropped.fetch_add[ordering=Ordering.RELAXED](1)
            return False
        var i = h % self.cap
        self.l[i] = l
        self.r[i] = r
        self.t[i] = t_ns
        self.head.store[ordering=Ordering.RELEASE](Int64(h + 1))
        return True

    def set_chunk(mut self, frames: Int):
        self.last_chunk.store[ordering=Ordering.RELEASE](Int64(frames))

    # ------------------------------------------------------------ consumer (callback)

    def size(self) -> Int:
        var tl = Int(self.tail.load[ordering=Ordering.RELAXED]())
        var h = Int(self.head.load[ordering=Ordering.ACQUIRE]())
        return h - tl

    def trim(mut self, frames: Int) -> Int:
        """5.3: B = max(3F, I + F); drops the oldest frames while more than B wait. Returns how
        many were dropped."""
        var I = Int(self.last_chunk.load[ordering=Ordering.ACQUIRE]())
        var B = max(3 * frames, I + frames)
        var n = self.size()
        if n <= B:
            return 0
        var tl = self.tail.load[ordering=Ordering.RELAXED]()
        self.tail.store[ordering=Ordering.RELEASE](tl + Int64(n - B))
        return n - B

    def pop(mut self, mut l: Float32, mut r: Float32, mut t_ns: Int) -> Bool:
        var tl = Int(self.tail.load[ordering=Ordering.RELAXED]())
        var h = Int(self.head.load[ordering=Ordering.ACQUIRE]())
        if tl == h:
            return False
        var i = tl % self.cap
        l = self.l[i]
        r = self.r[i]
        t_ns = self.t[i]
        self.tail.store[ordering=Ordering.RELEASE](Int64(tl + 1))
        return True
