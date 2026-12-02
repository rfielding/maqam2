//! Recording tests (`services.md` 8, tests 35-39) and the cleanup property.

use std::path::Path;
use std::sync::Arc;

use maqam_core::app::{AppCore, NullHost};
use maqam_core::sequencer::PlaybackShared;
use maqam_core::timeline::Row;

use super::*;
use crate::testkit::TempDir;

fn rows(lines: &[&str]) -> Vec<Row> {
    let mut a = AppCore::new(std::path::PathBuf::from("/nonexistent-dir/.globals.ml"), PlaybackShared::new());
    for l in lines {
        for o in a.execute_line(l, &mut NullHost) {
            assert!(!o.message.is_error(), "{}: {:?}", l, o.message);
        }
    }
    a.timeline.rows.clone()
}

const TS: u64 = 1764201600;

fn fixed_clock() -> u64 {
    TS
}

use crate::testkit::fake_ffmpeg;

fn env_in(dir: &TempDir, path: Option<std::ffi::OsString>) -> RecordEnv {
    let out = dir.path().join("out");
    let tmp = dir.path().join("tmp");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    RecordEnv { out_dir: out, tmp, ffmpeg: Ffmpeg { path }, renderer: Arc::new(DspRenderer), clock: fixed_clock }
}

fn names(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[test]
fn services_t35_lengths_and_wav_header() {
    let r = rows(&["d bayati 4444"]);
    let rec = maqam_dsp::recorder::render(&r, 1).expect("render");
    assert_eq!(rec.entries.len(), 1);
    assert_eq!(rec.entries[0].frames, 176400);
    assert_eq!(rec.tail_frames, 99225);
    assert_eq!(rec.frames, 275625);
    let wav = rec.wav_bytes();
    assert_eq!(wav.len(), 44 + 1_102_500);
    let u32at = |i: usize| u32::from_le_bytes([wav[i], wav[i + 1], wav[i + 2], wav[i + 3]]);
    let u16at = |i: usize| u16::from_le_bytes([wav[i], wav[i + 1]]);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(u32at(4), 1102536);
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!((u32at(16), u16at(20), u16at(22), u32at(24), u32at(28), u16at(32), u16at(34)), (16, 1, 2, 44100, 176400, 4, 16));
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(u32at(40), 1102500);
    let rec2 = maqam_dsp::recorder::render(&r, 2).expect("render");
    assert_eq!(rec2.entries.len(), 2);
    assert_eq!(rec2.bar_frames, 352800);
    assert_eq!(rec2.frames, 352800 + 99225);
}

#[test]
fn services_t36_ffmpeg_argv() {
    let d = "/tmp/maqam-live-0123456789abcdef";
    let script = format!("{}/maqam-filter.txt", d);
    let argv = format!("nice -n 10 ffmpeg {}", ffmpeg_args(d, TS, GraphArg::Script(&script)).join(" "));
    assert_eq!(
        argv,
        "nice -n 10 ffmpeg -y -i /tmp/maqam-live-0123456789abcdef/maqam-live.wav -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-carpet.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-gosper.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-jumps.ppm -filter_complex_script /tmp/maqam-live-0123456789abcdef/maqam-filter.txt -map [v] -map 0:a -c:v libx264 -preset veryfast -threads 1 -crf 18 -pix_fmt yuv420p -movflags +faststart -c:a aac -b:a 320k -r 30 -shortest ./.maqam-1764201600.partial.mp4"
    );
    let inline = ffmpeg_args(d, TS, GraphArg::Inline("G;x"));
    assert!(inline.windows(2).any(|w| w[0] == "-filter_complex" && w[1] == "G;x"));
}

#[test]
fn services_t36_success_renames_and_cleans_up() {
    let dir = TempDir::new("rec-ok");
    let env = env_in(&dir, Some(fake_ffmpeg(dir.path(), true)));
    let r = rows(&["d rast 22"]);
    let mut calls = 0;
    let res = record(&r, 1, &env, &mut |_, _| calls += 1);
    assert_eq!(res, Ok("./maqam-1764201600.mp4".to_string()));
    assert!(calls >= 1);
    assert_eq!(names(&env.out_dir), vec!["maqam-1764201600.mp4".to_string()]);
    assert!(names(&env.tmp).is_empty(), "{:?}", names(&env.tmp));
    let log = std::fs::read_to_string(dir.path().join("calls.txt")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1);
    let d = lines[0].split_whitespace().nth(2).unwrap().trim_end_matches("/maqam-live.wav").to_string();
    assert!(d.starts_with(&format!("{}/maqam-live-", env.tmp.display())));
    let hex = d.rsplit("maqam-live-").next().unwrap();
    assert_eq!(hex.len(), 16);
    assert!(hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(lines[0], ffmpeg_args(&d, TS, GraphArg::Script(&format!("{}/maqam-filter.txt", d))).join(" "));
}

#[test]
fn services_t37_ffmpeg_failure_keeps_only_the_log() {
    let dir = TempDir::new("rec-fail");
    let env = env_in(&dir, Some(fake_ffmpeg(dir.path(), false)));
    let r = rows(&["d rast 22"]);
    let res = record(&r, 1, &env, &mut |_, _| {});
    let dirs = names(&env.tmp);
    assert_eq!(dirs.len(), 1, "{:?}", dirs);
    let d = env.tmp.join(&dirs[0]);
    assert_eq!(
        res,
        Err(RecordFail::Encode(format!(
            "ffmpeg failed to create MP4; read {}/maqam-ffmpeg.log, fix the ffmpeg error shown there, then run m again",
            d.display()
        )))
    );
    assert_eq!(names(&d), vec!["maqam-ffmpeg.log".to_string()]);
    assert_eq!(std::fs::read_to_string(d.join("maqam-ffmpeg.log")).unwrap(), "fake ffmpeg error\n");
    assert!(names(&env.out_dir).is_empty());
    let log = std::fs::read_to_string(dir.path().join("calls.txt")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains(" -filter_complex_script "));
    assert!(lines[1].contains(" -filter_complex [2:v]format=rgba,colorkey=0x000000:0.02:0.05,rotate="));
    assert!(lines[1].contains("[carpet][wv]overlay=format=auto[v] -map"));
    assert!(!lines[1].contains("subtitles="));
}

#[test]
fn services_t34_ffmpeg_missing() {
    let dir = TempDir::new("noff");
    let f = Ffmpeg { path: Some(dir.path().as_os_str().to_owned()) };
    assert_eq!(f.check().unwrap_err(), "video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again");
    // ffmpeg vanishing between the check and the encode: no partial file, no temp files left.
    let env = env_in(&dir, Some(dir.path().join("empty").into_os_string()));
    let res = record(&rows(&["d rast 22"]), 1, &env, &mut |_, _| {});
    assert_eq!(
        res,
        Err(RecordFail::Encode("video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again".into()))
    );
    assert!(names(&env.tmp).is_empty());
    assert!(names(&env.out_dir).is_empty());
}

#[test]
fn ffmpeg_check_failure_status() {
    let dir = TempDir::new("badff");
    crate::testkit::write_script(&dir.path().join("ffmpeg"), "#!/bin/sh\nexit 3\n");
    let path = format!("{}:/usr/bin:/bin", dir.path().display());
    assert_eq!(
        Ffmpeg { path: Some(path.into()) }.check().unwrap_err(),
        "ffmpeg is installed but did not run successfully; run ffmpeg -version in your shell, fix that error, then run m again"
    );
}

#[test]
fn private_dir_mode_and_tmp_rules() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("pd");
    let d = private_dir(dir.path()).unwrap();
    assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(tmp_base(None), Path::new("/tmp"));
    assert_eq!(tmp_base(Some("relative/x")), Path::new("/tmp"));
    assert_eq!(tmp_base(Some("/a b")), Path::new("/tmp"));
    assert_eq!(tmp_base(Some("/var/tmp/")), Path::new("/var/tmp"));
    assert_eq!(tmp_base(Some("/var/tmp//")), Path::new("/var/tmp"));
    assert_eq!(tmp_base(Some("/")), Path::new("/tmp"));
    assert_eq!(tmp_base(Some("")), Path::new("/tmp"));
    assert_eq!(tmp_base(Some("/x_y.z-1")), Path::new("/x_y.z-1"));
}

#[test]
fn rename_failure_removes_the_partial() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("rec-ren");
    let mut env = env_in(&dir, Some(fake_ffmpeg(dir.path(), true)));
    // The destination is an existing non-empty directory: rename fails after ffmpeg succeeded.
    std::fs::create_dir_all(env.out_dir.join("maqam-1764201600.mp4/x")).unwrap();
    env.renderer = Arc::new(DspRenderer);
    let res = record(&rows(&["d rast 22"]), 1, &env, &mut |_, _| {});
    match res {
        Err(RecordFail::Rename(m)) => {
            assert!(m.starts_with("could not record: "), "{}", m);
            assert!(m.ends_with("; check free disk space and the temp directory, then run m again"));
        }
        other => panic!("{:?}", other),
    }
    assert_eq!(names(&env.out_dir), vec!["maqam-1764201600.mp4".to_string()]);
    assert!(names(&env.tmp).is_empty());
    let _ = std::fs::set_permissions(&env.out_dir, std::fs::Permissions::from_mode(0o755));
}

