//! The live audio loop against ALSA's null device (`signal-chain.md` 5.3, 6.4), which takes
//! every block at once and whose capture always returns full buffers: the loop must neither spin
//! nor hang. Runs in its own process with `ALSA_CONFIG_PATH` naming a configuration whose
//! default PCM is `null`; never touches the machine's audio devices.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use maqam_core::sequencer::PlaybackShared;
use maqam_dsp::device::open;
use maqam_dsp::engine::Engine;
use maqam_dsp::shared::EngineShared;

#[test]
fn null_device_is_paced_and_stops() {
    let dir = std::env::temp_dir().join(format!("maqam-null-alsa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("asound.conf");
    std::fs::write(&conf, "pcm.!default { type null }\n").unwrap();
    std::env::set_var("ALSA_CONFIG_PATH", &conf);
    let dev = match open(64) {
        Ok(d) => d,
        Err(e) => panic!("the null device did not open: {e}"),
    };
    assert!(dev.has_input(), "the null capture opens too");
    let info = dev.info().clone();
    let engine = Engine::new(dev.sample_rate(), None, PlaybackShared::new(), EngineShared::new());
    let live = dev.start(engine);
    let run = Duration::from_millis(500);
    std::thread::sleep(run);
    assert!(live.is_running());
    let blocks = live.blocks_written();
    let t = Instant::now();
    assert_eq!(live.stop(), None);
    let stop_took = t.elapsed();
    let _ = std::fs::remove_dir_all(&dir);
    // real time: 500 ms is about rate / period * 0.5 blocks (plus the buffer of lead)
    let real = info.rate as f64 / info.period as f64 * run.as_secs_f64();
    assert!(blocks > 0);
    assert!((blocks as f64) < real * 1.5 + 8.0, "{blocks} blocks in 500 ms; real time is {real:.0} ({info:?})");
    assert!(stop_took < Duration::from_secs(1), "stop took {stop_took:?}");
}
