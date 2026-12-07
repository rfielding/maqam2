# Worker threads for the services (services.md 1.2, 3.3, 4; nam.md 2.4, 3.4, 4.2). A job is a
# struct with `run(mut self)`; `Worker[T]` moves it to the heap, runs it on its own POSIX thread
# and publishes completion through an atomic flag the App polls (never blocking the App thread;
# the audio thread is never involved). The App reads the job's output fields only after
# `done()`; while it runs, only the job's own atomics (progress, frames) may be read.
#
# A job that raises inside run is caught by the job itself (each job turns failures into its own
# message), so `done()` is reached on every exit: the App's "in progress" state is cleared on
# every exit of the worker (services.md 1.11).

from std.memory import ArcPointer, alloc
from std.atomic import Atomic
from std.ffi import external_call, c_int


trait Job(Movable, Deinitable):
    def run(mut self):
        ...


struct Task[T: Job](Movable):
    var job: Self.T
    var finished: Atomic[Int64]

    def __init__(out self, var job: Self.T):
        self.job = job^
        self.finished = Atomic[Int64](0)


def _task_entry[T: Job](arg: Int) abi("C") -> Int:
    # arg is a heap cell holding the thread's own reference to the task (Worker.start): the job
    # stays alive while it runs even when its Worker was detached and dropped (the process
    # quitting, services.md 1.11; terminal.md 2.4: running workers are abandoned).
    var h = Pointer[ArcPointer[Task[T]], MutAnyOrigin](unsafe_from_address=arg)
    h[][].job.run()
    _ = h[][].finished.fetch_add(1)
    var mine = h.unsafe_take_pointee()
    h.unsafe_free()
    _ = mine^
    return 0


struct Worker[T: Job](Movable):
    var task: ArcPointer[Task[Self.T]]
    var tid: UInt64
    var started: Bool
    var joined: Bool

    def __init__(out self, var job: Self.T):
        self.task = ArcPointer(Task[Self.T](job^))
        self.tid = 0
        self.started = False
        self.joined = False

    def start(mut self) -> Bool:
        """Run the job on a new thread; False if the thread could not be created (the caller
        then runs `run_here` or reports the failure)."""
        var h = alloc[ArcPointer[Task[Self.T]]](1)
        h.unsafe_write(self.task.copy())
        var addr = Int(h)
        var rc = external_call["pthread_create", c_int](Pointer(to=self.tid), Int(0), _task_entry[Self.T], addr)
        self.started = rc == 0
        if not self.started:
            var back = h.unsafe_take_pointee()
            h.unsafe_free()
            _ = back^
        return self.started

    def run_here(mut self):
        """Run on the calling thread (tests, and a fallback)."""
        self.task[].job.run()
        _ = self.task[].finished.fetch_add(1)

    def done(self) -> Bool:
        return self.task[].finished.load() != 0

    def join(mut self):
        if self.started and not self.joined:
            _ = external_call["pthread_join", c_int](self.tid, Int(0))
            self.joined = True

    def detach(mut self):
        """Abandon a running worker (process quitting, services.md 1.11). Memory-safe: the thread
        holds its own reference to the task, released when the job returns."""
        if self.started and not self.joined:
            _ = external_call["pthread_detach", c_int](self.tid)
            self.joined = True

    def job(mut self) -> ref [self.task[].job] Self.T:
        return self.task[].job
