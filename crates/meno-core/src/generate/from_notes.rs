//! Writing a deck's questions from the learner's notes, a few chunks at a time.

use super::{generate, GenRequest, Report};
use crate::config::GenerationConfig;
use crate::llm::{Llm, LlmError};
use crate::model::ItemDraft;

/// A few chunks of the learner's notes that one model call is written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteGroup {
    pub chunks: Vec<String>,
    /// The note all the chunks came from, when there is exactly one.
    pub note: Option<crate::notes::NoteId>,
}

/// The result of writing questions from several groups of notes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grouped {
    pub report: Report,
    /// The source note of each accepted question, in the same order.
    pub notes: Vec<Option<crate::notes::NoteId>>,
    /// Groups that never produced an answer from the model (too slow, even
    /// after a retry with fewer questions).
    pub failed_groups: usize,
}

/// Write `count` questions, spreading them over the groups so that a large
/// set of notes is covered rather than one corner of it. With no groups this
/// is plain `generate`. A group that cannot reach the model ends the run, but
/// questions already accepted are kept.
pub fn generate_from_notes(
    llm: &dyn Llm,
    deck_name: &str,
    existing: &[ItemDraft],
    misses: &[ItemDraft],
    count: usize,
    groups: &[NoteGroup],
    cfg: &GenerationConfig,
) -> Result<Grouped, LlmError> {
    generate_from_notes_with(
        llm,
        deck_name,
        existing,
        misses,
        count,
        groups,
        cfg,
        &mut |_, _| {},
    )
}

/// Ask for a group's questions; when the model is too slow, ask again for half
/// as many, which is quicker to write.
fn group_with_retry(
    llm: &dyn Llm,
    req: &GenRequest,
    cfg: &GenerationConfig,
) -> Result<Report, LlmError> {
    match generate(llm, req, cfg) {
        Err(e) if e.is_timeout() && req.count > 1 => {
            let smaller = GenRequest {
                count: req.count.div_ceil(2),
                ..*req
            };
            generate(llm, &smaller, cfg)
        }
        other => other,
    }
}

/// Like [`generate_from_notes`], and calls `on_group` with each group's accepted
/// questions (and their notes) as soon as the group is done, so they can be
/// shown while the rest are still being written. A group that is too slow even
/// after a retry is skipped; two slow groups in a row end the run.
#[allow(clippy::too_many_arguments)]
pub fn generate_from_notes_with(
    llm: &dyn Llm,
    deck_name: &str,
    existing: &[ItemDraft],
    misses: &[ItemDraft],
    count: usize,
    groups: &[NoteGroup],
    cfg: &GenerationConfig,
    on_group: &mut dyn FnMut(&Report, &[Option<crate::notes::NoteId>]),
) -> Result<Grouped, LlmError> {
    let mut out = Grouped::default();
    if groups.is_empty() {
        let req = GenRequest {
            deck_name,
            existing,
            misses,
            count,
            notes: &[],
        };
        out.report = generate(llm, &req, cfg)?;
        out.notes = vec![None; out.report.accepted.len()];
        on_group(&out.report, &out.notes);
        return Ok(out);
    }
    let mut known: Vec<ItemDraft> = existing.to_vec();
    let mut slow_in_a_row = 0;
    let mut last_error = None;
    for (i, group) in groups.iter().enumerate() {
        let remaining = count.saturating_sub(out.report.accepted.len());
        if remaining == 0 {
            break;
        }
        let share = remaining.div_ceil(groups.len() - i);
        let req = GenRequest {
            deck_name,
            existing: &known,
            misses,
            count: share,
            notes: &group.chunks,
        };
        let report = match group_with_retry(llm, &req, cfg) {
            Ok(r) => r,
            Err(e) if e.is_timeout() && slow_in_a_row < 1 => {
                slow_in_a_row += 1;
                out.failed_groups += 1;
                last_error = Some(e);
                continue;
            }
            Err(e) => {
                out.failed_groups += 1;
                last_error = Some(e);
                break;
            }
        };
        slow_in_a_row = 0;
        known.extend(report.accepted.iter().cloned());
        let notes = vec![group.note; report.accepted.len()];
        on_group(&report, &notes);
        out.notes.extend(notes);
        out.report.accepted.extend(report.accepted);
        out.report.rejected.extend(report.rejected);
        out.report.malformed += report.malformed;
    }
    match last_error {
        Some(e) if out.report.accepted.is_empty() => Err(e),
        _ => Ok(out),
    }
}