#[test]
fn services_t38_ring_geometry_and_graph() {
    let r = rows(&["d rast 22"]);
    let score = geometry::Score::new(&r);
    let pos: Vec<(String, String)> = score.ticks.iter().map(|t| (format!("{:.2}", t.x), format!("{:.2}", t.y))).collect();
    assert_eq!(
        pos,
        vec![
            ("791.32".to_string(), "208.68".to_string()),
            ("791.32".to_string(), "511.32".to_string()),
            ("488.68".to_string(), "511.32".to_string()),
            ("488.68".to_string(), "208.68".to_string())
        ]
    );
    assert_eq!(score.ticks.iter().map(|t| t.kick).collect::<Vec<_>>(), [true, false, true, false]);
    let entries = maqam_dsp::recorder::expand(&r, 1);
    let rec_frames = entries.iter().map(|e| e.frames).sum::<u64>();
    let hl = graph::highlight_chain(&r, &entries, rec_frames, &score);
    assert!(hl.contains("drawbox=x=788:y=206:w=6:h=6:color=0x666666@0.72:t=fill:enable='between(t,0.000000,1.000000)'"), "{}", hl);
    assert!(hl.contains("drawbox=x=790:y=208:w=3:h=3:color=0xA0A0A0@0.88"));
    assert!(hl.contains("drawbox=x=789:y=509:w=4:h=4:color=0x666666@0.72"));
    assert!(hl.starts_with("drawbox=x=486:y=508:w=6:h=6:color=0x666666@0.72"), "{}", hl);
    let rho = graph::rotation(&entries, 1, &score);
    assert_eq!(
        rho,
        "((0.785398*between(t,0.000000,0.249900)+2.356194*between(t,0.250000,0.499900))+(3.926991*between(t,0.500000,0.749900)+5.497787*between(t,0.750000,0.999900)))"
    );
    let g = graph::gosper_chain(&rho, &hl);
    let full = graph::with_subtitles(&g, "/tmp/D/maqam-live.ass");
    assert!(full.ends_with("[carpet][wv]overlay=format=auto[base];[base]subtitles=/tmp/D/maqam-live.ass[v]"));
    assert!(graph::plain(&g).ends_with("colorchannelmixer=aa=0.16[wv];[carpet][wv]overlay=format=auto[v]"));
    assert_eq!(graph::rotation(&entries, 1, &geometry::Score::default()), "0");
}

