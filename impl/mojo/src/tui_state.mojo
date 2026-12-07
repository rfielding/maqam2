# The terminal's own state and its keys (terminal.md 4.2-4.4): the input line and cursor, the
# history and its browsing, the message scroll and the overlay scroll. Executing a line, Tab
# completion, the message and the overlays belong to the App; this handles what a key does.

from num import trim, nbytes
from keys import (
    Key, KEY_NONE, KEY_CHAR, KEY_ENTER, KEY_TAB, KEY_BACKSPACE, KEY_DELETE, KEY_LEFT, KEY_RIGHT,
    KEY_UP, KEY_DOWN, KEY_HOME, KEY_END, KEY_PAGEUP, KEY_PAGEDOWN, KEY_ESC, KEY_CTRL_C, KEY_CTRL_Q,
)
from screen_width import chars_of
from app import App, OVERLAY_NONE
from services_api import Services
from eventlog import Fields


def log_quit[S: Services](mut app: App[S]):
    """A Quit interaction not typed as a command (Ctrl-C, Ctrl-Q, the end of command mode;
    eventlog.md 4): `Quit`, then one `Stop` to the audio side."""
    var n = app.log.begin()
    _ = app.log.line(n, "Performer", "App", "Quit", -1)
    _ = app.log.to_audio(n, "Stop", Fields())


struct Editor(Movable):
    var chars: List[String]     # the input, one Unicode scalar value per entry
    var cursor: Int
    var history: List[String]
    var browse: Int             # -1: not browsing
    var saved: String
    var msg_scroll: Int
    var ov_scroll: Int

    def __init__(out self):
        self.chars = List[String]()
        self.cursor = 0
        self.history = List[String]()
        self.browse = -1
        self.saved = String()
        self.msg_scroll = 0
        self.ov_scroll = 0

    def input(self) -> String:
        var s = String()
        for c in self.chars:
            s += c
        return s^

    def set_input(mut self, s: String):
        self.chars = chars_of(s)
        self.cursor = len(self.chars)

    def before_cursor(self) -> String:
        var s = String()
        for i in range(self.cursor):
            s += self.chars[i]
        return s^

    def push_history(mut self, line: String):
        """4.4 History push."""
        var t = trim(line)
        if nbytes(t) > 0 and (len(self.history) == 0 or self.history[len(self.history) - 1] != t):
            self.history.append(t)
        self.browse = -1
        self.saved = String()

    def up(mut self):
        if len(self.history) == 0:
            return
        if self.browse < 0:
            self.saved = self.input()
            self.browse = len(self.history) - 1
        elif self.browse > 0:
            self.browse -= 1
        self.set_input(self.history[self.browse].copy())

    def down(mut self):
        if self.browse < 0:
            return
        if self.browse >= len(self.history) - 1:
            self.browse = -1
            self.set_input(self.saved.copy())
            return
        self.browse += 1
        self.set_input(self.history[self.browse].copy())

    def submit[S: Services](mut self, mut app: App[S]):
        """4.4 Enter."""
        var line = self.input()
        if nbytes(trim(line)) == 0:
            line = self.history[len(self.history) - 1] if len(self.history) > 0 else String()
        self.push_history(line)
        self.chars.clear()
        self.cursor = 0
        self.msg_scroll = 0
        var was = app.overlay
        var out = app.execute_line(line)
        for r in out.results:
            if r.label == "Loaded":
                # a successful session load (4.4, 4.3)
                self.browse = -1
                self.chars.clear()
                self.cursor = 0
                self.saved = String()
                self.msg_scroll = 0
                self.ov_scroll = 0
        if app.overlay != was:
            self.ov_scroll = 0

    def handle[S: Services](mut self, mut app: App[S], key: Key):
        """One key (4.2, 4.3)."""
        if key.kind == KEY_NONE:
            return
        if app.overlay != OVERLAY_NONE:
            if key.kind == KEY_UP:
                self.ov_scroll = max(0, self.ov_scroll - 1)
            elif key.kind == KEY_DOWN:
                self.ov_scroll += 1
            elif key.kind == KEY_HOME:
                self.ov_scroll = 0
            else:
                app.overlay = OVERLAY_NONE
                self.ov_scroll = 0
            return
        var k = key.kind
        if k == KEY_CHAR:
            self.chars.insert(self.cursor, key.ch)
            self.cursor += 1
            self.browse = -1
        elif k == KEY_BACKSPACE:
            if self.cursor > 0:
                _ = self.chars.pop(self.cursor - 1)
                self.cursor -= 1
            self.browse = -1
        elif k == KEY_DELETE:
            if self.cursor < len(self.chars):
                _ = self.chars.pop(self.cursor)
            self.browse = -1
        elif k == KEY_LEFT:
            self.cursor = max(0, self.cursor - 1)
        elif k == KEY_RIGHT:
            self.cursor = min(len(self.chars), self.cursor + 1)
        elif k == KEY_HOME:
            self.cursor = 0
        elif k == KEY_END:
            self.cursor = len(self.chars)
        elif k == KEY_UP:
            self.up()
        elif k == KEY_DOWN:
            self.down()
        elif k == KEY_PAGEUP:
            self.msg_scroll = max(0, self.msg_scroll - 1)
        elif k == KEY_PAGEDOWN:
            self.msg_scroll += 1
        elif k == KEY_TAB:
            var before = self.input()
            var after = app.tab(before)
            if after != before:
                self.set_input(after)
        elif k == KEY_ENTER:
            self.submit(app)
        elif k == KEY_ESC:
            self.chars.clear()
            self.cursor = 0
            app.message = String()
            self.browse = -1
        elif k == KEY_CTRL_C or k == KEY_CTRL_Q:
            log_quit(app)
            app.quit = True
