//! The command line of the built binary: `terminal.md` §7 tests 22-24, 28, 29; `services.md` §8
//! tests 40-42 (the render hook) and 47-48 (command mode); `timeline.md` tests 44-46 and 48 as
//! actual WAV writes through `--render`.

mod common;
use common::*;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}

/// Check a render's WAV header (`services.md` 2.3 item 4) and return its frame count.
fn wav_frames(path: &std::path::Path, rate: u32) -> u64 {
    let b = std::fs::read(path).unwrap();
    assert!(b.len() >= 58);
    let frames = u32_at(&b, 46) as u64;
    let data = 4 * frames;
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(u32_at(&b, 4) as u64, 50 + data);
    assert_eq!(&b[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(&b, 16), 18);
    assert_eq!(u16_at(&b, 20), 3);
    assert_eq!(u16_at(&b, 22), 1);
    assert_eq!(u32_at(&b, 24), rate);
    assert_eq!(u32_at(&b, 28), 4 * rate);
    assert_eq!(u16_at(&b, 32), 4);
    assert_eq!(u16_at(&b, 34), 32);
    assert_eq!(u16_at(&b, 36), 0);
    assert_eq!(&b[38..42], b"fact");
    assert_eq!(u32_at(&b, 42), 4);
    assert_eq!(&b[50..54], b"data");
    assert_eq!(u32_at(&b, 54) as u64, data);
    assert_eq!(b.len() as u64, 58 + data);
    frames
}

/// The size of a WAV without reading its samples (the long renders).
fn wav_frames_quick(path: &std::path::Path, rate: u32) -> u64 {
    use std::io::Read;
    let mut h = [0u8; 58];
    std::fs::File::open(path).unwrap().read_exact(&mut h).unwrap();
    assert_eq!(&h[0..4], b"RIFF");
    assert_eq!(u32_at(&h, 24), rate);
    let frames = u32_at(&h, 46) as u64;
    assert_eq!(u32_at(&h, 54) as u64, 4 * frames);
    assert_eq!(std::fs::metadata(path).unwrap().len(), 58 + 4 * frames);
    frames
}

fn render(s: &Sandbox, session: &str, cycles: &str, rate: &str, wav: &str) -> Run {
    s.run(&["--render", session, "--cycles", cycles, "--rate", rate, "--wav", wav])
}

const RENDER_USAGE: &str = "usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]";
const BENCH_USAGE: &str =
    "usage: maqam-live --bench <session.mq> --seconds <s> --frames 64 --rate 48000 [--nam <capture.nam>] [--period-log <path>]";

#[test]
fn terminal_t22_command_split() {
    let s = Sandbox::new("t22");
    let r = s.run(&["d", "bayati", "4444", "--", "--", "m", "--"]);
    assert_eq!(r.code, 0);
    let cmds: Vec<String> = r.stderr_cmd().into_iter().filter(|l| l.starts_with("> ")).collect();
    assert_eq!(cmds, vec!["> d bayati 4444", "> m"]);
}

#[test]
fn terminal_t23_bufsize() {
    let s = Sandbox::new("t23");
    let r = s.run(&["--bufsize=abc", "bpm", "100"]);
    assert_eq!(r.stderr[0], "Failed to parse: invalid digit found in string");
    assert_eq!(r.code, 0);
    let r = s.run(&["--bufsize=-1", "bpm", "100"]);
    assert_eq!(r.stderr[0], "Failed to parse: invalid digit found in string");
    // With a (null) output device the requested size is reported once on stderr.
    let null = |args: &[&str]| Run::from(s.cmd().env("ALSA_CONFIG_PATH", s.file("alsa-null.conf")).args(args).output().unwrap());
    let r = null(&["--bufsize=abc", "bpm 100"]);
    assert_eq!(r.stderr[0], "Failed to parse: invalid digit found in string");
    assert_eq!(r.stderr.iter().filter(|l| l.starts_with("Requested buffer size: ")).collect::<Vec<_>>(), vec!["Requested buffer size: Fixed(64)"]);
    let r = null(&["--bufsize= 128 ", "bpm 100"]);
    assert_eq!(r.stderr.iter().filter(|l| l.starts_with("Requested buffer size: ")).collect::<Vec<_>>(), vec!["Requested buffer size: Fixed(128)"]);
    assert!(!r.stderr.iter().any(|l| l.starts_with("audio output unavailable")));
    assert_eq!(r.stdout, "BPM line → 100.00\n");
}

#[test]
fn terminal_t24_hook_usage() {
    let s = Sandbox::new("t24");
    for args in [
        &["--render", "s.mq", "--cycles", "0", "--rate", "48000", "--wav", "o.wav"][..],
        &["--render", "s.mq", "--cycles", "1"],
        &["--render", "s.mq", "--cycles", "1", "--rate", "48000", "--wav", "o.wav", "--onsets"],
    ] {
        let r = s.run(args);
        assert_eq!(r.code, 2, "{:?}", args);
        assert_eq!(r.stderr, vec![RENDER_USAGE], "{:?}", args);
        assert_eq!(r.stdout, "");
    }
    let r = s.run(&["--bench", "s.mq", "--seconds", "2", "--speed", "2"]);
    assert_eq!((r.code, r.stderr.clone()), (2, vec![BENCH_USAGE.to_string()]));
    for args in [
        &["--bench", "s.mq", "--seconds", "601", "--frames", "64", "--rate", "48000"][..],
        &["--bench", "s.mq", "--seconds", "1", "--frames", "1048577", "--rate", "48000"],
        &["--bench", "s.mq", "--seconds", "1", "--frames", "64", "--rate", "16777217"],
    ] {
        let r = s.run(args);
        assert_eq!((r.code, r.stderr.clone()), (2, vec![BENCH_USAGE.to_string()]), "{:?}", args);
    }
    let r = s.run(&["--render", "s.mq", "--cycles", "1", "--rate", "16777217", "--wav", "o.wav"]);
    assert_eq!((r.code, r.stderr.clone()), (2, vec![RENDER_USAGE.to_string()]));
    // The hooks ignore --bufsize and never open the TUI.
    let r = s.run(&["--bufsize=32", "--render", "s.mq"]);
    assert_eq!((r.code, r.stderr.clone()), (2, vec![RENDER_USAGE.to_string()]));
}

#[test]
fn terminal_t28_render_load_failure() {
    let s = Sandbox::new("t28");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\nP|0|1|d rast 332\n");
    let r = render(&s, "s.mq", "1", "48000", "o.wav");
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr, vec!["maqam-live: could not load s.mq: line 3: duplicate id 0"]);
    assert!(!s.file("o.wav").exists());
    std::fs::remove_file(s.file("s.mq")).unwrap();
    let r = render(&s, "s.mq", "1", "48000", "o.wav");
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr.len(), 1);
    assert_eq!(r.stderr[0], "maqam-live: could not read s.mq: No such file or directory");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 22\n");
    let r = render(&s, "s.mq", "1", "48000", "/nonexistent-dir/o.wav");
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr[0], "maqam-live: could not write /nonexistent-dir/o.wav: No such file or directory");
    // terminal.md 1.5: a session that is not valid UTF-8 is a load error with a fixed text
    std::fs::write(s.file("s.mq"), b"MAQAM_SESSION_V3\nP|0|1|d rast 22 \xff\n").unwrap();
    let r = render(&s, "s.mq", "1", "48000", "o.wav");
    assert_eq!(r.code, 1);
    assert_eq!(r.stderr, vec!["maqam-live: could not load s.mq: stream did not contain valid UTF-8"]);
}