#[test]
fn rotation_odd_terms_and_cycles() {
    let r = rows(&["d rast 3"]);
    // `d rast 3`: remembered rhythm 332 repeated 3 times; 8 subdivisions per bar.
    let entries = maqam_dsp::recorder::expand(&r, 2);
    let score = geometry::Score::new(&r);
    let rho = graph::rotation(&entries, 2, &score);
    assert!(rho.contains("between(mod(t,6.000000),"), "{}", rho);
    let r1 = rows(&["d rast 111"]);
    let e1 = maqam_dsp::recorder::expand(&r1, 1);
    let s1 = geometry::Score::new(&r1);
    let rho1 = graph::rotation(&e1, 1, &s1);
    assert!(rho1.starts_with("((") && rho1.matches('+').count() == 2, "{}", rho1);
}

#[test]
fn services_t39_ass_times_and_header() {
    assert_eq!(ass::fmt_time(3725.456), "1:02:05.45");
    assert_eq!(ass::fmt_time(0.0), "0:00:00.00");
    let r = rows(&["d rast 44"]);
    let entries = maqam_dsp::recorder::expand(&r, 1);
    let bar = entries.iter().map(|e| e.frames).sum::<u64>();
    let score = geometry::Score::new(&r);
    let text = ass::build(&r, &entries, 1, bar, bar + 99225, &score);
    assert!(text.starts_with("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\n"));
    assert!(text.contains("\nDialogue: 2,0:00:00.00,0:00:02.00,Line,,0,0,0,,{\\1c&H00A0FF70&}   bpm:120  sus:1.2s\n"), "{}", text);
    assert!(text.contains("\nDialogue: 2,0:00:00.00,0:00:02.00,URL,,0,0,0,,https://github.com/rfielding/maqam\n"));
    let r16 = rows(&["d bayati 4444"]);
    let e16 = maqam_dsp::recorder::expand(&r16, 1);
    let t16 = ass::build(&r16, &e16, 1, 176400, 275625, &geometry::Score::new(&r16));
    assert!(t16.contains("Dialogue: 2,0:00:00.00,0:00:04.00,Line,,0,0,0,,{\\1c&H00A0FF70&}   bpm:120  sus:1.2s\n"));
}

