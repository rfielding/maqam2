//! The live input queue (`signal-chain.md` 5.3): a lock-free single-producer single-consumer ring
//! of 16384 frames with their capture times. The capture side pushes without blocking and drops
//! the frames that do not fit; the callback trims the backlog to `B = max(3 F, I + F)` frames at
//! the start of every block (`I` the last capture chunk's frame count) and takes one frame per
//! output frame.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

/// The queue's capacity in frames (Requirements markdown `bounds`).
pub const INPUT_CAPACITY: usize = 16384;

/// One captured frame: left, right and the capture time of its chunk (monotonic ns; 0 when the
/// platform gave none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InputFrame {
    pub l: f32,
    pub r: f32,
    pub t_ns: u64,
}

struct Ring {
    buf: Box<[UnsafeCell<InputFrame>]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    last_chunk: AtomicUsize,
    dropped: AtomicU64,
}

// SAFETY: the producer writes only slots outside [head, tail) and publishes them with a release
// store of `tail`; the consumer reads only slots inside [head, tail) after an acquire load.
unsafe impl Sync for Ring {}
unsafe impl Send for Ring {}

/// The capture side.
pub struct InputProducer {
    ring: Arc<Ring>,
}

/// The callback side.
pub struct InputConsumer {
    ring: Arc<Ring>,
}

/// A new queue of [`INPUT_CAPACITY`] frames.
pub fn input_queue() -> (InputProducer, InputConsumer) {
    input_queue_with(INPUT_CAPACITY)
}

/// A queue of another capacity (tests).
pub fn input_queue_with(cap: usize) -> (InputProducer, InputConsumer) {
    let buf: Box<[UnsafeCell<InputFrame>]> = (0..cap).map(|_| UnsafeCell::new(InputFrame::default())).collect();
    let ring = Arc::new(Ring {
        buf,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
        last_chunk: AtomicUsize::new(0),
        dropped: AtomicU64::new(0),
    });
    (InputProducer { ring: ring.clone() }, InputConsumer { ring })
}

impl InputProducer {
    /// Push one frame without blocking; `false` (the frame dropped) when the queue is full.
    #[inline]
    pub fn push(&mut self, f: InputFrame) -> bool {
        let r = &*self.ring;
        let tail = r.tail.load(Ordering::Relaxed);
        let head = r.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= r.buf.len() {
            r.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        // SAFETY: the slot is outside [head, tail): the consumer does not read it.
        unsafe { *r.buf[tail % r.buf.len()].get() = f };
        r.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    /// Push a capture chunk of interleaved samples with `channels` channels (left = channel 0,
    /// right = channel 1 or the left again for a mono device) and record its frame count `I`.
    /// Returns the frames dropped because the queue was full.
    pub fn push_chunk(&mut self, samples: &[f32], channels: usize, t_ns: u64) -> usize {
        let ch = channels.max(1);
        let frames = samples.len() / ch;
        let mut dropped = 0;
        for i in 0..frames {
            let l = samples[i * ch];
            let r = if ch >= 2 { samples[i * ch + 1] } else { l };
            if !self.push(InputFrame { l, r, t_ns }) {
                dropped += 1;
            }
        }
        self.ring.last_chunk.store(frames, Ordering::Relaxed);
        dropped
    }

    /// Record the frame count of the last capture chunk without pushing (tests).
    pub fn set_last_chunk(&self, frames: usize) {
        self.ring.last_chunk.store(frames, Ordering::Relaxed);
    }

    /// Frames dropped so far because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.load(Ordering::Relaxed)
    }
}

impl InputConsumer {
    /// Frames waiting.
    #[inline]
    pub fn len(&self) -> usize {
        let r = &*self.ring;
        r.tail.load(Ordering::Acquire).wrapping_sub(r.head.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The backlog bound `B = max(3 F, I + F)` for an output block of `f` frames.
    #[inline]
    pub fn bound(&self, f: usize) -> usize {
        (3 * f).max(self.ring.last_chunk.load(Ordering::Relaxed) + f)
    }

    /// 5.3: drop the oldest frames while more than `B` wait; returns how many were dropped.
    #[inline]
    pub fn trim(&mut self, f: usize) -> usize {
        let b = self.bound(f);
        let len = self.len();
        if len > b {
            let n = len - b;
            let r = &*self.ring;
            let head = r.head.load(Ordering::Relaxed);
            r.head.store(head.wrapping_add(n), Ordering::Release);
            n
        } else {
            0
        }
    }

    /// Take the oldest frame.
    #[inline]
    pub fn pop(&mut self) -> Option<InputFrame> {
        let r = &*self.ring;
        let head = r.head.load(Ordering::Relaxed);
        let tail = r.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: the slot is inside [head, tail): written and published by the producer.
        let f = unsafe { *r.buf[head % r.buf.len()].get() };
        r.head.store(head.wrapping_add(1), Ordering::Release);
        Some(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(p: &mut InputProducer, n: usize) {
        for i in 0..n {
            assert!(p.push(InputFrame { l: i as f32, r: 0.0, t_ns: 0 }));
        }
    }

    /// `signal-chain.md` C25.
    #[test]
    fn signal_chain_c25_backlog() {
        let (mut p, mut c) = input_queue();
        fill(&mut p, 1000);
        p.set_last_chunk(256);
        assert_eq!(c.bound(64), 320);
        assert_eq!(c.trim(64), 680);
        assert_eq!(c.len(), 320);
        assert_eq!(c.pop().unwrap().l, 680.0, "the oldest frames are dropped");
        let (mut p, mut c) = input_queue();
        fill(&mut p, 300);
        p.set_last_chunk(32);
        assert_eq!(c.bound(64), 192);
        assert_eq!(c.trim(64), 108);
        let (mut p, c) = input_queue();
        fill(&mut p, INPUT_CAPACITY);
        assert!(!p.push(InputFrame::default()), "the pushed frame is dropped, never waited for");
        assert_eq!(p.dropped(), 1);
        assert_eq!(c.len(), INPUT_CAPACITY);
    }

    #[test]
    fn chunks_mono_and_stereo() {
        let (mut p, mut c) = input_queue();
        p.push_chunk(&[0.1, 0.2, 0.3, 0.4], 2, 5);
        p.push_chunk(&[0.7, 0.8], 1, 6);
        assert_eq!(c.pop(), Some(InputFrame { l: 0.1, r: 0.2, t_ns: 5 }));
        assert_eq!(c.pop(), Some(InputFrame { l: 0.3, r: 0.4, t_ns: 5 }));
        assert_eq!(c.pop(), Some(InputFrame { l: 0.7, r: 0.7, t_ns: 6 }));
        assert_eq!(c.pop(), Some(InputFrame { l: 0.8, r: 0.8, t_ns: 6 }));
        assert_eq!(c.pop(), None);
        assert_eq!(c.bound(64), 192);
    }

    #[test]
    fn concurrent() {
        let (mut p, mut c) = input_queue_with(256);
        let h = std::thread::spawn(move || {
            let mut next = 0u64;
            while next < 100_000 {
                if let Some(f) = c.pop() {
                    assert_eq!(f.t_ns, next);
                    next += 1;
                }
            }
        });
        let mut i = 0u64;
        while i < 100_000 {
            if p.push(InputFrame { l: 0.0, r: 0.0, t_ns: i }) {
                i += 1;
            } else {
                p.ring.dropped.store(0, Ordering::Relaxed);
            }
        }
        h.join().unwrap();
    }
}
