//! Sending audio commands (`timeline.md` 5.7): a lock-free bounded single-producer /
//! single-consumer ring of 512 commands App→Audio, a second ring Audio→App that returns retired
//! items to be freed on the App side, and the App's ordered pending queue for when the command
//! ring is full. The App never blocks; nothing is dropped, merged or reordered. The receive
//! side (the callback) never allocates, frees, locks or blocks.

use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::audio::{AudioCmd, Retired};
use crate::timeline::MAX_ROWS;

/// The App→Audio channel bound (Requirements markdown "bounds").
pub const COMMAND_CAPACITY: usize = 512;
/// The pending queue is allocated for the largest burst of one part.
pub const PENDING_CAPACITY: usize = MAX_ROWS + 64;
/// The retire ring holds everything the audio side can hold at once, twice over.
pub const RETIRE_CAPACITY: usize = 2 * (MAX_ROWS + COMMAND_CAPACITY);

struct Ring<T> {
    buf: Box<[UnsafeCell<MaybeUninit<T>>]>,
    cap: usize,
    /// Next slot to read (consumer-owned).
    head: AtomicUsize,
    /// Next slot to write (producer-owned).
    tail: AtomicUsize,
}

// SAFETY: one producer writes slots in [head+len, ...) and one consumer reads slots in
// [head, tail); the acquire/release pairs on head and tail order the slot accesses.
unsafe impl<T: Send> Sync for Ring<T> {}
unsafe impl<T: Send> Send for Ring<T> {}

impl<T> Drop for Ring<T> {
    fn drop(&mut self) {
        let mut h = *self.head.get_mut();
        let t = *self.tail.get_mut();
        while h != t {
            // SAFETY: slots in [head, tail) are initialized and exclusively ours now.
            unsafe { (*self.buf[h % self.cap].get()).assume_init_drop() };
            h = h.wrapping_add(1);
        }
    }
}

/// The producing end of an SPSC ring.
pub struct Producer<T> {
    ring: Arc<Ring<T>>,
}

/// The consuming end of an SPSC ring.
pub struct Consumer<T> {
    ring: Arc<Ring<T>>,
}

/// A bounded lock-free SPSC ring with `cap` slots, all allocated here.
pub fn ring<T: Send>(cap: usize) -> (Producer<T>, Consumer<T>) {
    assert!(cap > 0);
    let buf: Box<[UnsafeCell<MaybeUninit<T>>]> = (0..cap).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect();
    let ring = Arc::new(Ring { buf, cap, head: AtomicUsize::new(0), tail: AtomicUsize::new(0) });
    (Producer { ring: ring.clone() }, Consumer { ring })
}

impl<T> Producer<T> {
    /// Non-blocking push; gives the value back when the ring is full.
    pub fn push(&mut self, v: T) -> Result<(), T> {
        let r = &*self.ring;
        let tail = r.tail.load(Ordering::Relaxed);
        let head = r.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= r.cap {
            return Err(v);
        }
        // SAFETY: the slot is outside [head, tail), so the consumer does not touch it.
        unsafe { (*r.buf[tail % r.cap].get()).write(v) };
        r.tail.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// Free slots right now.
    pub fn free(&self) -> usize {
        let r = &*self.ring;
        r.cap - r.tail.load(Ordering::Relaxed).wrapping_sub(r.head.load(Ordering::Acquire))
    }
}

impl<T> Consumer<T> {
    /// Non-blocking pop.
    pub fn pop(&mut self) -> Option<T> {
        let r = &*self.ring;
        let head = r.head.load(Ordering::Relaxed);
        let tail = r.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: the slot is in [head, tail): written and published by the producer.
        let v = unsafe { (*r.buf[head % r.cap].get()).assume_init_read() };
        r.head.store(head.wrapping_add(1), Ordering::Release);
        Some(v)
    }

