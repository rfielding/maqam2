//! Command mode (`services.md` 5, `terminal.md` 1.3): the commands given on the command line,
//! run as typed lines without the TUI.

use std::sync::Arc;
use std::time::Duration;

use maqam_core::channel::{audio_channel, AudioSender};
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::PlaybackShared;
use maqam_dsp::engine::Engine;
use maqam_dsp::shared::EngineShared;
use maqam_services::services::Services;

use crate::app::App;

/// The polling interval while command mode waits for an LLM answer or a recording.
pub const POLL: Duration = Duration::from_millis(100);

/// Run command mode; always returns 0.
pub fn run(commands: &[String], bufsize: u32) -> i32 {
    let playback = PlaybackShared::new();
    let shared = EngineShared::new();
    // 1. The audio output, like the TUI; without it the commands still run.
    let (tx, live) = match maqam_dsp::device::open(bufsize) {
        Ok(dev) => {
            let (tx, rx) = audio_channel();
            let engine = Engine::new(dev.sample_rate(), Some(rx), playback.clone(), shared.clone());
            (tx, Some(dev.start(engine)))
        }
        Err(e) => {
            eprintln!("audio output unavailable ({}); continuing command mode without live playback", e);
            eprintln!("to hear live playback, run maqam-live in an environment with an audio device");
            (AudioSender::disconnected(), None)
        }
    };
    // 2. The App as the TUI creates it.
    let log = Arc::new(EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok()));
    let mut app = App::new(Services::from_env(), tx, playback, shared, log);
    app.live = live;
    // 3. Each command as a typed line.
    for cmd in commands {
        eprintln!("> {}", cmd);
        app.submit_line(cmd);
        while app.services.llm_pending() {
            std::thread::sleep(POLL);
            app.tick();
        }
        app.tick();
        if let Some(m) = &app.core.message {
            eprintln!("{}", m);
        }
    }
    // 4. A recording still running is waited for; nothing else is.
    while app.services.recording() {
        std::thread::sleep(POLL);
        app.tick();
    }
    app.tick();
    // The end of command mode is a Quit interaction, unless a `q` part already was one.
    if !app.quit_logged {
        app.quit_interaction();
    }
    // 5. The result on stdout.
    if let Some(out) = app.last_recording.clone().or_else(|| app.core.message.clone()) {
        println!("{}", out);
    }
    app.stop_audio();
    0
}
