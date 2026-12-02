//! Engine conformance tests: `signal-chain.md` C18-C24, C26, C27, C29, C36, C37, the per-tick
//! VCF steps of C7, and `synthesis.md` 32, 35, 36.

use super::*;
use crate::input::input_queue;
use maqam_core::audio::PlayRow;
use maqam_core::session::{parse_session, LoadContext};
use maqam_core::settings::{Effect, FxParam, ValueChange, VcfChange};
use maqam_core::timeline::Row;
use maqam_core::tuning::Tuning;

fn engine(sr: u32) -> Engine {
    Engine::new(sr, None, PlaybackShared::new(), EngineShared::new())
}

fn rows_of(lines: &[&str]) -> Vec<Row> {
    let text = format!("MAQAM_SESSION_V3\n{}\n", lines.join("\n"));
    let t = Tuning::default();
    let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
    parse_session(&text, &ctx).unwrap().rows
}

fn add_rows(e: &mut Engine, rows: &[Row]) {
    for r in rows {
        e.apply(AudioCmd::AddPhrase(PlayRow::from_row(r)));
    }
    e.apply(AudioCmd::SetCurPhrase(0));
}

/// An engine whose input is a queue fed with a constant frame.
fn with_input(sr: u32, l: f32, r: f32, frames: usize) -> Engine {
    let mut e = engine(sr);
    let (mut p, c) = input_queue();
    for _ in 0..frames {
        p.push(InputFrame { l, r, t_ns: 0 });
    }
    p.set_last_chunk(frames);
    e.set_input(InputSource::Queue(c));
    e
}

fn stereo(e: &mut Engine, n: usize) -> Vec<(f32, f32)> {
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    e.process_stereo(&mut l, &mut r);
    l.into_iter().zip(r).collect()
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{a} vs {b}");
}

fn vcf(target: Bus, enabled: bool) -> VcfChange {
    VcfChange { enabled: Some(enabled), target: Some(target), ..VcfChange::default() }
}

/// C18.
#[test]
fn signal_chain_c18_mic_bus() {
    let mut e = with_input(48000, 0.5, 0.5, 10);
    let o = stereo(&mut e, 3);
    assert_eq!(o[0], (0.5, 0.5));
    let mut e = with_input(48000, 0.5, 0.5, 10);
    e.apply(AudioCmd::SetVol(2.0));
    e.apply(AudioCmd::SetBusVol(Bus::Mic, 0.75));
    let o = stereo(&mut e, 3);
    assert_eq!(o[0], (0.75, 0.75));
    let mut e = with_input(48000, 1.5, 1.5, 10);
    let o = stereo(&mut e, 3);
    assert_eq!(o[0], (1.0, 1.0));
}

/// C19.
#[test]
fn signal_chain_c19_master_and_mic_sum() {
    let mut e = engine(48000);
    let b = Buses { dry: (1.0, -0.5), ..Buses::default() };
    let (l, r) = e.mix(&b, 0.0, 0.5, 0.5);
    near(l, 1.0);
    near(r, 0.086063);
    e.apply(AudioCmd::SetDry(25.0));
    let (l, r) = e.mix(&b, 0.0, 0.5, 0.5);
    near(l, 0.875);
    near(r, 0.189547);
}

/// C20.
#[test]
fn signal_chain_c20_dry_route() {
    for (route, want) in [(NamRoute::Left, 0.8f32), (NamRoute::Right, 0.2), (NamRoute::Stereo, 0.5)] {
        let mut e = with_input(48000, 0.8, 0.2, 10);
        e.apply(AudioCmd::SetNamInput(route));
        e.apply(AudioCmd::SetDry(100.0));
        let o = stereo(&mut e, 2);
        near(o[0].0, want);
        near(o[0].1, want);
    }
}

/// C21.
#[test]
fn signal_chain_c21_vcf_all() {
    for vol_mic in [1.0f32, 0.3] {
        let mut e = engine(48000);
        let (mut p, c) = input_queue();
        e.set_input(InputSource::Queue(c));
        let ch = VcfChange {
            enabled: Some(true),
            target: Some(Bus::All),
            cutoff: Some(ValueChange::Set(1200.0)),
            resonance: Some(ValueChange::Set(0.35)),
            drive: Some(ValueChange::Set(1.5)),
            wave: None,
        };
        e.apply(AudioCmd::SetVcf(ch));
        e.apply(AudioCmd::SetBusVol(Bus::Mic, vol_mic));
        let mut o = Vec::new();
        for _ in 0..49 {
            for _ in 0..1000 {
                p.push(InputFrame { l: 0.5, r: 0.5, t_ns: 0 });
            }
            o.extend(stereo(&mut e, 1000));
        }
        near(o[0].0, 0.000258);
        near(o[1].0, 0.001138);
        near(o[2].0, 0.003008);
        near(o[48000].0, 0.320325);
        assert_eq!(o[48000].0, o[48000].1);
    }
}