#[test]
fn terminal_t29_onsets() {
    let s = Sandbox::new("t29");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 22\n");
    let r = s.run(&["--render", "s.mq", "--cycles", "1", "--rate", "48000", "--wav", "o.wav", "--onsets", "o.jsonl"]);
    assert_eq!((r.code, r.stdout.as_str()), (0, ""));
    assert!(r.stderr.is_empty(), "{:?}", r.stderr);
    assert_eq!(wav_frames(&s.file("o.wav"), 48000), 48000);
    let text = std::fs::read_to_string(s.file("o.jsonl")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 26);
    assert_eq!(lines[0], "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}");
    let frame = |l: &str| serde_json::from_str::<serde_json::Value>(l).unwrap()["frame"].as_str().unwrap().to_string();
    let count = |f: &str| lines.iter().filter(|l| frame(l) == f).count();
    assert_eq!((count("0"), count("12000"), count("24000"), count("36000")), (14, 3, 5, 4));
    for l in &lines {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        assert_eq!(v["bus"], "dry");
        if v["voice"] == "snare" {
            assert_eq!(v["freq_hz"], "0.000000");
        }
    }
}

#[test]
fn services_t40_render_usage_and_failures() {
    let s = Sandbox::new("t40");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 4444\n");
    let r = s.run(&["--render", "s.mq", "--cycles", "2", "--rate", "48000"]);
    assert_eq!((r.code, r.stderr.clone()), (2, vec![RENDER_USAGE.to_string()]));
    assert_eq!(render(&s, "s.mq", "0", "48000", "o.wav").code, 2);
    assert_eq!(render(&s, "missing.mq", "1", "48000", "o.wav").code, 1);
}

