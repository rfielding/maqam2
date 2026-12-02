//! The TUI (`terminal.md` 2): startup in order (audio, App, terminal), the UI loop (tick, draw,
//! wait up to 40 ms for one key), and shutdown on every way out.

use std::sync::Arc;
use std::time::Duration;

use maqam_core::channel::audio_channel;
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::PlaybackShared;
use maqam_dsp::engine::Engine;
use maqam_dsp::shared::EngineShared;
use maqam_services::services::Services;

use crate::app::App;
use crate::keys::{decode, Key};
use crate::screen::draw;
use crate::term::{read_input, signaled, size, wait_input, Terminal};

/// The UI wait for input (`terminal.md` 2.2).
pub const UI_WAIT: Duration = Duration::from_millis(40);

/// Bytes read from the terminal and not yet decoded: one key is taken per loop iteration.
#[derive(Default)]
pub struct Input {
    buf: Vec<u8>,
    eof: bool,
}

impl Input {
    /// The next key: from what is queued, else waiting up to `timeout` for input.
    pub fn next_key(&mut self, timeout: Duration) -> std::io::Result<Option<Key>> {
        if self.buf.is_empty() {
            if self.eof || !wait_input(timeout)? {
                return Ok(None);
            }
            if read_input(&mut self.buf)? == 0 {
                self.eof = true;
                return Ok(None);
            }
        }
        loop {
            if self.buf.is_empty() {
                return Ok(None);
            }
            if let Some((k, n)) = decode(&self.buf, false) {
                self.buf.drain(..n);
                return Ok(Some(k));
            }
            // The start of a sequence: take what follows if it is already there.
            let more = !self.eof && wait_input(Duration::ZERO)? && read_input(&mut self.buf)? > 0;
            if !more {
                let (k, n) = decode(&self.buf, true).unwrap_or((Key::Unbound, self.buf.len()));
                self.buf.drain(..n.max(1).min(self.buf.len()));
                return Ok(Some(k));
            }
        }
    }

    /// The terminal reported end of input (it went away).
    pub fn ended(&self) -> bool {
        self.eof && self.buf.is_empty()
    }
}

/// Run the TUI; returns the exit status (`terminal.md` 1.5).
pub fn run(bufsize: u32) -> i32 {
    // 3. Open audio; no output device: exit 1 before touching the terminal.
    let dev = match maqam_dsp::device::open(bufsize) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Error: {}", e);
            return 1;
        }
    };
    let (tx, rx) = audio_channel();
    let playback = PlaybackShared::new();
    let shared = EngineShared::new();
    let engine = Engine::new(dev.sample_rate(), Some(rx), playback.clone(), shared.clone());
    let live = dev.start(engine);
    // 4. Create the App (globals loaded, live values sent).
    let log = Arc::new(EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok()));
    let mut app = App::new(Services::from_env(), tx, playback, shared, log);
    app.live = Some(live);
    // 5. Enter the terminal.
    let mut term = match Terminal::enter() {
        Ok(t) => t,
        Err(e) => {
            app.stop_audio();
            eprintln!("Error: {}", maqam_core::os_error_text(&e));
            return 1;
        }
    };
    // 6. The UI loop.
    let result = ui_loop(&mut app, &mut term);
    term.leave();
    app.stop_audio();
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {}", maqam_core::os_error_text(&e));
            1
        }
    }
}

fn ui_loop(app: &mut App, term: &mut Terminal) -> std::io::Result<i32> {
    let mut input = Input::default();
    loop {
        app.tick();
        let (w, h) = size();
        term.present(&draw(&app.view(), w, h))?;
        if let Some(s) = signaled() {
            return Ok(128 + s);
        }
        if let Some(k) = input.next_key(UI_WAIT)? {
            app.key(k);
        }
        if app.core.quit {
            return Ok(0);
        }
        if let Some(s) = signaled() {
            return Ok(128 + s);
        }
        if input.ended() {
            // terminal.md 1.5: the end of terminal input ends the TUI as SIGHUP does (status 129).
            return Ok(128 + libc::SIGHUP);
        }
    }
}