    /// Items waiting.
    pub fn len(&self) -> usize {
        let r = &*self.ring;
        r.tail.load(Ordering::Acquire).wrapping_sub(r.head.load(Ordering::Relaxed))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The App side of the audio command channel.
pub struct AudioSender {
    tx: Option<Producer<AudioCmd>>,
    retired: Option<Consumer<Retired>>,
    pending: VecDeque<AudioCmd>,
    models_returned: u64,
}

/// The callback side of the audio command channel.
pub struct AudioReceiver {
    rx: Consumer<AudioCmd>,
    retire_tx: Producer<Retired>,
    leaked: usize,
}

/// Create the channel pair (512 commands; retire ring of [`RETIRE_CAPACITY`]).
pub fn audio_channel() -> (AudioSender, AudioReceiver) {
    audio_channel_with(COMMAND_CAPACITY)
}

/// Create the channel pair with another command capacity (tests).
pub fn audio_channel_with(capacity: usize) -> (AudioSender, AudioReceiver) {
    let (tx, rx) = ring::<AudioCmd>(capacity);
    let (rtx, rrx) = ring::<Retired>(RETIRE_CAPACITY);
    (
        AudioSender { tx: Some(tx), retired: Some(rrx), pending: VecDeque::with_capacity(PENDING_CAPACITY), models_returned: 0 },
        AudioReceiver { rx, retire_tx: rtx, leaked: 0 },
    )
}

impl AudioSender {
    /// A sender with no audio device: commands are discarded (`timeline.md` 5.7 item 8).
    pub fn disconnected() -> AudioSender {
        AudioSender { tx: None, retired: None, pending: VecDeque::new(), models_returned: 0 }
    }

    /// Hand a command over without blocking: into the ring when nothing is pending and there
    /// is room, else to the back of the pending queue.
    pub fn send(&mut self, cmd: AudioCmd) {
        let Some(tx) = self.tx.as_mut() else {
            return;
        };
        if !self.pending.is_empty() {
            self.pending.push_back(cmd);
            return;
        }
        if let Err(cmd) = tx.push(cmd) {
            self.pending.push_back(cmd);
        }
    }

    /// Move pending commands into the ring in order until it is full, and free the items the
    /// callback retired. Call at every App tick and after each part.
    pub fn flush(&mut self) {
        if let Some(tx) = self.tx.as_mut() {
            while let Some(cmd) = self.pending.pop_front() {
                if let Err(cmd) = tx.push(cmd) {
                    self.pending.push_front(cmd);
                    break;
                }
            }
        }
        if let Some(r) = self.retired.as_mut() {
            while let Some(item) = r.pop() {
                if matches!(item, Retired::Model(_) | Retired::Cmd(AudioCmd::SetNamModel(_))) {
                    self.models_returned += 1;
                }
                drop(item);
            }
        }
    }

    /// Commands waiting in the pending queue.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// NAM models the callback has handed back so far (`nam.md` 7.1: the App does not send
    /// another model while a replaced one has not come back).
    pub fn models_returned(&self) -> u64 {
        self.models_returned
    }

    /// Whether commands reach an audio side at all.
    pub fn is_connected(&self) -> bool {
        self.tx.is_some()
    }
}

/// Where the audio side puts what it no longer holds.
pub trait RetireSink {
    fn retire(&mut self, item: Retired);
}

impl AudioReceiver {
    /// Non-blocking receive (the callback takes every waiting command at a block's start).
    #[inline]
    pub fn try_recv(&mut self) -> Option<AudioCmd> {
        self.rx.pop()
    }

    /// Items that could not be returned because the retire ring was full (leaked, never freed
    /// on the audio thread).
    pub fn leaked(&self) -> usize {
        self.leaked
    }
}

impl RetireSink for AudioReceiver {
    #[inline]
    fn retire(&mut self, item: Retired) {
        if let Err(item) = self.retire_tx.push(item) {
            std::mem::forget(item);
            self.leaked += 1;
        }
    }
}

/// A sink that frees at once: for offline rendering and tests, never the live callback.
pub struct DropRetired;

impl RetireSink for DropRetired {
    fn retire(&mut self, item: Retired) {
        drop(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_order_and_full() {
        let (mut p, mut c) = ring::<u32>(4);
        for i in 0..4 {
            p.push(i).unwrap();
        }
        assert_eq!(p.push(9), Err(9));
        assert_eq!(c.pop(), Some(0));
        p.push(4).unwrap();
        let got: Vec<u32> = std::iter::from_fn(|| c.pop()).collect();
        assert_eq!(got, vec![1, 2, 3, 4]);
    }

    #[test]
    fn timeline_t49_pending_keeps_order_without_blocking() {
        let (mut tx, mut rx) = audio_channel();
        // callback stopped: 1000 bpm commands issue 2000 audio commands
        for i in 0..2000u32 {
            tx.send(AudioCmd::SetBpm(i as f64));
        }
        assert_eq!(tx.pending(), 2000 - COMMAND_CAPACITY);
        let mut got = Vec::new();
        let mut ticks = 0;
        while got.len() < 2000 {
            while let Some(c) = rx.try_recv() {
                if let AudioCmd::SetBpm(v) = c {
                    got.push(v as u32);
                }
            }
            tx.flush();
            ticks += 1;
            assert!(ticks < 10);
        }
        assert_eq!(got, (0..2000).collect::<Vec<_>>());
    }

    #[test]
    fn concurrent_spsc() {
        let (mut p, mut c) = ring::<u64>(512);
        let h = std::thread::spawn(move || {
            let mut next = 0u64;
            while next < 200_000 {
                if let Some(v) = c.pop() {
                    assert_eq!(v, next);
                    next += 1;
                }
            }
        });
        let mut i = 0u64;
        while i < 200_000 {
            if p.push(i).is_ok() {
                i += 1;
            }
        }
        h.join().unwrap();
    }
}
