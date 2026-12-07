# The failing-allocator seam of signal-chain.md 9 ("run sessions through the callback with a
# failing allocator"), Linux only. Built as a shared library and preloaded (LD_PRELOAD) into
# tests/test_audio_alloc: it interposes the Mojo runtime's allocation entry points
# (KGEN_CompilerRT_AlignedAlloc / AlignedFree) and, when the calling thread is named exactly
# "mqrt" (the test names its thread so around each callback), renames that thread "mqrt!". The
# test reads its thread name back after the callback: "mqrt!" means the callback allocated or
# freed. No string literals (the library must be position independent without relocations).

from std.ffi import external_call, c_int

comptime RealFn = def(Int, Int) thin abi("C") -> Int


@always_inline
def mark_if_watched():
    var buf = SIMD[DType.uint8, 16](0)
    _ = external_call["prctl", c_int](c_int(16), Pointer(to=buf), Int(0), Int(0), Int(0))   # PR_GET_NAME
    if buf[0] == 109 and buf[1] == 113 and buf[2] == 114 and buf[3] == 116 and buf[4] == 0:
        var nb = SIMD[DType.uint8, 16](109, 113, 114, 116, 33, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
        _ = external_call["prctl", c_int](c_int(15), Pointer(to=nb), Int(0), Int(0), Int(0))   # PR_SET_NAME


@export("KGEN_CompilerRT_AlignedAlloc", ABI="C")
def watched_alloc(a: Int, b: Int) -> Int:
    # "KGEN_CompilerRT_AlignedAlloc", looked up past this library (RTLD_NEXT = -1)
    var s = SIMD[DType.uint8, 32](75, 71, 69, 78, 95, 67, 111, 109, 112, 105, 108, 101, 114, 82, 84, 95,
        65, 108, 105, 103, 110, 101, 100, 65, 108, 108, 111, 99, 0, 0, 0, 0)
    var real = external_call["dlsym", Int](Int(-1), Pointer(to=s))
    mark_if_watched()
    var f = UnsafePointer[RealFn, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=real)))
    return f[](a, b)


@export("KGEN_CompilerRT_AlignedFree", ABI="C")
def watched_free(a: Int, b: Int) -> Int:
    # "KGEN_CompilerRT_AlignedFree"
    var s = SIMD[DType.uint8, 32](75, 71, 69, 78, 95, 67, 111, 109, 112, 105, 108, 101, 114, 82, 84, 95,
        65, 108, 105, 103, 110, 101, 100, 70, 114, 101, 101, 0, 0, 0, 0, 0)
    var real = external_call["dlsym", Int](Int(-1), Pointer(to=s))
    if a != 0:
        mark_if_watched()
    var f = UnsafePointer[RealFn, MutAnyOrigin](unsafe_from_address=Int(UnsafePointer(to=real)))
    return f[](a, b)