#[test]
fn services_t41_wav_layout() {
    // The header layout, byte for byte, for 2 samples 0.5, -1.0 at 48000.
    let mut b = maqam_dsp::render::wav_header(48000, 2).to_vec();
    b.extend_from_slice(&0.5f32.to_le_bytes());
    b.extend_from_slice(&(-1.0f32).to_le_bytes());
    assert_eq!(b.len(), 66);
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(u32_at(&b, 4), 58);
    assert_eq!((u16_at(&b, 20), u16_at(&b, 22), u32_at(&b, 24), u32_at(&b, 28)), (3, 1, 48000, 192000));
    assert_eq!((u16_at(&b, 32), u16_at(&b, 34), u16_at(&b, 36)), (4, 32, 0));
    assert_eq!(&b[38..42], b"fact");
    assert_eq!((u32_at(&b, 42), u32_at(&b, 46)), (4, 2));
    assert_eq!(&b[50..54], b"data");
    assert_eq!(u32_at(&b, 54), 8);
    assert_eq!(f32::from_le_bytes(b[58..62].try_into().unwrap()), 0.5);
    assert_eq!(f32::from_le_bytes(b[62..66].try_into().unwrap()), -1.0);
    // A file the binary writes has the same layout.
    let s = Sandbox::new("t41");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 22\n");
    assert_eq!(render(&s, "s.mq", "1", "8000", "o.wav").code, 0);
    assert_eq!(wav_frames(&s.file("o.wav"), 8000), 8000);
}

#[test]
fn services_t42_length_and_determinism() {
    let s = Sandbox::new("t42");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 4444\n");
    assert_eq!(render(&s, "s.mq", "2", "48000", "a.wav").code, 0);
    assert_eq!(render(&s, "s.mq", "2", "48000", "b.wav").code, 0);
    assert_eq!(wav_frames(&s.file("a.wav"), 48000), 384000);
    assert_eq!(std::fs::metadata(s.file("a.wav")).unwrap().len(), 58 + 1_536_000);
    assert!(std::fs::read(s.file("a.wav")).unwrap() == std::fs::read(s.file("b.wav")).unwrap(), "renders are deterministic");
    std::fs::remove_file(s.file("b.wav")).unwrap();
    // patches/db.mq at 48 kHz hits the 600 s cap.
    let db = patches().join("db.mq");
    let r = render(&s, db.to_str().unwrap(), "1", "48000", "db.wav");
    assert_eq!(r.code, 0, "{:?}", r.stderr);
    assert_eq!(wav_frames_quick(&s.file("db.wav"), 48000), 28_800_000);
}

#[test]
fn services_t47_command_mode_split() {
    let s = Sandbox::new("t47");
    std::fs::copy(patches().join("bayati.mq"), s.file("bayati.mq")).unwrap();
    let r = s.run(&["load", "bayati.mq", "--", "m2"]);
    let cmds: Vec<String> = r.stderr_cmd().into_iter().filter(|l| l.starts_with("> ")).collect();
    assert_eq!(cmds, vec!["> load bayati.mq", "> m2"]);
    let r = s.run(&["--", "--", "x", "--"]);
    let cmds: Vec<String> = r.stderr_cmd().into_iter().filter(|l| l.starts_with("> ")).collect();
    assert_eq!(cmds, vec!["> x"]);
    // An empty command list still prints the message.
    let r = s.run(&["--"]);
    assert_eq!((r.code, r.stdout.as_str()), (0, "? for help\n"));
}

#[test]
fn services_t48_record_in_command_mode() {
    let s = Sandbox::new("t48");
    let path = maqam_services::testkit::fake_ffmpeg(s.path(), true);
    let r = Run::from(s.cmd().env("PATH", &path).args(["d rast 4", "--", "m"]).output().unwrap());
    assert_eq!(r.code, 0);
    assert_eq!(r.stderr_cmd(), vec!["> d rast 4", "> m", "◉ rendering 1×…"]);
    let out = r.stdout.strip_suffix('\n').unwrap();
    let ts = out.strip_prefix("./maqam-").and_then(|x| x.strip_suffix(".mp4")).unwrap_or_else(|| panic!("{:?}", out));
    assert!(!ts.is_empty() && ts.bytes().all(|b| b.is_ascii_digit()), "{}", out);
    assert!(s.path().join(&out[2..]).exists());
    assert!(!std::fs::read_dir(s.path()).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".partial.")));
    // Without ffmpeg.
    let s2 = Sandbox::new("t48b");
    let r = s2.run(&["d rast 4", "--", "m"]);
    assert_eq!(r.code, 0);
    assert_eq!(r.stdout, "✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again\n");
    // Preconditions are checked in the App: an empty timeline.
    let r = s2.run(&["m"]);
    assert_eq!(r.stdout, "✗ nothing to record; add a phrase first, then run m again\n");
}

