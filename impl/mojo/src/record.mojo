# Recording to MP4, the worker (services.md 1.5-1.12): render the audio, write the private
# directory's files, run ffmpeg, stage and rename, clean up, and leave the outcome and its event
# names for the App. The App checks the preconditions first (record_expand.record_precheck, then
# ffmpeg.ffmpeg_check), shows `rendering_message(n)`, and starts `Worker[RecordJob]`.
#
# Positive invariant: `./maqam-{ts}.mp4` appears only by renaming a finished
# `./.maqam-{ts}.partial.mp4` after ffmpeg succeeded (1.6).
# Negative requirements and controls: a failed recording leaves no partial mp4 and no final mp4
# (`_fail` removes the staged file on every failure path); the private directory is mode 0700
# under a TMPDIR that passes the character rule (no shell or filter metacharacters reach the
# graph through the ASS path); temp files are removed on every exit, except the ffmpeg log when
# ffmpeg itself failed (1.11). The worker never touches the live engine: it owns copies of the
# rows and its own mixer.

from std.memory import ArcPointer
from std.os import mkdir as os_mkdir, listdir, remove as os_remove, rmdir as os_rmdir, getenv
from std.os.path import exists, isdir
from num import nbytes
from fileio import write_file_bytes, write_file_text
from worker import Job
from timeline import Row
from oauth import secure_random
from tone3000 import unix_now
from nam_cache import rename_file, unlink_quiet
from record_expand import build_sequence
from record_mix import RecordProgress, render_mix, normalize16, wav16_stereo
from record_graph import build_geometry, highlight_chain, rotation_expr, gosper_chain, graph_with_subtitles, graph_plain
from hud_ass import build_ass
from carpet import background, gosper_overlay, jumps_overlay
from ffmpeg import run_ffmpeg, final_name, partial_name, FF_OK, FF_FAILED


def tmp_base(tmpdir: String) -> String:
    """1.6: TMPDIR without trailing `/` when non-empty, absolute and made of `A-Za-z0-9/._-`;
    `/tmp` otherwise."""
    var b = tmpdir.as_bytes()
    var e = len(b)
    while e > 0 and b[e - 1] == 47:
        e -= 1
    if e == 0 or b[0] != 47:
        return String("/tmp")
    for i in range(e):
        var c = b[i]
        var ok = (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57) or c == 47 or c == 46 or c == 95 or c == 45
        if not ok:
            return String("/tmp")
    return String(unsafe_from_utf8=b[0:e])


def tmp_base_from_env() -> String:
    """Read once at startup (the App keeps the value)."""
    return tmp_base(getenv("TMPDIR"))


def private_dir_name(base: String) -> String:
    var r = secure_random(8)
    var hex = String("0123456789abcdef")
    var hb = hex.as_bytes()
    var s = String()
    for v in r:
        s += chr(Int(hb[Int(v >> 4)]))
        s += chr(Int(hb[Int(v & 15)]))
    return base + "/maqam-live-" + s


def remove_tree_files(D: String, keep: String):
    """Delete every file in D except `keep` (a bare name; empty keeps none), then D itself when
    nothing is kept."""
    try:
        for name in listdir(D):
            if name == keep:
                continue
            try:
                os_remove(D + "/" + name)
            except:
                pass
    except:
        pass
    if nbytes(keep) == 0:
        try:
            os_rmdir(D)
        except:
            pass


def could_not_record(reason: String) -> String:
    return "could not record: " + reason + "; check free disk space and the temp directory, then run m again"


def record_crash_message() -> String:
    return String("✗ could not record: the recorder stopped unexpectedly; check free disk space and the temp directory, then run m again")


struct RecordJob(Job):
    # inputs (copies; the live timeline is never read)
    var rows: List[Row]
    var cycles: Int
    var tmp_base: String
    var progress: ArcPointer[RecordProgress]
    # outputs
    var ok: Bool
    var message: String        # `saved → ./maqam-{ts}.mp4` or `✗ …`
    var path: String           # the recording, on success
    var events: List[String]   # 1.12, after Record and Render
    var dir: String            # the private directory (kept only after an ffmpeg failure)
    var ts: Int

    def __init__(out self, var rows: List[Row], cycles: Int, tmp_base: String):
        self.rows = rows^
        self.cycles = max(cycles, 1)
        self.tmp_base = tmp_base
        self.progress = ArcPointer(RecordProgress())
        self.ok = False
        self.message = String()
        self.path = String()
        self.events = List[String]()
        self.dir = String()
        self.ts = 0

    def _fail(mut self, e: String):
        self.ok = False
        self.message = "✗ " + e
        if self.ts > 0:
            unlink_quiet(partial_name(self.ts))

    def run(mut self):
        var seq = build_sequence(self.rows, self.cycles)
        var m = render_mix(self.rows, seq, self.progress)
        var wav = wav16_stereo(normalize16(m.out_l, m.out_r))
        _ = m^
        self.ts = unix_now()
        var D = private_dir_name(self.tmp_base)
        self.dir = D
        try:
            os_mkdir(D, 0o700)
        except e:
            self.events = ["RenderFailed", "RecordFailed"]
            self._fail(could_not_record(String(e)))
            return
        var g = build_geometry(self.rows)
        try:
            write_file_bytes(D + "/maqam-live.wav", wav)
            _ = wav^
            write_file_text(D + "/maqam-live.ass", build_ass(self.rows, seq, g))
            write_file_bytes(D + "/maqam-carpet.ppm", background(self.rows, g).ppm())
            write_file_bytes(D + "/maqam-gosper.ppm", gosper_overlay(self.rows).ppm())
            write_file_bytes(D + "/maqam-jumps.ppm", jumps_overlay(g).ppm())
        except e:
            remove_tree_files(D, String())
            self.events = ["RenderFailed", "RecordFailed"]
            self._fail(could_not_record(String(e)))
            return
        var G = gosper_chain(rotation_expr(self.rows, seq, g), highlight_chain(self.rows, seq, g))
        var plain = graph_plain(G)
        try:
            write_file_text(D + "/maqam-filter.txt", graph_with_subtitles(G, D + "/maqam-live.ass"))
        except e:
            remove_tree_files(D, String())
            self.events = ["RenderFailed", "RecordFailed"]
            self._fail(could_not_record(String(e)))
            return
        var ff = run_ffmpeg(D, self.ts, plain)
        if ff.code != FF_OK:
            self.events = ["Encode", "EncodeFailed", "RenderFailed", "RecordFailed"]
            remove_tree_files(D, String("maqam-ffmpeg.log") if ff.code == FF_FAILED else String())
            self._fail(ff.error)
            return
        var final = final_name(self.ts)
        try:
            rename_file(partial_name(self.ts), final)
        except e:
            self.events = ["Encode", "Encoded", "WriteMp4", "WriteFailed", "RenderFailed", "RecordFailed"]
            remove_tree_files(D, String())
            self._fail(could_not_record(String(e)))
            return
        remove_tree_files(D, String())
        self.ok = True
        self.path = final
        self.message = "saved → " + final
        self.events = ["Encode", "Encoded", "WriteMp4", "Written", "Saved", "RecordDone"]
