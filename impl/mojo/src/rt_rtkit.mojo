# RealtimeKit (signal-chain.md 6.4): when SCHED_FIFO is refused on Linux, the calling thread asks
# the RealtimeKit daemon over the D-Bus system bus for real-time scheduling,
# org.freedesktop.RealtimeKit1.MakeThreadRealtimeWithPID(pid, tid, priority 10), after setting
# RLIMIT_RTTIME to 200000 us (the daemon requires a limit). libdbus-1 is loaded at run time
# (dlopen), so the program neither links against it nor needs it: without the library, the bus or
# the daemon, the answer is simply "not granted". Called once, before a timed loop, never from
# the audio callback (it blocks on the bus for up to one second).

from std.ffi import external_call, c_int

comptime Fn1 = def(Int) thin abi("C") -> Int
comptime Fn2 = def(Int, Int) thin abi("C") -> Int
comptime Fn3 = def(Int, Int, Int) thin abi("C") -> Int
comptime Fn4 = def(Int, Int, Int, Int) thin abi("C") -> Int

comptime RLIMIT_RTTIME = 15
comptime DBUS_BUS_SYSTEM = 1
comptime DBUS_TYPE_UINT64 = 116   # 't'
comptime DBUS_TYPE_UINT32 = 117   # 'u'


def _z(s: String) -> List[UInt8]:
    var b = List[UInt8](capacity=s.byte_length() + 1)
    for c in s.as_bytes():
        b.append(c)
    b.append(0)
    return b^


def _sym(lib: Int, name: String) -> Int:
    var n = _z(name)
    var f = external_call["dlsym", Int](lib, n.unsafe_ptr())
    _ = len(n)
    return f


def _call1(f: Int, a: Int) -> Int:
    var v = f
    return UnsafePointer[Fn1, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=v)))[](a)


def _call2(f: Int, a: Int, b: Int) -> Int:
    var v = f
    return UnsafePointer[Fn2, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=v)))[](a, b)


def _call3(f: Int, a: Int, b: Int, c: Int) -> Int:
    var v = f
    return UnsafePointer[Fn3, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=v)))[](a, b, c)


def _call4(f: Int, a: Int, b: Int, c: Int, d: Int) -> Int:
    var v = f
    return UnsafePointer[Fn4, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=v)))[](a, b, c, d)


@fieldwise_init
struct RLimit(Copyable, Movable):
    var cur: UInt64
    var max: UInt64


def rtkit_make_realtime(priority: Int) -> Bool:
    """True when RealtimeKit made the calling thread real time (SCHED_RR at `priority`)."""
    var lim = RLimit(200000, 200000)
    var old = RLimit(0, 0)
    if external_call["getrlimit", c_int](c_int(RLIMIT_RTTIME), Pointer(to=old)) == 0 and old.max < lim.max:
        lim.max = old.max
        lim.cur = old.max
    _ = external_call["setrlimit", c_int](c_int(RLIMIT_RTTIME), Pointer(to=lim))
    var libname = _z("libdbus-1.so.3")
    var lib = external_call["dlopen", Int](Int(libname.unsafe_ptr()), c_int(2))   # RTLD_NOW; an Int pointer avoids clashing with curl.mojo's dlopen
    _ = len(libname)
    if lib == 0:
        return False
    var error_init = _sym(lib, "dbus_error_init")
    var error_free = _sym(lib, "dbus_error_free")
    var bus_get = _sym(lib, "dbus_bus_get")
    var new_call = _sym(lib, "dbus_message_new_method_call")
    var iter_init = _sym(lib, "dbus_message_iter_init_append")
    var append = _sym(lib, "dbus_message_iter_append_basic")
    var send = _sym(lib, "dbus_connection_send_with_reply_and_block")
    var unref = _sym(lib, "dbus_message_unref")
    if (error_init == 0 or error_free == 0 or bus_get == 0 or new_call == 0 or iter_init == 0
            or append == 0 or send == 0 or unref == 0):
        return False
    # DBusError and DBusMessageIter are opaque fixed-size structs (32 and 72 bytes): room for both
    var err = List[UInt64](length=16, fill=0)
    var it = List[UInt64](length=32, fill=0)
    var e = Int(err.unsafe_ptr())
    _ = _call1(error_init, e)
    var conn = _call2(bus_get, DBUS_BUS_SYSTEM, e)
    if conn == 0:
        _ = _call1(error_free, e)
        _ = len(err)
        return False
    var dest = _z("org.freedesktop.RealtimeKit1")
    var path = _z("/org/freedesktop/RealtimeKit1")
    var method = _z("MakeThreadRealtimeWithPID")
    var msg = _call4(new_call, Int(dest.unsafe_ptr()), Int(path.unsafe_ptr()), Int(dest.unsafe_ptr()), Int(method.unsafe_ptr()))
    if msg == 0:
        return False
    var pid = UInt64(Int(external_call["getpid", c_int]()))
    var tid = UInt64(Int(external_call["gettid", c_int]()))
    var prio = UInt32(priority)
    var i = Int(it.unsafe_ptr())
    _ = _call2(iter_init, msg, i)
    var ok = (_call3(append, i, DBUS_TYPE_UINT64, Int(UnsafePointer(to=pid))) & 0xFF) != 0
    ok = ok and (_call3(append, i, DBUS_TYPE_UINT64, Int(UnsafePointer(to=tid))) & 0xFF) != 0
    ok = ok and (_call3(append, i, DBUS_TYPE_UINT32, Int(UnsafePointer(to=prio))) & 0xFF) != 0
    var granted = False
    if ok:
        var reply = _call4(send, conn, msg, 1000, e)
        if reply != 0:
            granted = True
            _ = _call1(unref, reply)
        else:
            _ = _call1(error_free, e)
    _ = _call1(unref, msg)
    # keep the buffers handed to libdbus by address alive until here
    _ = len(err)
    _ = len(it)
    _ = len(dest)
    _ = len(path)
    _ = len(method)
    _ = pid
    _ = tid
    _ = prio
    return granted
