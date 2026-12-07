# The bench's engine setup (signal-chain.md 6.5 item 3, conformance C37): the session loaded as by
# the render hook, live input on, then the command lines `sym on` and `reverb on` run as typed
# through an App holding the session (their rows follow the session's rows), and their audio
# commands applied, so the strings and the reverb are on at the first frame.

from timeline import App, Row, LoadResult
from engine import Engine


def bench_engine(lr: LoadResult, sr: Float64, frames: Int, mut rows_out: List[Row]) -> Engine:
    var eng = Engine(sr, frames)
    eng.load_session(lr.rows)
    eng.has_input = True
    var app = App()
    app.rows = lr.rows.copy()
    var maxid = -1
    for r in app.rows:
        maxid = max(maxid, r.id)
    app.next_id = maxid + 1
    app.reg = lr.reg.copy()
    app.last_rhythm = lr.rhythm.copy()
    app.bpm = lr.bpm
    app.sus = lr.sus
    app.bank = lr.bank.copy()
    app.fx = lr.fx.copy()
    _ = app.execute_line("sym on")
    _ = app.execute_line("reverb on")
    for c in app.sent:
        eng.apply(c)
    rows_out = app.rows.copy()
    return eng^
