//! The audio callback never allocates or frees (`signal-chain.md` 6.4, 7, section 9 "block,
//! allocate or free in the callback": run sessions through the callback with a failing
//! allocator; registry proof "The audio callback never blocks"). A counting global allocator
//! counts every allocation, reallocation and free made on the audio thread while it is inside
//! `Engine::process`; loads, live edits, effect and VCF toggles, sympathetic retunes, NAM model
//! swaps and session resets are sent from the App side through core's channel between blocks.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use maqam_core::app::{AppCore, NullHost};
use maqam_core::audio::AudioCmd;
use maqam_core::channel::audio_channel;
use maqam_core::sequencer::PlaybackShared;
use maqam_dsp::engine::{Engine, InputSource};
use maqam_dsp::input::{input_queue, InputFrame};
use maqam_dsp::shared::EngineShared;

struct Counting;

static EVENTS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

fn note() {
    if ARMED.with(|a| a.get()) {
        EVENTS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        System.dealloc(ptr, layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static A: Counting = Counting;

const TINY_NAM: &str = r#"{"version":"0.5.4","architecture":"WaveNet","config":{"layers":[{"input_size":1,"condition_size":1,"gated":false,"head_bias":false,"channels":1,"head_size":1,"kernel_size":1,"dilations":[1],"activation":"ReLU"}],"head":null,"head_scale":1.0},"weights":[1,2,0,0,1,0,1,1]}"#;

fn patch(name: &str) -> String {
    std::fs::read_to_string(format!("{}/../../../../patches/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap()
}

#[test]
fn the_engine_never_allocates_or_frees() {
    // the counter works
    ARMED.with(|a| a.set(true));
    let v: Vec<u8> = Vec::with_capacity(std::hint::black_box(10));
    drop(std::hint::black_box(v));
    ARMED.with(|a| a.set(false));
    assert_eq!(EVENTS.swap(0, Ordering::Relaxed), 2);
    let (mut tx, rx) = audio_channel();
    let mut engine = Engine::new(48000, Some(rx), PlaybackShared::new(), EngineShared::new());
    let (mut cap, cons) = input_queue();
    engine.set_input(InputSource::Queue(cons));
    let mut app = AppCore::new(std::path::PathBuf::from("/nonexistent-dir/.globals.ml"), PlaybackShared::new());
    let mut out = vec![0.0f32; 64 * 2];
    let mut blocks = 0u64;
    let mut n_in = 0u64;
    let mut run = |engine: &mut Engine, cap: &mut maqam_dsp::input::InputProducer, out: &mut Vec<f32>, k: usize| {
        for _ in 0..k {
            for _ in 0..64 {
                let v = (0.3 * (n_in as f64 * 0.01).sin()) as f32;
                cap.push(InputFrame { l: v, r: -v, t_ns: 1 });
                n_in += 1;
            }
            cap.set_last_chunk(64);
            ARMED.with(|a| a.set(true));
            engine.process(out, 2, Some(10));
            ARMED.with(|a| a.set(false));
            blocks += 1;
            assert_eq!(EVENTS.load(Ordering::Relaxed), 0, "allocation or free inside the callback (block {blocks})");
        }
    };
    let send = |tx: &mut maqam_core::channel::AudioSender, cmds: Vec<AudioCmd>| {
        for c in cmds {
            tx.send(c);
        }
        tx.flush();
    };
    // a load (more commands than the channel holds: the App's pending queue keeps them)
    for (name, blocks_after) in [("default.mq", 300), ("db.mq", 100), ("dgrowl.mq", 100)] {
        let mut o = app.load_session_text(name, &patch(name), &mut NullHost);
        let cmds = std::mem::take(&mut o.audio);
        send(&mut tx, cmds);
        for _ in 0..20 {
            run(&mut engine, &mut cap, &mut out, 5);
            tx.flush();
        }
        run(&mut engine, &mut cap, &mut out, blocks_after);
    }
    // live edits and toggles
    let lines = [
        "d bayati 4444",
        "c rast 332332 r2",
        "vcf kanun 800 wave saw",
        "vcf bass 500",
        "vcf off",
        "vcf 900",
        "reverb on",
        "flanger on",
        "chorus on",
        "delay on",
        "cab modern",
        "reverb decay 0.98",
        "fx off",
        "sym on",
        "sym kanun 1",
        "sym harmony root 1 fifth 0.5 third 0.25",
        "sym up fifth",
        "sym decay 0.9",
        "vol 0.8",
        "vol mic 0.5",
        "dry 30",
        "bpm 300",
        "s 0.1",
        "x 1",
        "rot",
        "nam gain 3",
        "nam input left",
        "nam off",
        "nam on",
        "pause",
        "start",
        "z 0",
        "clear",
        "g hijaz 22",
    ];
    for l in lines {
        for o in app.execute_line(l, &mut NullHost) {
            send(&mut tx, o.audio);
        }
        run(&mut engine, &mut cap, &mut out, 30);
        tx.flush();
    }
    // NAM model swaps: each replaced model goes back through the retire ring
    for _ in 0..4 {
        let m = maqam_dsp::nam::build_capture(TINY_NAM.as_bytes(), 64).unwrap();
        send(&mut tx, vec![AudioCmd::SetNamModel(m), AudioCmd::SetNamEnabled(true)]);
        run(&mut engine, &mut cap, &mut out, 20);
        tx.flush();
    }
    let before = tx.models_returned();
    send(&mut tx, vec![AudioCmd::ClearNamModel]);
    run(&mut engine, &mut cap, &mut out, 2);
    tx.flush();
    assert!(tx.models_returned() > before);
    // a reset with a model loaded, then another load
    let m = maqam_dsp::nam::build_capture(TINY_NAM.as_bytes(), 64).unwrap();
    send(&mut tx, vec![AudioCmd::SetNamModel(m)]);
    run(&mut engine, &mut cap, &mut out, 5);
    let mut o = app.load_session_text("default.mq", &patch("default.mq"), &mut NullHost);
    let cmds = std::mem::take(&mut o.audio);
    send(&mut tx, cmds);
    for _ in 0..20 {
        run(&mut engine, &mut cap, &mut out, 10);
        tx.flush();
    }
    assert!(blocks > 1000);
    assert_eq!(EVENTS.load(Ordering::Relaxed), 0);
}
