# ffmpeg for recordings (services.md 1.2 step 5, 1.10): the check, the exact arguments of both
# attempts (no shell; `nice -n 10 ffmpeg …`; stderr into maqam-ffmpeg.log) and their outcomes.
#
# Negative requirements and controls: no shell is ever involved (posix_spawnp with an argv, so no
# graph text or path is interpreted); the log is truncated per attempt; the graph that would be
# too long for an argument goes through a file (the 100 000-byte rule).

from num import nbytes
from fileio import write_file_text
from worker_spawn import spawn_wait

comptime PLAIN_ARG_MAX = 100000

comptime FFMPEG_MISSING = "video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again"


def ffmpeg_check() -> String:
    """1.2 step 5: the rejection message (with ✗), or empty when ffmpeg runs."""
    var argv: List[String] = ["ffmpeg", "-version"]
    var r = spawn_wait(argv, String())
    if not r.started:
        if r.not_found:
            return "✗ " + FFMPEG_MISSING
        return "✗ could not check ffmpeg: " + r.err_text + "; make sure ffmpeg runs from your shell, then run m again"
    if not r.exited_ok:
        return String("✗ ffmpeg is installed but did not run successfully; run ffmpeg -version in your shell, fix that error, then run m again")
    return String()


def partial_name(ts: Int) -> String:
    return "./.maqam-" + String(ts) + ".partial.mp4"


def final_name(ts: Int) -> String:
    return "./maqam-" + String(ts) + ".mp4"


def ffmpeg_argv(D: String, ts: Int, graph_flag: String, graph_value: String) -> List[String]:
    """`nice -n 10 ffmpeg …` with the graph given as (flag, value): the first attempt passes
    (`-filter_complex_script`, D/maqam-filter.txt)."""
    var a: List[String] = ["nice", "-n", "10", "ffmpeg", "-y", "-i", D + "/maqam-live.wav"]
    for name in ["maqam-carpet.ppm", "maqam-gosper.ppm", "maqam-jumps.ppm"]:
        a.append("-loop")
        a.append("1")
        a.append("-framerate")
        a.append("30")
        a.append("-i")
        a.append(D + "/" + name)
    a.append(graph_flag)
    a.append(graph_value)
    var rest: List[String] = [
        "-map", "[v]", "-map", "0:a", "-c:v", "libx264", "-preset", "veryfast", "-threads", "1",
        "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-c:a", "aac", "-b:a", "320k",
        "-r", "30", "-shortest", partial_name(ts),
    ]
    for s in rest:
        a.append(s)
    return a^


comptime FF_OK = 0
comptime FF_NOT_FOUND = 1
comptime FF_START_FAILED = 2
comptime FF_FAILED = 3     # both attempts exited unsuccessfully
comptime FF_IO = 4         # writing the plain graph file


struct FfmpegOutcome(Movable):
    var code: Int
    var error: String      # the {e} of `✗ {e}`; empty on success
    var attempts: Int

    def __init__(out self):
        self.code = FF_OK
        self.error = String()
        self.attempts = 0


def run_ffmpeg(D: String, ts: Int, plain_graph: String) -> FfmpegOutcome:
    var out = FfmpegOutcome()
    var log = D + "/maqam-ffmpeg.log"
    for attempt in range(2):
        var flag = String("-filter_complex_script")
        var value = D + "/maqam-filter.txt"
        if attempt == 1:
            if nbytes(plain_graph) <= PLAIN_ARG_MAX:
                flag = String("-filter_complex")
                value = plain_graph
            else:
                value = D + "/maqam-filter-plain.txt"
                try:
                    write_file_text(value, plain_graph)
                except e:
                    out.code = FF_IO
                    out.error = "could not record: " + String(e) + "; check free disk space and the temp directory, then run m again"
                    return out^
        var r = spawn_wait(ffmpeg_argv(D, ts, flag, value), log)
        out.attempts += 1
        if not r.started:
            if r.not_found:
                out.code = FF_NOT_FOUND
                out.error = String(FFMPEG_MISSING)
            else:
                out.code = FF_START_FAILED
                out.error = "could not start ffmpeg: " + r.err_text + "; make sure ffmpeg runs from your shell, then run m again"
            return out^
        if r.exited_ok:
            return out^
    out.code = FF_FAILED
    out.error = "ffmpeg failed to create MP4; read " + log + ", fix the ffmpeg error shown there, then run m again"
    return out^