/// C22.
#[test]
fn signal_chain_c22_vcf_mic() {
    let mut e = with_input(48000, 0.5, 0.5, 10);
    e.apply(AudioCmd::SetVcf(vcf(Bus::Mic, true)));
    let o = stereo(&mut e, 3);
    near(o[0].0, 0.000297);
    near(o[1].0, 0.001308);
    near(o[2].0, 0.003454);
}

/// C23.
#[test]
fn signal_chain_c23_flanger_through_soft_clip() {
    let mut e = engine(48000);
    let mut s = FxSettings::default();
    s.enabled[Effect::Flanger as usize] = true;
    e.apply(AudioCmd::SetFxSettings(s));
    let mut out = Vec::new();
    for i in 0..200 {
        let d = if i == 0 { 1.0 } else { 0.0 };
        out.push(e.mix(&Buses { dry: (d, d), ..Buses::default() }, 0.0, 0.0, 0.0));
    }
    near(out[0].0, 0.527179);
    near(out[134].0, 0.062757);
    near(out[135].0, 0.233796);
}

/// C24.
#[test]
fn signal_chain_c24_bus_volume() {
    let mut a = engine(48000);
    let mut b = engine(48000);
    for e in [&mut a, &mut b] {
        e.apply(AudioCmd::SetVcf(VcfChange { cutoff: Some(ValueChange::Set(500.0)), ..vcf(Bus::Bass, true) }));
        e.apply(AudioCmd::SetBusVol(Bus::Bass, 0.0));
    }
    for i in 0..500 {
        let x = if i % 7 == 0 { 1.0 } else { 0.3 };
        let one = a.mix(&Buses { bus: [(x, x), (0.0, 0.0), (0.0, 0.0)], ..Buses::default() }, 0.0, 0.0, 0.0);
        let zero = b.mix(&Buses::default(), 0.0, 0.0, 0.0);
        assert_eq!(one, zero);
    }
    // with the bass VCF off the sub-bass voices go to dry, unscaled by vol bass
    let rows = rows_of(&["P|1|1|d bayati 4"]);
    let mut c = engine(48000);
    add_rows(&mut c, &rows);
    c.apply(AudioCmd::SetBusVol(Bus::Bass, 0.0));
    let mut d = engine(48000);
    add_rows(&mut d, &rows);
    assert_eq!(stereo(&mut c, 2000), stereo(&mut d, 2000));
}

/// C26.
#[test]
fn signal_chain_c26_quiet_frames() {
    let mut e = engine(48000);
    let o = stereo(&mut e, 256);
    assert!(o.iter().all(|&(l, r)| l == 0.0 && r == 0.0));
    assert!(e.filters().iter().all(|f| f.is_zero()));
    let mut e = with_input(48000, 0.0, 0.0, 300);
    let o = stereo(&mut e, 256);
    assert!(o.iter().all(|&(l, r)| l == 0.0 && r == 0.0));
    assert!(e.has_input_device(), "an input device makes the frame not quiet");
}

/// C27.
#[test]
fn signal_chain_c27_channel_mapping() {
    let mut one = [9.0f32; 1];
    map_frame(&mut one, 0.5, -0.1);
    near(one[0], 0.2);
    let mut four = [9.0f32; 4];
    map_frame(&mut four, 0.5, -0.1);
    assert_eq!(four, [0.5, -0.1, 0.0, 0.0]);
    // and through the engine: a 4-channel block from the C18 mic bus
    let mut e = with_input(48000, 0.5, 0.5, 10);
    let mut out = vec![9.0f32; 8];
    e.process(&mut out, 4, None);
    assert_eq!(out, vec![0.5, 0.5, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0]);
}

