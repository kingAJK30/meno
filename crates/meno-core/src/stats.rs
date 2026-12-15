//! Study statistics, computed from review history and memory state.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};

use crate::config::QuestionType;
use crate::model::Kind;
use crate::store::{DeckId, ItemId, Result, Store};

const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq)]
pub struct DeckStats {
    pub deck: DeckId,
    pub name: String,
    pub total: usize,
    pub new: usize,
    pub due: usize,
    /// Items with a stability of three weeks or more.
    pub mature: usize,
    pub reviews: usize,
    pub correct: usize,
    /// How well each concept of the deck is known, weakest first (see `mastery`).
    pub concepts: Vec<crate::mastery::ConceptMastery>,
}

impl DeckStats {
    /// Mastery of the deck as a whole, 0 to 1; `None` when it has no concepts yet.
    pub fn mastery(&self) -> Option<f64> {
        (!self.concepts.is_empty()).then(|| crate::mastery::overall(&self.concepts))
    }

    pub fn accuracy(&self) -> Option<f64> {
        (self.reviews > 0).then(|| self.correct as f64 / self.reviews as f64)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub decks: Vec<DeckStats>,
    /// Consecutive days with at least one review, ending today (or yesterday,
    /// if nothing has been reviewed yet today).
    pub streak_days: u32,
    pub reviewed_today: usize,
    /// Reviews per day for the last 14 days, oldest first; the last is today.
    pub last_14_days: Vec<usize>,
    /// Items coming due per day for the next 7 days; index 0 is "now or overdue, through today".
    pub forecast: Vec<usize>,
    /// Accuracy by kind of question, in the order short, cloze, choice. A kind
    /// with no reviews is left out.
    pub by_type: Vec<TypeStats>,
    /// The questions missed most, worst first (at most 8).
    pub weak: Vec<WeakSpot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeStats {
    pub kind: QuestionType,
    pub reviews: usize,
    pub correct: usize,
}

impl TypeStats {
    pub fn accuracy(&self) -> f64 {
        self.correct as f64 / self.reviews.max(1) as f64
    }
}

/// A question the learner keeps getting wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeakSpot {
    pub item: ItemId,
    pub deck: String,
    pub prompt: String,
    pub reviews: usize,
    pub misses: usize,
}

impl Store {
    /// `tz_offset_secs` is the local offset from UTC, so "today" matches the learner's day.
    pub fn stats(&self, now: DateTime<Utc>, tz_offset_secs: i32) -> Result<Stats> {
        let off = tz_offset_secs as i64;
        let today = (now.timestamp() + off).div_euclid(DAY);

        let mut decks = Vec::new();
        for d in self.decks()? {
            let p = self.deck_progress(d.id, now)?;
            let mature: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM items i JOIN memory_state m ON m.item_id = i.id
                 WHERE i.deck_id = ?1 AND m.stability >= 21",
                [d.id],
                |r| r.get(0),
            )?;
            let (reviews, correct): (i64, Option<i64>) = self.conn().query_row(
                "SELECT COUNT(*), SUM(r.correct) FROM reviews r JOIN items i ON i.id = r.item_id WHERE i.deck_id = ?1",
                [d.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            decks.push(DeckStats {
                deck: d.id,
                name: d.name,
                total: p.total,
                new: p.new,
                due: p.due,
                mature: mature as usize,
                reviews: reviews as usize,
                correct: correct.unwrap_or(0) as usize,
                concepts: self.mastery(d.id, now)?,
            });
        }

        // The set of active days, reviews per day, accuracy by kind and misses by question.
        let mut days = BTreeSet::new();
        let mut per_day = [0usize; 14];
        let mut type_counts: std::collections::BTreeMap<QuestionType, (usize, usize)> =
            Default::default();
        let mut item_counts: std::collections::HashMap<ItemId, (usize, usize)> = Default::default();
        {
            let mut stmt = self.conn().prepare(
                "SELECT r.reviewed_at, r.correct, i.kind, i.id FROM reviews r JOIN items i ON i.id = r.item_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })?;
            for row in rows {
                let (at, correct, kind, item) = row?;
                if let Ok(kind) = serde_json::from_str::<Kind>(&kind) {
                    let e = type_counts.entry(QuestionType::of(&kind)).or_default();
                    e.0 += 1;
                    e.1 += usize::from(correct);
                }
                let e = item_counts.entry(item).or_default();
                e.0 += 1;
                e.1 += usize::from(!correct);
                let day = (at + off).div_euclid(DAY);
                days.insert(day);
                let age = today - day;
                if (0..14).contains(&age) {
                    per_day[13 - age as usize] += 1;
                }
            }
        }

        let mut streak = 0u32;
        let mut d = if days.contains(&today) {
            today
        } else {
            today - 1
        };
        while days.contains(&d) {
            streak += 1;
            d -= 1;
        }

        let mut forecast = vec![0usize; 7];
        let mut stmt = self
            .conn()
            .prepare("SELECT m.due FROM memory_state m JOIN items i ON i.id = m.item_id ")?;
        for due in stmt.query_map([], |r| r.get::<_, i64>(0))? {
            let ahead = (due? + off).div_euclid(DAY) - today;
            if ahead < 7 {
                forecast[ahead.max(0) as usize] += 1;
            }
        }

        let by_type = type_counts
            .into_iter()
            .map(|(kind, (reviews, correct))| TypeStats {
                kind,
                reviews,
                correct,
            })
            .collect();

        // Worst first: most misses, then the highest share of misses.
        let mut missed: Vec<(ItemId, usize, usize)> = item_counts
            .into_iter()
            .filter(|(_, (_, misses))| *misses > 0)
            .map(|(id, (reviews, misses))| (id, reviews, misses))
            .collect();
        missed.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then((b.2 * a.1).cmp(&(a.2 * b.1)))
                .then(a.0.cmp(&b.0))
        });
        let mut weak = Vec::new();
        for (id, reviews, misses) in missed.into_iter().take(8) {
            let Some(item) = self.item(id)? else { continue };
            let deck = self.deck(item.deck_id)?.map(|d| d.name).unwrap_or_default();
            weak.push(WeakSpot {
                item: id,
                deck,
                prompt: item.draft.display_prompt(),
                reviews,
                misses,
            });
        }

        Ok(Stats {
            decks,
            streak_days: streak,
            reviewed_today: per_day[13],
            last_14_days: per_day.to_vec(),
            forecast,
            by_type,
            weak,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::schedule::{Rating, Scheduler};
    use crate::study::{Mode, ReviewInput};
    use chrono::Duration;

    fn review(s: &mut Store, item: i64, rating: Rating, at: DateTime<Utc>) {
        let input = ReviewInput {
            item,
            session: None,
            mode: Mode::Flashcard,
            rating,
            correct: rating != Rating::Again,
            answer: None,
            signals: Default::default(),
        };
        s.record_review(&input, &Scheduler::default(), at).unwrap();
    }

    fn setup() -> (Store, Vec<i64>) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck(
                    "# Deck: A\nTags: bio\n\nQ: 1?\nA: 1\nTags: x\n\nQ: 2?\nA: 2\n\nQ: 3?\nA: 3\n",
                )
                .unwrap(),
            )
            .unwrap();
        let ids = s.items(d).unwrap().iter().map(|i| i.id).collect();
        (s, ids)
    }

    #[test]
    fn empty_store_is_all_zeroes() {
        let s = Store::open_in_memory().unwrap();
        let st = s.stats(Utc::now(), 0).unwrap();
        assert_eq!((st.streak_days, st.reviewed_today), (0, 0));
        assert_eq!(st.last_14_days, vec![0; 14]);
        assert_eq!(st.forecast, vec![0; 7]);
    }

    #[test]
    fn counts_accuracy_and_today() {
        let (mut s, ids) = setup();
        let now = Utc::now();
        review(&mut s, ids[0], Rating::Good, now);
        review(&mut s, ids[0], Rating::Again, now);
        review(&mut s, ids[1], Rating::Good, now);
        let st = s.stats(now, 0).unwrap();
        assert_eq!(st.reviewed_today, 3);
        assert_eq!(st.decks[0].reviews, 3);
        assert_eq!(st.decks[0].correct, 2);
        assert!((st.decks[0].accuracy().unwrap() - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(st.decks[0].new, 1);
    }

    #[test]
    fn streak_counts_consecutive_days_and_survives_an_unstudied_today() {
        let (mut s, ids) = setup();
        let now = Utc::now();
        for back in [1, 2, 3, 5] {
            review(&mut s, ids[0], Rating::Good, now - Duration::days(back));
        }
        // Nothing today, but yesterday and the two days before it were studied.
        assert_eq!(s.stats(now, 0).unwrap().streak_days, 3);
        review(&mut s, ids[1], Rating::Good, now);
        assert_eq!(s.stats(now, 0).unwrap().streak_days, 4);
        let st = s.stats(now, 0).unwrap();
        assert_eq!(st.last_14_days[13], 1);
        assert_eq!(st.last_14_days[12], 1);
        assert_eq!(st.last_14_days[11], 1);
        assert_eq!(st.last_14_days[10], 1);
        assert_eq!(st.last_14_days[9], 0, "four days ago was skipped");
        assert_eq!(st.last_14_days[8], 1);
    }

    #[test]
    fn timezone_offset_moves_the_day_boundary() {
        let (mut s, ids) = setup();
        // 23:30 UTC; in UTC+2 that is already the next day.
        let at = DateTime::parse_from_rfc3339("2026-03-10T23:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        review(&mut s, ids[0], Rating::Good, at);
        let later = DateTime::parse_from_rfc3339("2026-03-11T00:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            s.stats(later, 0).unwrap().last_14_days[12],
            1,
            "yesterday in UTC"
        );
        assert_eq!(
            s.stats(later, 2 * 3600).unwrap().last_14_days[13],
            1,
            "today in UTC+2"
        );
    }

    #[test]
    fn forecast_buckets_by_day_and_overdue_counts_as_today() {
        let (mut s, ids) = setup();
        let now = Utc::now();
        review(&mut s, ids[0], Rating::Again, now - Duration::days(10)); // due long ago
        review(&mut s, ids[1], Rating::Easy, now); // due days from now
        let st = s.stats(now, 0).unwrap();
        assert_eq!(
            st.forecast.iter().sum::<usize>(),
            1,
            "the Easy item is due beyond the 7-day window: {:?}",
            st.forecast
        );
        assert_eq!(
            st.forecast[0], 1,
            "overdue item counts as due today: {:?}",
            st.forecast
        );
    }

    #[test]
    fn the_worst_questions_and_accuracy_by_type_are_reported() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck("# Deck: A\n\nQ: hard one?\nA: 1\n\nC: The {{sky}} is blue.\n\nQ: easy?\nA: 3\n")
                    .unwrap(),
            )
            .unwrap();
        let ids: Vec<i64> = s.items(d).unwrap().iter().map(|i| i.id).collect();
        let now = Utc::now();
        for _ in 0..3 {
            review(&mut s, ids[0], Rating::Again, now);
        }
        review(&mut s, ids[0], Rating::Good, now);
        review(&mut s, ids[1], Rating::Again, now);
        review(&mut s, ids[2], Rating::Good, now);
        let st = s.stats(now, 0).unwrap();
        let weak: Vec<(&str, usize, usize)> = st
            .weak
            .iter()
            .map(|w| (w.prompt.as_str(), w.reviews, w.misses))
            .collect();
        assert_eq!(
            weak,
            [("hard one?", 4, 3), ("The […] is blue.", 1, 1)],
            "the question never missed is not a weak spot"
        );
        let by: Vec<(QuestionType, usize, usize)> = st
            .by_type
            .iter()
            .map(|t| (t.kind, t.reviews, t.correct))
            .collect();
        assert_eq!(
            by,
            [(QuestionType::Short, 5, 2), (QuestionType::Cloze, 1, 0)]
        );
        s.delete_item(ids[0]).unwrap();
        assert_eq!(
            s.stats(now, 0).unwrap().weak.len(),
            1,
            "a deleted question is no longer worth practising"
        );
    }
}
