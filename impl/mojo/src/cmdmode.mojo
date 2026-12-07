# Command mode (services.md 5): selecting it from the arguments (5.1, after the `--bufsize=…`
# arguments are removed by the caller, terminal.md 1), splitting the arguments into commands
# (5.2) and the texts and final stdout line of running them (5.3). The App runs the commands
# (it owns the typed-line handler and the polling of LLM requests and recordings).

comptime MODE_TUI = 0
comptime MODE_RENDER = 1
comptime MODE_BENCH = 2
comptime MODE_COMMAND = 3

comptime CMDMODE_POLL_MS = 100


def select_mode(args: List[String]) -> Int:
    if len(args) == 0:
        return MODE_TUI
    if args[0] == "--render":
        return MODE_RENDER
    if args[0] == "--bench":
        return MODE_BENCH
    return MODE_COMMAND


def split_commands(args: List[String]) -> List[String]:
    """5.2: split at every argument that is exactly `--`; join each command's arguments with
    single spaces; drop empty commands."""
    var out = List[String]()
    var cur = String()
    var have = False
    for a in args:
        if a == "--":
            if have and cur.byte_length() > 0:
                out.append(cur)
            cur = String()
            have = False
            continue
        if have:
            cur += " "
        cur += a
        have = True
    if have and cur.byte_length() > 0:
        out.append(cur)
    return out^


def echo_line(command: String) -> String:
    """5.3 step 3, on stderr."""
    return "> " + command


def audio_unavailable_lines(reason: String) -> List[String]:
    """5.3 step 1, on stderr."""
    return [
        "audio output unavailable (" + reason + "); continuing command mode without live playback",
        String("to hear live playback, run maqam-live in an environment with an audio device"),
    ]


def final_stdout_line(last_recording: String, message: String, mut has_line: Bool) -> String:
    """5.3 step 5: the last successful recording of this run, else the current message, else
    nothing (has_line False)."""
    has_line = True
    if last_recording.byte_length() > 0:
        return last_recording
    if message.byte_length() > 0:
        return message
    has_line = False
    return String()