/// C7 (through the engine's bank): per-tick VCF steps.
#[test]
fn signal_chain_c7_vcf_ticks() {
    let mut bank = VcfBank::default();
    bank.apply(&VcfChange { cutoff: Some(ValueChange::Set(1200.0)), ..vcf(Bus::Bass, true) }).unwrap();
    bank.apply(&VcfChange { target: Some(Bus::Bass), cutoff: Some(ValueChange::Tick(100.0)), ..VcfChange::default() }).unwrap();
    for _ in 0..3 {
        bank.tick();
    }
    assert_eq!(bank.parts[Bus::Bass.index()].cutoff, 1500.0);
    bank.apply(&VcfChange { target: Some(Bus::Bass), cutoff: Some(ValueChange::Add(0.0)), ..VcfChange::default() }).unwrap();
    for _ in 0..3 {
        bank.tick();
    }
    assert_eq!(bank.parts[Bus::Bass.index()].cutoff, 1500.0);
    let mut bank = VcfBank::default();
    bank.apply(&VcfChange { cutoff: Some(ValueChange::Set(21950.0)), ..vcf(Bus::Bass, true) }).unwrap();
    bank.apply(&VcfChange { target: Some(Bus::Bass), cutoff: Some(ValueChange::Tick(100.0)), ..VcfChange::default() }).unwrap();
    bank.tick();
    assert_eq!(bank.parts[Bus::Bass.index()].cutoff, 22000.0);
    // a disabled setting's steps do not move it
    bank.apply(&vcf(Bus::Bass, false)).unwrap();
    bank.tick();
    assert_eq!(bank.parts[Bus::Bass.index()].cutoff, 22000.0);
}

/// C6 (the bank as the engine holds it): exclusivity and focus.
#[test]
fn signal_chain_c6_bank_exclusivity() {
    let mut e = engine(48000);
    e.apply(AudioCmd::SetVcf(VcfChange { cutoff: Some(ValueChange::Set(500.0)), ..vcf(Bus::Bass, true) }));
    e.apply(AudioCmd::SetVcf(VcfChange { cutoff: Some(ValueChange::Set(700.0)), ..vcf(Bus::Kanun, true) }));
    assert!(e.vcf().parts[Bus::Bass.index()].enabled && e.vcf().parts[Bus::Kanun.index()].enabled);
    assert_eq!(e.vcf().focus, Bus::Kanun);
    e.apply(AudioCmd::SetVcf(VcfChange { enabled: Some(false), ..VcfChange::default() }));
    e.apply(AudioCmd::SetVcf(VcfChange { enabled: Some(false), target: Some(Bus::All), ..VcfChange::default() }));
    assert!(e.vcf().parts.iter().all(|p| !p.enabled));
    e.apply(AudioCmd::SetVcf(VcfChange { cutoff: Some(ValueChange::Set(900.0)), ..vcf(Bus::All, true) }));
    e.apply(AudioCmd::SetVcf(VcfChange { cutoff: Some(ValueChange::Set(800.0)), ..vcf(Bus::Mic, true) }));
    assert!(e.vcf().parts.iter().enumerate().all(|(i, p)| p.enabled == (i == Bus::Mic.index())));
    e.apply(AudioCmd::SetVcf(VcfChange { resonance: Some(ValueChange::Set(0.5)), ..VcfChange::default() }));
    assert_eq!(e.vcf().parts[Bus::Mic.index()].resonance, 0.5);
}

/// C29.
#[test]
fn signal_chain_c29_cabinet_on_a_timeline_row() {
    let mut e = with_input(48000, 0.5, 0.5, 1000);
    let mut s = FxSettings::default();
    s.enabled[Effect::Cab as usize] = true;
    e.apply(AudioCmd::SetFxSettings(s));
    stereo(&mut e, 100);
    assert_eq!(e.fx().cabinet.model, maqam_core::settings::CabModel::Vintage);
    add_rows(&mut e, &rows_of(&["F|1|cab modern", "P|2|1|d bayati 4"]));
    let o = stereo(&mut e, 1);
    near(o[0].0, 0.323156);
    assert_eq!(e.fx().cabinet.model, maqam_core::settings::CabModel::Modern);
}

/// C36.
#[test]
fn signal_chain_c36_per_frame_quiet_decision() {
    for at in [0usize, 10, 63] {
        let mut lines: Vec<String> = (0..at).map(|i| format!("B|{}|120", 100 + i)).collect();
        lines.push("P|1|1|d bayati 4".to_string());
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        let mut e = engine(48000);
        add_rows(&mut e, &rows_of(&refs));
        let o = stereo(&mut e, 64);
        for (i, &(l, r)) in o.iter().enumerate().take(at) {
            assert!(l == 0.0 && r == 0.0, "frame {i} of event at {at}");
        }
        assert!(o[at].0 != 0.0 && o[at].1 != 0.0, "frame {at} sounds");
    }
}