#[test]
fn timeline_t44_db_cycles() {
    let s = Sandbox::new("t44");
    let db = patches().join("db.mq");
    assert_eq!(render(&s, db.to_str().unwrap(), "1", "8000", "o1.wav").code, 0);
    assert_eq!(render(&s, db.to_str().unwrap(), "3", "8000", "o3.wav").code, 0);
    assert_eq!(wav_frames_quick(&s.file("o1.wav"), 8000), 4_800_000);
    assert_eq!(std::fs::metadata(s.file("o1.wav")).unwrap().len(), 58 + 19_200_000);
    assert!(std::fs::read(s.file("o1.wav")).unwrap() == std::fs::read(s.file("o3.wav")).unwrap(), "--cycles 3 writes the same bytes");
    // m on db.mq is rejected as too long (db.mq's TONE3000 row starts a login, offline, whose
    // failure may replace the message: the event log is checked instead).
    let text = std::fs::read_to_string(&db).unwrap();
    let no_nam: String = text.lines().filter(|l| !l.starts_with("N|")).map(|l| format!("{}\n", l)).collect();
    s.write("db-no-nam.mq", &no_nam);
    let r = s.run_logged(&["load", "db-no-nam.mq", "--", "m"]);
    assert!(r.stdout.starts_with("✗ recording too long: "), "{}", r.stdout);
    assert!(r.stdout.ends_with(" s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again\n"), "{}", r.stdout);
    let l = s.log();
    assert_eq!(find(&l, "2", "Command").field("line"), Some("m"));
    find(&l, "2", "Rejected");
}

#[test]
fn timeline_t45_default_cycles() {
    let s = Sandbox::new("t45");
    let d = patches().join("default.mq");
    assert_eq!(render(&s, d.to_str().unwrap(), "2", "8000", "a.wav").code, 0);
    assert_eq!(wav_frames_quick(&s.file("a.wav"), 8000), 4_096_128);
    std::fs::remove_file(s.file("a.wav")).unwrap();
    assert_eq!(render(&s, d.to_str().unwrap(), "1", "48000", "b.wav").code, 0);
    assert_eq!(wav_frames_quick(&s.file("b.wav"), 48000), 12_288_128);
}

#[test]
fn timeline_t46_control_frames() {
    let s = Sandbox::new("t46");
    s.write("s.mq", "MAQAM_SESSION_V3\nB|0|120\nP|1|2|d bayati 22\nJ|2|1|2\nP|4|1|g hijaz 22\nT|3|stop\n");
    assert_eq!(render(&s, "s.mq", "2", "48000", "o.wav").code, 0);
    assert_eq!(wav_frames(&s.file("o.wav"), 48000), 480_064);
}

#[test]
fn timeline_t48_only_jumps() {
    let s = Sandbox::new("t48t");
    s.write("s.mq", "MAQAM_SESSION_V3\nJ|1|2|0\nJ|2|1|0\n");
    let r = render(&s, "s.mq", "4", "48000", "o.wav");
    assert_eq!(r.code, 0, "{:?}", r.stderr);
    assert_eq!(wav_frames(&s.file("o.wav"), 48000), 0);
    assert_eq!(std::fs::metadata(s.file("o.wav")).unwrap().len(), 58);
    let r = s.run(&["load s.mq", "--", "m"]);
    assert_eq!(r.stdout, "✗ no musical phrases to render; add a non-control phrase first, then run m again\n");
}

#[test]
fn render_logs_only_its_session_load() {
    let s = Sandbox::new("rlog");
    s.write("s.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 22\n");
    let r = Run::from(
        s.cmd()
            .env("MAQAM_EVENT_LOG", s.file("events.log"))
            .args(["--render", "s.mq", "--cycles", "1", "--rate", "8000", "--wav", "o.wav"])
            .output()
            .unwrap(),
    );
    assert_eq!(r.code, 0);
    let l = s.log();
    check_format(&l);
    let names: Vec<&str> = l.iter().map(|x| x.label()).collect();
    assert_eq!(&names[..3], &["Session", "ReadOrWrite", "Done"]);
    assert_eq!(*names.last().unwrap(), "Loaded");
    assert!(l.iter().all(|x| x.interaction() == 1));
}

/// OS error texts are C's `strerror` text with nothing added (`commands.md` 1.1), in the messages
/// the App shows (globals written first, `timeline.md` test 40; a failed save).
#[test]
fn messages_end_with_the_os_error_text() {
    let s = Sandbox::new("ostext");
    let r = Run::from(s.cmd().env("MAQAM_GLOBALS_PATH", "/nonexistent-dir/g.ml").args(["vol 0.5"]).output().unwrap());
    assert_eq!(r.stdout, "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory\n");
    let r = s.run(&["save /nonexistent-dir/x.mq"]);
    assert_eq!(r.stdout, "✗ save failed: No such file or directory\n");
    let r = s.run(&["load /nonexistent-dir/x.mq"]);
    assert_eq!(r.stdout, "✗ load failed: No such file or directory\n");
}