#[test]
fn ass_rows_lanes_and_stop_lines() {
    let r = rows(&["d rast 22", "e rast 22", "j 0 2"]);
    let entries = maqam_dsp::recorder::expand(&r, 1);
    assert_eq!(entries.len(), 4);
    let bar = entries.iter().map(|e| e.frames).sum::<u64>();
    let score = geometry::Score::new(&r);
    let text = ass::build(&r, &entries, 1, bar, bar + 99225, &score);
    // First entry: row 0 active, subdivision 0 highlighted, row 1 next (leaving), a lane from the jump.
    let first = "Dialogue: 2,0:00:00.00,0:00:00.25,Line,,0,0,30,,•{\\1c&H0000FF00&}\\h\\h0:\\h▶\\h┌──>[1/1]\\h\\h\\h\\h\\h\\hd\\hrast\\h22\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h\\h{\\1c&H00000000&\\3c&H00FFFFFF&\\bord6\\shad0}X{\\1c&H0000FF00&\\3c&H00000000&\\bord0\\shad0}.X.\\h\\h1/1\\h9/8\\h27/22\\h4/3\\h3/2\n";
    assert!(text.contains(first), "{}", text);
    assert!(text.contains("Dialogue: 2,0:00:00.00,0:00:01.00,Line,,0,0,56,,•{\\1c&H00FF8080&}\\h\\h1:\\h▸\\h│\\h\\h\\h[1/1]"), "{}", text);
    assert!(text.contains("Dialogue: 1,0:00:00.00,0:00:01.00,JumpCounter,,0,0,0,,{\\pos(640,233)}[1/2]\n"));
    // No stop row: a virtual stop line after the row of the last entry (row 1), before the jump row.
    assert!(text.contains("Dialogue: 2,0:00:00.00,0:00:01.00,Line,,0,0,82,,•{\\1c&H00909090&}---:\\h·\\h│\\h\\h\\h[stop]\\h\\h\\h\\h\\hstop\n"));
    assert!(text.contains("Dialogue: 2,0:00:00.00,0:00:01.00,Line,,0,0,108,,•{\\1c&H00909090&}\\h\\h2:\\h·\\h│\\h\\h\\h[1/2]\\h\\h\\h\\h\\h\\hj\\h0\\h2\n"));
    // Second entry: leaving row 1 on pass 0 of the jump, which is the upcoming jump source.
    assert!(text.contains("Dialogue: 2,0:00:01.00,0:00:02.00,Line,,0,0,108,,•{\\1c&H00909090&}\\h\\h2:\\h·\\h●\\h\\h\\h[1/2]"));
    assert!(text.contains("Dialogue: 1,0:00:02.00,0:00:03.00,JumpCounter,,0,0,0,,{\\pos(640,233)}[2/2]\n"));
    // The last entry marks the virtual stop line as next.
    assert!(text.contains("Dialogue: 2,0:00:03.00,0:00:04.00,Line,,0,0,82,,•{\\1c&H00FF8080&}---:\\h▸\\h│\\h\\h\\h[stop]"));
    // The closing line after the last bar.
    assert!(text.ends_with("Dialogue: 2,0:00:04.00,0:00:06.25,Line,,0,0,56,,•{\\1c&H0000FF00&}---:\\h▶\\h\\h\\h\\h\\h[stop]\\h\\h\\h\\h\\hstop\n"), "{}", text);
}

