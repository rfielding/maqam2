# Starting the live modes (terminal.md 1.3, 1.5, 2.1, 2.4; services.md 5): the TUI and command
# mode, with the audio device, the App and the terminal, and their exit codes and messages.

from std.sys import exit
from std.ffi import external_call, c_int
from fileio import eprint, oprint
from audio import LiveAudio, AudioConfig
from app import App
from cmdmode import split_commands, audio_unavailable_lines
from live_app import LiveLoop, LiveSink
from tui_services import UiServices
from term import Terminal


def exit_abandoning_workers(code: Int):
    """terminal.md 2.4, services.md 1.11: after the terminal is restored and the audio stopped,
    worker threads still running (a recording, an LLM request, a download) are abandoned and the
    process exits. Every output of this program is written with write(2) as it happens (nothing is
    buffered), so `_exit` loses nothing; it skips the C library's exit handlers and the runtime's
    teardown, which would otherwise run while an abandoned worker may still use the libraries
    (libcurl, the allocator) they tear down. The workers themselves own what they touch (each
    thread holds a reference to its job, worker.mojo)."""
    external_call["_exit", NoneType](c_int(code))


def run_tui[S: UiServices](bufsize: Int):
    """2.1: audio first (exit 1 before touching the terminal when it cannot open), the App, the
    terminal, the loop; the terminal restored and the audio stopped on every way out."""
    var la = LiveAudio()
    var cfg = AudioConfig.defaults()
    cfg.bufsize = bufsize
    try:
        _ = la.open(cfg)
    except e:
        eprint("Error: " + String(e))
        exit(1)
        return
    try:
        la.run()
    except e:
        la.stop()
        eprint("Error: " + String(e))
        exit(1)
        return
    var lp = LiveLoop[S, LiveSink](App[S](), LiveSink(la^, True))
    lp.app.startup()
    lp.pump()
    var term = Terminal()
    try:
        term.enter()
    except e:
        term.leave()
        lp.sink.stop()
        eprint("Error: " + String(e))
        exit(1)
        return
    var code = lp.ui_loop(term)
    term.leave()
    lp.sink.stop()
    # the services stop the clocks (clockout writes 0xFC, bounded by its 2 ms loop sleep) and
    # detach every other running worker
    _ = lp^
    exit_abandoning_workers(code)


def run_command_mode[S: UiServices](args: List[String], bufsize: Int):
    """services.md 5.3."""
    var commands = split_commands(args)
    var la = LiveAudio()
    var cfg = AudioConfig.defaults()
    cfg.bufsize = bufsize
    var open = False
    try:
        _ = la.open(cfg)
        la.run()
        open = True
    except e:
        la.stop()
        for ln in audio_unavailable_lines(String(e)):
            eprint(ln)
    var lp = LiveLoop[S, LiveSink](App[S](), LiveSink(la^, open))
    lp.app.startup()
    var err = List[String]()
    var out = String()
    var has = False
    lp.command_mode(commands, True, err, out, has)
    if has:
        oprint(out)
    lp.sink.stop()
    _ = lp^
    exit_abandoning_workers(0)
