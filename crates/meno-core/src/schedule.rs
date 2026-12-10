//! Spaced-repetition scheduling (FSRS), wrapped so the rest of the core never
//! touches the `rs-fsrs` types directly.

use chrono::{DateTime, Utc};
use rs_fsrs as fsrs;

/// How well an item was recalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rating {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl Rating {
    pub fn from_i64(n: i64) -> Option<Self> {
        match n {
            1 => Some(Self::Again),
            2 => Some(Self::Hard),
            3 => Some(Self::Good),
            4 => Some(Self::Easy),
            _ => None,
        }
    }

    fn to_fsrs(self) -> fsrs::Rating {
        match self {
            Self::Again => fsrs::Rating::Again,
            Self::Hard => fsrs::Rating::Hard,
            Self::Good => fsrs::Rating::Good,
            Self::Easy => fsrs::Rating::Easy,
        }
    }
}

/// Self-reported confidence given before the answer is revealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Low = 1,
    Medium = 2,
    High = 3,
}

impl Confidence {
    pub fn from_i64(n: i64) -> Option<Self> {
        match n {
            1 => Some(Self::Low),
            2 => Some(Self::Medium),
            3 => Some(Self::High),
            _ => None,
        }
    }
}

/// The rating a test attempt feeds to the scheduler.
///
/// Wrong is always `Again`. A correct answer given with low confidence counts
/// as `Hard` (it was a guess, so review it sooner) and with high confidence as
/// `Easy`.
pub fn rating_from_test(correct: bool, confidence: Option<Confidence>) -> Rating {
    match (correct, confidence) {
        (false, _) => Rating::Again,
        (true, Some(Confidence::Low)) => Rating::Hard,
        (true, Some(Confidence::High)) => Rating::Easy,
        (true, _) => Rating::Good,
    }
}

/// The FSRS state of one item.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryState {
    pub due: DateTime<Utc>,
    pub stability: f64,
    pub difficulty: f64,
    pub elapsed_days: i64,
    pub scheduled_days: i64,
    pub reps: i32,
    pub lapses: i32,
    /// 0 = new, 1 = learning, 2 = review, 3 = relearning.
    pub phase: i32,
    pub last_review: DateTime<Utc>,
}

impl MemoryState {
    fn to_card(&self) -> fsrs::Card {
        fsrs::Card {
            due: self.due,
            stability: self.stability,
            difficulty: self.difficulty,
            elapsed_days: self.elapsed_days,
            scheduled_days: self.scheduled_days,
            reps: self.reps,
            lapses: self.lapses,
            state: match self.phase {
                1 => fsrs::State::Learning,
                2 => fsrs::State::Review,
                3 => fsrs::State::Relearning,
                _ => fsrs::State::New,
            },
            last_review: self.last_review,
        }
    }

    fn from_card(c: &fsrs::Card) -> Self {
        Self {
            due: c.due,
            stability: c.stability,
            difficulty: c.difficulty,
            elapsed_days: c.elapsed_days,
            scheduled_days: c.scheduled_days,
            reps: c.reps,
            lapses: c.lapses,
            phase: c.state as i32,
            last_review: c.last_review,
        }
    }

    fn fresh(now: DateTime<Utc>) -> Self {
        Self::from_card(&fsrs::Card {
            due: now,
            last_review: now,
            ..Default::default()
        })
    }
}

pub struct Scheduler {
    fsrs: fsrs::FSRS,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new(0.9)
    }
}

impl Scheduler {
    /// `retention` is the target probability of recall at review time (0.7 to 0.99).
    pub fn new(retention: f64) -> Self {
        let params = fsrs::Parameters {
            request_retention: retention.clamp(0.7, 0.99),
            ..Default::default()
        };
        Self {
            fsrs: fsrs::FSRS::new(params),
        }
    }

    /// The state after reviewing an item. `prev` is `None` for a never-reviewed item.
    pub fn review(
        &self,
        prev: Option<&MemoryState>,
        rating: Rating,
        now: DateTime<Utc>,
    ) -> MemoryState {
        let card = prev
            .cloned()
            .unwrap_or_else(|| MemoryState::fresh(now))
            .to_card();
        let next = self.fsrs.next(card, now, rating.to_fsrs());
        MemoryState::from_card(&next.card)
    }
}

/// Round-robin merge of several lists, preserving order within each.
/// Used to interleave items from different decks (interleaving improves
/// discrimination between topics).
pub fn interleave<T>(groups: Vec<Vec<T>>) -> Vec<T> {
    let mut iters: Vec<_> = groups.into_iter().map(|g| g.into_iter()).collect();
    let mut out = Vec::new();
    loop {
        let before = out.len();
        for it in iters.iter_mut() {
            if let Some(x) = it.next() {
                out.push(x);
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn first_good_review_schedules_into_the_future() {
        let s = Scheduler::default();
        let now = Utc::now();
        let st = s.review(None, Rating::Good, now);
        assert_eq!(st.reps, 1);
        assert!(st.due > now);
        assert!(st.stability > 0.0);
    }

    #[test]
    fn again_after_good_is_sooner_than_good_after_good() {
        let s = Scheduler::default();
        let t0 = Utc::now();
        let a = s.review(None, Rating::Good, t0);
        let t1 = a.due;
        let again = s.review(Some(&a), Rating::Again, t1);
        let good = s.review(Some(&a), Rating::Good, t1);
        assert!(again.due < good.due);
        assert!(again.lapses >= a.lapses);
    }

    #[test]
    fn intervals_grow_with_successful_reviews() {
        let s = Scheduler::default();
        let mut now = Utc::now();
        let mut st = s.review(None, Rating::Good, now);
        let mut last = st.due - now;
        for _ in 0..4 {
            now = st.due;
            st = s.review(Some(&st), Rating::Good, now);
            let gap = st.due - now;
            assert!(gap >= last, "interval shrank: {gap} < {last}");
            last = gap;
        }
        assert!(last > Duration::days(5));
    }

    #[test]
    fn higher_retention_means_shorter_intervals() {
        let now = Utc::now();
        let warm = |r| {
            let s = Scheduler::new(r);
            let a = s.review(None, Rating::Good, now);
            let b = s.review(Some(&a), Rating::Good, a.due);
            b.due - a.due
        };
        assert!(warm(0.97) < warm(0.8));
    }

    #[test]
    fn test_ratings_use_confidence() {
        assert_eq!(
            rating_from_test(false, Some(Confidence::High)),
            Rating::Again
        );
        assert_eq!(rating_from_test(true, Some(Confidence::Low)), Rating::Hard);
        assert_eq!(rating_from_test(true, None), Rating::Good);
        assert_eq!(rating_from_test(true, Some(Confidence::High)), Rating::Easy);
    }

    #[test]
    fn interleave_round_robins() {
        assert_eq!(
            interleave(vec![vec![1, 2, 3], vec![10], vec![20, 21]]),
            vec![1, 10, 20, 2, 21, 3]
        );
        assert_eq!(interleave::<i32>(vec![]), Vec::<i32>::new());
    }
}
