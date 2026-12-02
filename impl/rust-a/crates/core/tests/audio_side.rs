//! The audio side: commands cross the 512-command channel in order without blocking
//! (`timeline.md` 5.7, conformance test 49), and the receive path, the sequencer's command
//! handling and its frames allocate and free nothing (registry proof "The audio callback never
//! blocks"; `timeline.md` 8).

mod common;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::App;
use maqam_core::audio::AudioCmd;
use maqam_core::channel::{audio_channel, RetireSink};
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::{PlaybackShared, SeqApply, Sequencer};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static EVENTS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if COUNTING.with(|c| c.get()) {
            EVENTS.with(|e| e.set(e.get() + 1));
        }
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if COUNTING.with(|c| c.get()) {
            EVENTS.with(|e| e.set(e.get() + 1));
        }
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if COUNTING.with(|c| c.get()) {
            EVENTS.with(|e| e.set(e.get() + 1));
        }
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static A: Counting = Counting;

fn counted<R>(f: impl FnOnce() -> R) -> (R, usize) {
    EVENTS.with(|e| e.set(0));
    COUNTING.with(|c| c.set(true));
    let r = f();
    COUNTING.with(|c| c.set(false));
    (r, EVENTS.with(|e| e.get()))
}

#[test]
fn timeline_t49_load_4096_rows_through_the_channel() {
    let mut a = App::new();
    let mut text = String::from("MAQAM_SESSION_V3\n");
    for i in 0..4096 {
        text.push_str(&format!("P|{}|1|d bayati 22\n", i));
    }
    let p = a.dir.file("big.mq");
    std::fs::write(&p, text).unwrap();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    let (mut tx, mut rx) = audio_channel();
    let outs = a.core.execute_line(&format!("load {}", p.display()), &mut a.host);
    for o in outs {
        log.log_part(log.next_session(), &o);
        for c in o.audio {
            tx.send(c);
        }
        tx.flush();
    }
    let resync = std::fs::read_to_string(&lp).unwrap().lines().filter(|l| l.contains("\"label\":\"Resync\"")).count();
    assert_eq!(resync, 4112);
    // a callback double: takes what is waiting each period; the App refills at each tick
    let mut received = Vec::new();
    let mut ticks = 0;
    while received.len() < 4112 {
        while let Some(c) = rx.try_recv() {
            received.push(c.name());
        }
        tx.flush();
        ticks += 1;
        assert!(ticks <= 10, "took more than 10 ticks");
    }
    assert_eq!(received[0], "Clear");
    assert_eq!(received[1], "ResetSessionState");
    assert_eq!(received[15..4112 - 1].iter().filter(|n| **n == "AddPhrase").count(), 4096);
    assert_eq!(received[4111], "SetCurPhrase");
}

#[test]
fn the_receive_path_and_the_sequencer_never_allocate() {
    // App side: build everything heap-allocated first
    let mut a = App::new();
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/default.mq");
    let mut cmds: Vec<AudioCmd> = Vec::new();
    for o in a.core.execute_line(&format!("load {}", patch.display()), &mut a.host) {
        cmds.extend(o.audio);
    }
    for line in ["i 3 d rast 332", "edit 4 g hijaz 44", "x 5", "up 7", "rot", "bpm 150", "z 2", "j 0 3", "clear", "d bayati 22"] {
        for o in a.core.execute_line(line, &mut a.host) {
            cmds.extend(o.audio);
        }
    }
    let (mut tx, mut rx) = audio_channel();
    let mut seq = Sequencer::new(48000.0, PlaybackShared::new());
    // the first 512 commands, then frames, then the rest: all on this "audio" thread
    let mut pending = cmds.into_iter();
    let mut frames = 0u64;
    loop {
        let mut sent = 0;
        for c in pending.by_ref() {
            tx.send(c);
            sent += 1;
            if sent == 400 {
                break;
            }
        }
        tx.flush();
        let ((), n) = counted(|| {
            while let Some(c) = rx.try_recv() {
                match seq.apply(c, &mut rx) {
                    SeqApply::Done | SeqApply::Cleared => {}
                    SeqApply::NotMine(other) => rx.retire(maqam_core::audio::Retired::Cmd(other)),
                }
            }
            for _ in 0..48_000 {
                let f = seq.tick();
                if f.stepped {
                    frames += 1;
                }
            }
        });
        assert_eq!(n, 0, "the audio side allocated or freed");
        tx.flush(); // frees the retired items on the App side
        if sent == 0 {
            break;
        }
    }
    assert!(frames > 0);
    assert_eq!(rx.leaked(), 0);
}
