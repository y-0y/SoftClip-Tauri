//! Shared between the listener and the worker. A queued job cannot become
//! eligible again after a quick pause/resume, lock/unlock or storage change.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};

#[derive(Default)]
pub(super) struct Gate {
    unlocked: AtomicBool,
    recording: AtomicBool,
    candidate: AtomicU32,
    written: AtomicU32,
    pending: AtomicU32,
}

impl Gate {
    pub fn locked(&self) -> bool {
        !self.unlocked.load(SeqCst)
    }
    pub fn set_locked(&self, locked: bool) {
        self.candidate.store(0, SeqCst);
        self.pending.store(0, SeqCst);
        self.unlocked.store(!locked, SeqCst)
    }
    pub fn set_recording(&self, on: bool) {
        self.candidate.store(0, SeqCst);
        self.recording.store(on, SeqCst)
    }

    // Only the listener may nominate an *observed change*, never current contents.
    pub fn observe(&self, seq: u32) -> bool {
        if seq == 0
            || self.locked()
            || !self.recording.load(SeqCst)
            || self.written.load(SeqCst) == seq
        {
            return false;
        }
        self.candidate.store(seq, SeqCst);
        true
    }
    pub fn accepts(&self, seq: u32) -> bool {
        seq != 0
            && self.candidate.load(SeqCst) == seq
            && !self.locked()
            && self.recording.load(SeqCst)
    }

    pub fn wrote(&self, seq: u32) {
        self.written.store(seq, SeqCst);
        self.pending.store(seq, SeqCst);
    }
    pub fn owns(&self, seq: u32) -> bool {
        seq != 0 && !self.locked() && self.written.load(SeqCst) == seq
    }
    pub fn take_paste(&self, seq: u32) -> bool {
        self.owns(seq)
            && self
                .pending
                .compare_exchange(seq, 0, SeqCst, SeqCst)
                .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_copy_required_after_consent_resume_and_unlock() {
        let g = Gate::default();
        g.set_locked(false);
        assert!(!g.observe(1));
        g.set_recording(true);
        assert!(!g.accepts(1));
        assert!(g.observe(2) && g.accepts(2));
        g.set_recording(false);
        assert!(!g.observe(3));
        g.set_recording(true);
        assert!(!g.accepts(2) && !g.accepts(3));
        assert!(g.observe(4));
        g.set_locked(true);
        assert!(!g.observe(5));
        g.set_locked(false);
        assert!(!g.accepts(4) && !g.accepts(5));
        assert!(g.observe(6) && g.observe(7));
        assert!(!g.accepts(6) && g.accepts(7));
    }

    #[test]
    fn own_write_is_never_captured_or_pasted_twice() {
        let g = Gate::default();
        g.set_locked(false);
        g.set_recording(true);
        assert!(!g.observe(0) && !g.take_paste(0));
        g.wrote(13);
        assert!(!g.observe(13) && !g.take_paste(12));
        assert!(g.take_paste(13));
        assert!(!g.take_paste(13) && !g.observe(13));
        g.wrote(14);
        g.set_locked(true);
        g.set_locked(false);
        assert!(!g.take_paste(14));
    }
}