/// C37 (engine side): the bench input sine.
#[test]
fn signal_chain_c37_bench_input() {
    let mut e = engine(48000);
    e.set_input(InputSource::Sine { n: 0 });
    let want = [0.000000f32, 0.005393, 0.010786, 0.016178];
    for w in want {
        let f = e.next_input().unwrap();
        near(f.l, w);
        assert_eq!(f.l, f.r);
    }
    for _ in 4..12000 {
        e.next_input();
    }
    near(e.next_input().unwrap().l, -0.298260);
}

/// synthesis.md 32: the default excitation.
#[test]
fn synthesis_t32_default_excitation() {
    let rows = rows_of(&["P|1|1|d bayati 4444"]);
    let mut e = engine(48000);
    add_rows(&mut e, &rows);
    e.apply(AudioCmd::SetSympathetics(true));
    stereo(&mut e, 4800);
    assert!(!e.sym().has_energy(), "only the mic partition is excited by default, and there is no input");
    assert!(e.pool().len() > 0);
    let mut e2 = engine(48000);
    add_rows(&mut e2, &rows);
    e2.apply(AudioCmd::SetSympathetics(true));
    e2.apply(AudioCmd::SetSympathetic(maqam_core::settings::SymChange { kanun: Some(1.0), ..Default::default() }));
    stereo(&mut e2, 4800);
    assert!(e2.sym().parts[crate::sym::KANUN].has_energy());
    assert!(!e2.sym().parts[crate::sym::BASS].has_energy());
}

/// The control rows V, F, L, D, Y and N apply at their frames.
#[test]
fn control_rows_apply_at_their_frames() {
    let rows = rows_of(&["L|1|vol 0.5", "D|2|dry 25", "F|3|reverb mix 0.3", "Y|4|sym on", "N|5|nam gain 3", "P|6|1|d bayati 4"]);
    let mut e = engine(48000);
    add_rows(&mut e, &rows);
    stereo(&mut e, 5);
    let (vol, _, dd) = e.volumes();
    assert_eq!(vol, 0.5);
    assert_eq!(dd, 0.25);
    assert!(e.fx_settings().is_on(Effect::Reverb));
    assert_eq!(e.fx_settings().get(FxParam::ReverbMix), 0.3);
    assert!(e.sym().master);
    assert_eq!(e.nam_state().2, 3.0);
}

/// synthesis.md 35 (engine part): the samples do not depend on the block size.
#[test]
fn synthesis_t35_block_size_independence() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches/default.mq")).unwrap();
    let run = |block: usize| -> Vec<f32> {
        let s = crate::hook::load_session_text("default.mq", &text, &maqam_core::eventlog::EventLog::disabled()).unwrap();
        let mut e = engine(16000);
        for c in s.audio {
            e.apply(c);
        }
        e.reseed();
        let total = 16000 * 6;
        let mut out = vec![0.0f32; total];
        for chunk in out.chunks_mut(block) {
            e.process_mono(chunk);
        }
        out
    };
    let a = run(64);
    let b = run(4096);
    let c = run(17);
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert!(a.iter().any(|v| *v != 0.0));
}