#[test]
fn carpet_layers_are_ppm_and_overlays_mostly_black() {
    let r = rows(&["d bayati 4444", "a hijaz 332", "j 0 2"]);
    let score = geometry::Score::new(&r);
    let bg = carpet::background(&r, &score).ppm();
    assert!(bg.starts_with(b"P6\n1280 720\n255\n"));
    assert_eq!(bg.len(), 16 + 1280 * 720 * 3);
    let go = carpet::gosper(&r, &score);
    let lit = go.px.chunks(3).filter(|p| p != &[0, 0, 0]).count();
    assert!(lit > 1000 && lit < 1280 * 720 / 4, "{}", lit);
    let ju = carpet::jumps(&score);
    assert!(ju.px.iter().any(|&b| b != 0));
    let none = carpet::jumps(&geometry::Score::new(&rows(&["d rast 4"])));
    assert!(none.px.iter().all(|&b| b == 0));
    assert_eq!(carpet::label_title(&r[0]), "D BAYATI");
    assert_eq!(carpet::label_title(&rows(&["d rast 4444"])[0]), "D");
    assert_eq!(carpet::label_ratios(&r[0]), "12/11 32/27 4/3 3/2");
}

/// Optional: the real ffmpeg, when it is on PATH, makes a playable file.
#[test]
fn real_ffmpeg_if_available() {
    if Ffmpeg::default().check().is_err() {
        return;
    }
    let dir = TempDir::new("real-ff");
    let env = env_in(&dir, None);
    let res = record(&rows(&["d rast 22"]), 1, &env, &mut |_, _| {});
    eprintln!("real ffmpeg: {:?}", res);
    match res {
        Ok(p) => {
            assert_eq!(p, "./maqam-1764201600.mp4");
            let len = std::fs::metadata(env.out_dir.join("maqam-1764201600.mp4")).unwrap().len();
            assert!(len > 1000);
            assert!(names(&env.tmp).is_empty());
        }
        // An ffmpeg without libx264 fails both attempts; the cleanup rule still holds.
        Err(RecordFail::Encode(_)) => assert!(names(&env.out_dir).is_empty()),
        Err(e) => panic!("{:?}", e),
    }
}

/// Manual check of the free-tier pictures: `MAQAM_SERVICES_SAMPLE_DIR=<dir> cargo test -p
/// maqam-services --release -- --ignored sample_recording` writes a recording of
/// `patches/bayati.mq` and its still layers there, to be looked at.
#[test]
#[ignore]
fn sample_recording() {
    let Ok(out) = std::env::var("MAQAM_SERVICES_SAMPLE_DIR") else { return };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches/bayati.mq")).unwrap();
    let mut a = AppCore::new(std::path::PathBuf::from("/nonexistent-dir/.globals.ml"), PlaybackShared::new());
    let o = a.load_session_text("bayati.mq", &text, &mut NullHost);
    assert!(!o.message.is_error(), "{:?}", o.message);
    let r = a.timeline.rows.clone();
    let score = geometry::Score::new(&r);
    std::fs::write(out.join("carpet.ppm"), carpet::background(&r, &score).ppm()).unwrap();
    std::fs::write(out.join("gosper.ppm"), carpet::gosper(&r, &score).ppm()).unwrap();
    std::fs::write(out.join("jumps.ppm"), carpet::jumps(&score).ppm()).unwrap();
    let env = RecordEnv { out_dir: out.clone(), tmp: out.clone(), ffmpeg: Ffmpeg::default(), renderer: Arc::new(DspRenderer), clock: fixed_clock };
    eprintln!("{:?}", record(&r, 1, &env, &mut |_, _| {}));
}
