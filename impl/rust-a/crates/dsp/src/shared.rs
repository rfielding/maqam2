//! The values the audio thread publishes to the terminal (`signal-chain.md` 8), through relaxed
//! atomics, never a lock: input and NAM levels, latency, the NAM status, underruns, and the
//! answer to a NAM latency probe.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

/// NAM status codes published by the audio side (`signal-chain.md` 7): no model.
pub const NAM_STATUS_NONE: u32 = 0;
/// A model is loaded and enabled.
pub const NAM_STATUS_ON: u32 = 1;
/// A model is loaded and bypassed.
pub const NAM_STATUS_BYPASS: u32 = 5;

/// The answer to a `NamLatencyProbe`.
pub const LATENCY_INCOMPATIBLE: &str = "audio device timestamps use incompatible clocks";

/// Published values. Share one behind an `Arc` between the engine, the device and the UI.
#[derive(Debug, Default)]
pub struct EngineShared {
    input_level: [AtomicU32; 2],
    nam_level: AtomicU32,
    latency_us: [AtomicU32; 2],
    nam_active: AtomicBool,
    nam_status: AtomicU32,
    underruns: AtomicU64,
    probe_state: AtomicU8,
    probe_value: AtomicU64,
    meter_publications: AtomicU64,
}

/// One read of the meters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Meters {
    /// `floor(min(peak, 4) * 1e6)` of the input left and right.
    pub input: [u32; 2],
    /// The same for the NAM output level (post cabinet).
    pub nam: u32,
    /// Smoothed latency in microseconds, left and right; 0 = unknown.
    pub latency_us: [u32; 2],
}

impl EngineShared {
    pub fn new() -> Arc<EngineShared> {
        Arc::new(EngineShared::default())
    }

    pub fn meters(&self) -> Meters {
        Meters {
            input: [self.input_level[0].load(Ordering::Relaxed), self.input_level[1].load(Ordering::Relaxed)],
            nam: self.nam_level.load(Ordering::Relaxed),
            latency_us: [self.latency_us[0].load(Ordering::Relaxed), self.latency_us[1].load(Ordering::Relaxed)],
        }
    }

    /// How many times the meters were published (every `10 * sr` frames).
    pub fn meter_publications(&self) -> u64 {
        self.meter_publications.load(Ordering::Relaxed)
    }

    pub fn nam_active(&self) -> bool {
        self.nam_active.load(Ordering::Relaxed)
    }

    /// 0 no model, 1 enabled, 5 bypassed.
    pub fn nam_status(&self) -> u32 {
        self.nam_status.load(Ordering::Relaxed)
    }

    /// Underruns of the output device since startup (never reset).
    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    /// Count one underrun (`signal-chain.md` 6.3).
    pub fn count_underrun(&self) {
        self.underruns.fetch_add(1, Ordering::Relaxed);
    }

    /// The answer to the last latency probe, once: `Ok(ms)` or the error text.
    pub fn take_latency_answer(&self) -> Option<Result<f64, String>> {
        match self.probe_state.swap(0, Ordering::Acquire) {
            1 => Some(Ok(f64::from_bits(self.probe_value.load(Ordering::Relaxed)))),
            2 => Some(Err(LATENCY_INCOMPATIBLE.to_string())),
            _ => None,
        }
    }

    pub(crate) fn answer_latency(&self, ms: Option<f64>) {
        match ms {
            Some(v) => {
                self.probe_value.store(v.to_bits(), Ordering::Relaxed);
                self.probe_state.store(1, Ordering::Release);
            }
            None => self.probe_state.store(2, Ordering::Release),
        }
    }

    pub(crate) fn publish_meters(&self, peak_l: f32, peak_r: f32, peak_nam: f32, latency_ms: Option<f64>) {
        let raw = |p: f32| (p.min(4.0) * 1_000_000.0).floor() as u32;
        self.input_level[0].store(raw(peak_l), Ordering::Relaxed);
        self.input_level[1].store(raw(peak_r), Ordering::Relaxed);
        self.nam_level.store(raw(peak_nam), Ordering::Relaxed);
        if let Some(ms) = latency_ms {
            let us = (ms * 1000.0).round().max(1.0).min(u32::MAX as f64) as u32;
            self.latency_us[0].store(us, Ordering::Relaxed);
            self.latency_us[1].store(us, Ordering::Relaxed);
        }
        self.meter_publications.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn publish_nam(&self, active: bool, status: u32) {
        self.nam_active.store(active, Ordering::Relaxed);
        self.nam_status.store(status, Ordering::Relaxed);
    }
}