/// synthesis.md 36: the onset record of a session's first phrase.
#[test]
fn synthesis_t36_onset_record() {
    let (_, lines) = crate::render::render_text("MAQAM_SESSION_V3\nP|1|1|d bayati 4\n", 1, 48000).unwrap();
    let first: Vec<&String> = lines.iter().take_while(|l| l.starts_with("{\"frame\":\"0\"")).collect();
    let r = 293.6648f64;
    let want_kinds = ["kanun", "kanun", "bass", "bass", "bass", "bass", "bass", "bass", "crash", "kick", "kanun", "kanun", "kanun", "bass"];
    assert_eq!(first.len(), want_kinds.len(), "{first:?}");
    for (l, k) in first.iter().zip(want_kinds) {
        assert!(l.contains(&format!("\"voice\":\"{}\"", k)), "{l}");
        assert!(l.contains("\"bus\":\"dry\""), "{l}");
    }
    assert!(first[0].contains(&format!("\"freq_hz\":\"{:.6}\"", r)));
    assert!(first[1].contains(&format!("\"freq_hz\":\"{:.6}\"", r * 0.5)));
    assert!(first[8].contains("\"freq_hz\":\"400.000000\""));
    assert!(first[9].contains("\"freq_hz\":\"40.000000\""));
    assert!(lines.iter().any(|l| l.contains("\"voice\":\"snare\"") && l.contains("\"freq_hz\":\"0.000000\"")));
    // with a `vcf kanun 800` row before the phrase: same lines a frame later, kanun lines on bus kanun
    let (_, lines2) = crate::render::render_text("MAQAM_SESSION_V3\nV|2|vcf kanun 800\nP|1|1|d bayati 4\n", 1, 48000).unwrap();
    let first2: Vec<&String> = lines2.iter().take_while(|l| l.starts_with("{\"frame\":\"1\"")).collect();
    assert_eq!(first2.len(), first.len());
    for (a, b) in first.iter().zip(&first2) {
        let a2 = a.replace("{\"frame\":\"0\"", "{\"frame\":\"1\"");
        if a.contains("\"voice\":\"kanun\"") {
            assert_eq!(a2.replace("\"bus\":\"dry\"", "\"bus\":\"kanun\""), **b);
        } else {
            assert_eq!(a2, **b);
        }
    }
    let (_, again) = crate::render::render_text("MAQAM_SESSION_V3\nP|1|1|d bayati 4\n", 1, 48000).unwrap();
    assert_eq!(lines, again);
}

/// synthesis.md 36: with 1024 voices sounding, a new event writes no line.
#[test]
fn synthesis_t36_full_pool_writes_no_line() {
    let mut e = engine(48000);
    e.enable_onsets();
    for _ in 0..crate::voice::POOL_CAPACITY {
        e.pool.push(crate::voice::Voice::new(crate::voice::VoiceKind::Bass, 50.0, 100.0, 0.001, 0.0));
    }
    add_rows(&mut e, &rows_of(&["P|1|1|d bayati 4"]));
    stereo(&mut e, 64);
    let mut n = 0;
    e.drain_onsets(&mut |_| n += 1);
    assert_eq!(n, 0);
}

/// NAM commands publish their status; ResetSessionState returns the model.
#[test]
fn nam_status_and_reset() {
    struct Echo;
    impl maqam_core::audio::NamModel for Echo {
        fn process(&mut self, input: &[f32], output: &mut [f32]) {
            output.copy_from_slice(input);
        }
        fn reset(&mut self) {}
        fn expected_sample_rate(&self) -> Option<f64> {
            None
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    let mut e = with_input(48000, 0.25, 0.25, 100);
    let sh = e.shared().clone();
    assert_eq!(sh.nam_status(), 0);
    e.apply(AudioCmd::SetNamModel(Box::new(Echo)));
    assert_eq!((sh.nam_active(), sh.nam_status()), (true, 1));
    e.apply(AudioCmd::SetNamGain(4.0));
    let o = stereo(&mut e, 2);
    near(o[0].0, 1.0);
    e.apply(AudioCmd::SetNamEnabled(false));
    assert_eq!((sh.nam_active(), sh.nam_status()), (false, 5));
    let o = stereo(&mut e, 2);
    near(o[0].0, 0.25);
    e.apply(AudioCmd::ResetSessionState);
    assert_eq!((sh.nam_active(), sh.nam_status()), (false, 0));
    assert_eq!(e.nam_state(), (false, false, 1.0, NamRoute::Stereo));
}

/// Meters are published every 10 * sr frames; the latency probe is answered.
#[test]
fn meters_and_latency_probe() {
    let sr = 1000;
    let mut e = engine(sr);
    let (mut p, c) = input_queue();
    e.set_input(InputSource::Queue(c));
    let sh = e.shared().clone();
    e.apply(AudioCmd::NamLatencyProbe(NamRoute::Left));
    for _ in 0..(10 * sr as usize / 100) {
        for i in 0..100 {
            p.push(InputFrame { l: 0.5, r: -0.25, t_ns: 1_000_000 + i });
        }
        let mut out = vec![0.0f32; 200];
        e.process(&mut out, 2, Some(3_000_000));
    }
    assert_eq!(sh.meter_publications(), 1);
    let m = sh.meters();
    assert_eq!(m.input, [500000, 250000]);
    assert_eq!(m.nam, 125000, "live = (0.5 + -0.25) * 0.5, route both");
    assert!(m.latency_us[0] > 0);
    match sh.take_latency_answer() {
        Some(Ok(ms)) => assert!((ms - 2.0).abs() < 0.01, "{ms}"),
        other => panic!("{other:?}"),
    }
}
