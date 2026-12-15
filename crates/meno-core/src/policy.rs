//! What the learner's behaviour says about what to ask next.
//!
//! Every answer comes with *signals*: how long they took, how long they spent on
//! the feedback screen, whether they read why they were wrong or asked about it,
//! whether they gave up. This module turns those into numbers the selector
//! (`endless::Stream`) uses. It is pure; every threshold is a constant here so
//! tuning is one place, and the tests below read as the policy.

/// How one answer went, beyond right or wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Signals {
    /// Milliseconds from the question appearing to the answer being sent.
    pub answer_ms: Option<u64>,
    /// Milliseconds spent on the feedback screen before moving on.
    pub feedback_ms: Option<u64>,
    /// The explanation of a wrong answer was on screen and the learner stayed.
    pub viewed_why: bool,
    /// They asked a follow-up question about the explanation.
    pub followup: bool,
    /// They pressed "I don't know".
    pub gave_up: bool,
    /// They said the question itself was unclear.
    pub unclear: bool,
}

/// An answer quicker than this, if right, shows the fact is solid.
pub const FAST_MS: u64 = 6_000;
/// An answer slower than this, even if right, shows it was hard-won.
pub const SLOW_MS: u64 = 25_000;
/// Staying on the feedback screen this long means the learner was reading it.
pub const READ_MS: u64 = 6_000;
/// Leaving the feedback screen faster than this means it was not read.
pub const GLANCE_MS: u64 = 1_200;

/// How sure we are the learner knows it, from 0 (not at all) to 1 (solid).
pub fn confidence(correct: bool, s: &Signals) -> f64 {
    if s.unclear {
        return 0.5;
    }
    if !correct {
        return if s.gave_up { 0.0 } else { 0.1 };
    }
    match s.answer_ms {
        Some(ms) if ms <= FAST_MS => 1.0,
        Some(ms) if ms >= SLOW_MS => 0.45,
        Some(_) => 0.8,
        None => 0.8,
    }
}

/// Whether an answer shows the question is known well enough to stop asking it.
pub fn is_solid(correct: bool, s: &Signals) -> bool {
    correct && confidence(true, s) >= 0.8
}

/// After how many answers a new, similar question should follow a miss (or a
/// right answer that was shaky). `base` is the usual gap.
pub fn variant_gap(base: usize, correct: bool, s: &Signals) -> Option<usize> {
    if s.unclear {
        return None; // the question's fault: it is reworded instead
    }
    let base = base.max(1);
    if correct {
        // A hard-won right answer is checked again, further out, with a variant.
        return match s.answer_ms {
            Some(ms) if ms >= SLOW_MS => Some(base * 2),
            _ => None,
        };
    }
    let mut gap = base;
    if s.gave_up {
        gap = gap.saturating_sub(1).max(1);
    }
    if s.viewed_why && s.feedback_ms.is_some_and(|ms| ms >= READ_MS) {
        // They read the explanation: the idea is fresh, test it soon.
        gap = gap.saturating_sub(1).max(1);
    }
    if s.followup {
        // They did not understand the explanation: come back to it sooner still.
        gap = 1.max(gap / 2);
    }
    if s.feedback_ms.is_some_and(|ms| ms < GLANCE_MS) && !s.gave_up {
        // Dismissed without reading: leave a longer gap, then come back.
        gap += 2;
    }
    Some(gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Signals {
        Signals::default()
    }

    #[test]
    fn fast_right_answers_are_solid_and_slow_ones_are_not() {
        let fast = Signals {
            answer_ms: Some(3_000),
            ..s()
        };
        let slow = Signals {
            answer_ms: Some(40_000),
            ..s()
        };
        assert!(is_solid(true, &fast));
        assert!(!is_solid(true, &slow));
        assert!(confidence(false, &s()) < confidence(true, &slow));
    }

    #[test]
    fn a_slow_right_answer_gets_a_checking_variant_later() {
        let slow = Signals {
            answer_ms: Some(40_000),
            ..s()
        };
        assert_eq!(variant_gap(4, true, &slow), Some(8));
        assert_eq!(variant_gap(4, true, &s()), None);
    }

    #[test]
    fn reading_the_explanation_or_asking_about_it_brings_a_variant_sooner() {
        let plain = variant_gap(4, false, &s()).unwrap();
        let read = Signals {
            viewed_why: true,
            feedback_ms: Some(9_000),
            ..s()
        };
        let asked = Signals {
            followup: true,
            ..read
        };
        let skipped = Signals {
            feedback_ms: Some(400),
            ..s()
        };
        assert!(variant_gap(4, false, &read).unwrap() < plain);
        assert!(variant_gap(4, false, &asked).unwrap() < variant_gap(4, false, &read).unwrap());
        assert!(variant_gap(4, false, &skipped).unwrap() > plain);
    }

    #[test]
    fn an_unclear_question_is_not_followed_by_a_variant() {
        let u = Signals {
            unclear: true,
            ..s()
        };
        assert_eq!(variant_gap(4, false, &u), None);
    }
}
