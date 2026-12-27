//! Adaptive schedule for public HTTPS and OAuth protection checks.
use std::time::{Duration, Instant};

pub(super) const HEALTHY_INTERVAL: Duration = Duration::from_secs(60);
pub(super) const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const MAX_AGE: Duration = Duration::from_secs(90);
const MAX_FAILURES: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase { Connecting, Healthy, Degraded, Stopped }
impl Phase {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Connecting => "connecting", Self::Healthy => "healthy",
            Self::Degraded => "degraded", Self::Stopped => "stopped",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome { Healthy, Retry, Unsafe }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transition { Ready, Restored, Lost, InitialFailure, Stopped, Unchanged }

pub(super) struct Health {
    pub(super) phase: Phase,
    pub(super) checking: bool,
    pub(super) queued: bool,
    pub(super) checked: Option<Instant>,
    pub(super) next: Instant,
    failures: u32,
    ever_ready: bool,
}
impl Health {
    pub(super) fn new(now: Instant) -> Self {
        Self { phase: Phase::Connecting, checking: false, queued: false, checked: None,
            next: now, failures: 0, ever_ready: false }
    }
    pub(super) fn fresh(&self, now: Instant) -> bool {
        self.phase == Phase::Healthy && self.checked.is_some_and(|t| now.saturating_duration_since(t) < MAX_AGE)
    }
    pub(super) fn begin(&mut self, now: Instant) -> bool {
        if self.phase == Phase::Stopped || self.checking || now < self.next { return false; }
        self.checking = true;
        self.queued = false;
        true
    }
    pub(super) fn request(&mut self, now: Instant) -> bool {
        if self.phase == Phase::Stopped || self.checking || self.queued { return false; }
        self.queued = true;
        self.next = now;
        true
    }
    pub(super) fn stop(&mut self) {
        self.phase = Phase::Stopped;
        self.checking = false;
        self.queued = false;
    }
    pub(super) fn finish(&mut self, now: Instant, outcome: Outcome) -> Transition {
        let old = self.phase;
        if old == Phase::Stopped { return Transition::Unchanged; }
        self.checking = false;
        self.queued = false;
        self.checked = Some(now);
        match outcome {
            Outcome::Healthy => {
                self.failures = 0;
                self.phase = Phase::Healthy;
                self.next = now + HEALTHY_INTERVAL;
                let t = if !self.ever_ready { Transition::Ready }
                    else if old != Phase::Healthy { Transition::Restored }
                    else { Transition::Unchanged };
                self.ever_ready = true;
                t
            }
            Outcome::Retry | Outcome::Unsafe => {
                self.failures = self.failures.saturating_add(1);
                if outcome == Outcome::Unsafe || self.failures >= MAX_FAILURES {
                    self.stop();
                    return Transition::Stopped;
                }
                self.phase = Phase::Degraded;
                self.next = now + RETRY_INTERVAL;
                match old {
                    Phase::Healthy => Transition::Lost,
                    Phase::Connecting => Transition::InitialFailure,
                    _ => Transition::Unchanged,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_manual_and_freshness() {
        let t=Instant::now();
        let mut h=Health::new(t);
        assert!(h.begin(t));
        assert!(!h.begin(t) && !h.request(t));
        assert_eq!(h.finish(t,Outcome::Healthy),Transition::Ready);
        assert!(h.fresh(t+Duration::from_secs(60)));
        assert!(!h.fresh(t+Duration::from_secs(90)));
        assert!(!h.begin(t+Duration::from_secs(59)));
        assert!(h.begin(t+Duration::from_secs(60)));
        assert_eq!(h.finish(t+Duration::from_secs(61),Outcome::Healthy),Transition::Unchanged);
        assert!(h.request(t+Duration::from_secs(62)));
        assert!(!h.request(t+Duration::from_secs(62)));
        assert!(h.begin(t+Duration::from_secs(62)));
        assert_eq!(h.finish(t+Duration::from_secs(63),Outcome::Healthy),Transition::Unchanged);
        assert_eq!(h.next,t+Duration::from_secs(123));
    }
    #[test]
    fn retry_restore_unsafe() {
        let t=Instant::now();
        let mut h=Health::new(t);
        assert!(h.begin(t));
        assert_eq!(h.finish(t,Outcome::Healthy),Transition::Ready);
        let fail=t+HEALTHY_INTERVAL;
        assert!(h.begin(fail));
        assert_eq!(h.finish(fail,Outcome::Retry),Transition::Lost);
        assert!(!h.fresh(fail) && !h.begin(fail+Duration::from_secs(4)));
        assert!(h.begin(fail+RETRY_INTERVAL));
        assert_eq!(h.finish(fail+RETRY_INTERVAL,Outcome::Retry),Transition::Unchanged);
        assert!(h.begin(fail+RETRY_INTERVAL*2));
        assert_eq!(h.finish(fail+RETRY_INTERVAL*2,Outcome::Healthy),Transition::Restored);
        assert_eq!(h.failures,0);
        assert!(h.request(fail+RETRY_INTERVAL*2));
        assert!(h.begin(fail+RETRY_INTERVAL*2));
        assert_eq!(h.finish(fail+RETRY_INTERVAL*2,Outcome::Unsafe),Transition::Stopped);
        assert!(!h.request(fail) && !h.begin(fail) && !h.fresh(fail));
    }
    #[test]
    fn bounded_retries_and_stop() {
        let t=Instant::now();
        let mut h=Health::new(t);
        for i in 0..6 {
            let n=t+RETRY_INTERVAL*i;
            assert!(h.begin(n));
            let want=if i==0 {Transition::InitialFailure} else if i==5 {Transition::Stopped} else {Transition::Unchanged};
            assert_eq!(h.finish(n,Outcome::Retry),want);
        }
        assert_eq!(h.phase,Phase::Stopped);
        assert!(!h.begin(t+Duration::from_secs(100)));
        let mut h=Health::new(t);
        h.stop();
        assert!(!h.request(t) && !h.begin(t));
    }
}
