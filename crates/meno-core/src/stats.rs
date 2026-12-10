//! Study statistics, computed from review history and memory state.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};

use crate::store::{DeckId, Result, Store};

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
}

impl DeckStats {
    pub fn accuracy(&self) -> Option<f64> {
        (self.reviews > 0).then(|| self.correct as f64 / self.reviews as f64)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub decks: Vec<DeckStats>,
    /// (tag, reviews, correct), most-reviewed first. Includes deck tags.
    pub by_tag: Vec<(String, usize, usize)>,
    /// Consecutive days with at least one review, ending today (or yesterday,
    /// if nothing has been reviewed yet today).
    pub streak_days: u32,
    pub reviewed_today: usize,
    /// Reviews per day for the last 14 days, oldest first; the last is today.
    pub last_14_days: Vec<usize>,
    /// Items coming due per day for the next 7 days; index 0 is "now or overdue, through today".
    pub forecast: Vec<usize>,
}

impl Store {
    /// `tz_offset_secs` is the local offset from UTC, so "today" matches the learner's day.
    pub fn stats(&self, now: DateTime<Utc>, tz_offset_secs: i32) -> Result<Stats> {
        let off = tz_offset_secs as i64;
        let today = (now.timestamp() + off).div_euclid(DAY);

        let mut decks = Vec::new();
        let mut deck_tags = std::collections::HashMap::new();
        for d in self.decks()? {
            let p = self.deck_progress(d.id, now)?;
            let mature: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM items i JOIN memory_state m ON m.item_id = i.id
                 WHERE i.deck_id = ?1 AND i.flagged = 0 AND m.stability >= 21",
                [d.id],
                |r| r.get(0),
            )?;
            let (reviews, correct): (i64, Option<i64>) = self.conn().query_row(
                "SELECT COUNT(*), SUM(r.correct) FROM reviews r JOIN items i ON i.id = r.item_id WHERE i.deck_id = ?1",
                [d.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            deck_tags.insert(d.id, d.tags.clone());
            decks.push(DeckStats {
                deck: d.id,
                name: d.name,
                total: p.total,
                new: p.new,
                due: p.due,
                mature: mature as usize,
                reviews: reviews as usize,
                correct: correct.unwrap_or(0) as usize,
            });
        }

        // Per-tag accuracy and the set of active days.
        let mut tag_counts: std::collections::HashMap<String, (usize, usize)> = Default::default();
        let mut days = BTreeSet::new();
        let mut per_day = [0usize; 14];
        {
            let mut stmt = self.conn().prepare(
                "SELECT r.reviewed_at, r.correct, i.tags, i.deck_id FROM reviews r JOIN items i ON i.id = r.item_id",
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
                let (at, correct, tags, deck) = row?;
                let day = (at + off).div_euclid(DAY);
                days.insert(day);
                let age = today - day;
                if (0..14).contains(&age) {
                    per_day[13 - age as usize] += 1;
                }
                let mut all: Vec<String> = serde_json::from_str(&tags)?;
                all.extend(deck_tags.get(&deck).cloned().unwrap_or_default());
                all.sort();
                all.dedup();
                for t in all {
                    let e = tag_counts.entry(t.to_lowercase()).or_default();
                    e.0 += 1;
                    e.1 += usize::from(correct);
                }
            }
        }
        let mut by_tag: Vec<(String, usize, usize)> = tag_counts
            .into_iter()
            .map(|(t, (n, c))| (t, n, c))
            .collect();
        by_tag.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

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
        let mut stmt = self.conn().prepare(
            "SELECT m.due FROM memory_state m JOIN items i ON i.id = m.item_id WHERE i.flagged = 0",
        )?;
        for due in stmt.query_map([], |r| r.get::<_, i64>(0))? {
            let ahead = (due? + off).div_euclid(DAY) - today;
            if ahead < 7 {
                forecast[ahead.max(0) as usize] += 1;
            }
        }

        Ok(Stats {
            decks,
            by_tag,
            streak_days: streak,
            reviewed_today: per_day[13],
            last_14_days: per_day.to_vec(),
            forecast,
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
            confidence: None,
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
    fn counts_accuracy_tags_and_today() {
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
        let bio = st.by_tag.iter().find(|t| t.0 == "bio").unwrap();
        assert_eq!((bio.1, bio.2), (3, 2), "deck tag counts every review");
        let x = st.by_tag.iter().find(|t| t.0 == "x").unwrap();
        assert_eq!((x.1, x.2), (2, 1), "item tag counts only that item");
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
}
