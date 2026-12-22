//! Bound queued SIP and diagnostic messages by memory. Under a SIP flood, drop
//! the least useful messages first and count them instead of growing memory.
use crate::model::SipLog;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    /// System diagnostics, REGISTER and other traffic outside calls.
    Diagnostic,
    /// A message with a Call-ID that is not a live call, such as a new INVITE.
    Call,
    /// A message for a call that is known to be live.
    LiveCall,
}

impl Priority {
    /// Admit a message only while the queue holds less than this many bytes.
    /// Higher priorities can still use the space that lower ones cannot.
    fn limit(self) -> usize {
        match self {
            Self::Diagnostic => 4 << 20,
            Self::Call => 16 << 20,
            Self::LiveCall => 32 << 20,
        }
    }
}

pub(crate) fn priority(log: &SipLog, live: impl FnOnce(&str) -> bool) -> Priority {
    match log.call_id.as_deref() {
        None => Priority::Diagnostic,
        Some(_) if log.method.as_deref() == Some("REGISTER") => Priority::Diagnostic,
        Some(id) if live(id) => Priority::LiveCall,
        Some(_) => Priority::Call,
    }
}

/// Approximate memory held by one queued message.
pub(crate) fn cost(log: &SipLog) -> usize {
    512 + log.raw.len() + log.summary.len()
}

#[derive(Default)]
pub(crate) struct Backlog {
    bytes: AtomicUsize,
    dropped: AtomicUsize,
}

impl Backlog {
    pub fn admit(&self, priority: Priority, cost: usize) -> bool {
        if self.bytes.fetch_add(cost, Ordering::AcqRel) + cost > priority.limit() {
            self.bytes.fetch_sub(cost, Ordering::AcqRel);
            self.dropped.fetch_add(1, Ordering::AcqRel);
            return false;
        }
        true
    }

    pub fn release(&self, cost: usize) {
        self.bytes.fetch_sub(cost, Ordering::AcqRel);
    }

    /// Count a message dropped after it was admitted.
    pub fn dropped(&self) {
        self.dropped.fetch_add(1, Ordering::AcqRel);
    }

    pub fn take_dropped(&self) -> usize {
        self.dropped.swap(0, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(call_id: Option<&str>, method: &str, bytes: usize) -> SipLog {
        SipLog {
            id: String::new(),
            time: String::new(),
            direction: "inbound".into(),
            level: "info".into(),
            summary: String::new(),
            raw: "x".repeat(bytes),
            call_id: call_id.map(str::to_owned),
            method: Some(method.into()),
            transport: None,
            capture: Default::default(),
            account: None,
        }
    }

    #[test]
    fn a_flood_of_new_calls_is_bounded_and_leaves_room_for_live_calls() {
        let backlog = Backlog::default();
        let flood = log(Some("scanner"), "INVITE", 1500);
        let mut admitted = 0;
        for _ in 0..100_000 {
            let priority = priority(&flood, |_| false);
            assert_eq!(priority, Priority::Call);
            if backlog.admit(priority, cost(&flood)) {
                admitted += 1;
            }
        }
        assert!(admitted * cost(&flood) <= Priority::Call.limit());
        assert_eq!(backlog.take_dropped(), 100_000 - admitted);
        assert_eq!(backlog.take_dropped(), 0);
        let diagnostic = log(None, "OPTIONS", 100);
        assert!(!backlog.admit(priority(&diagnostic, |_| true), cost(&diagnostic)));
        let register = log(Some("r"), "REGISTER", 100);
        assert_eq!(priority(&register, |_| true), Priority::Diagnostic);
        let live = log(Some("call"), "BYE", 1500);
        assert!(backlog.admit(priority(&live, |id| id == "call"), cost(&live)));
        for _ in 0..admitted {
            backlog.release(cost(&flood));
        }
        backlog.release(cost(&live));
        assert!(backlog.admit(Priority::Diagnostic, cost(&diagnostic)));
    }
}
