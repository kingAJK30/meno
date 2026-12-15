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
        return Ok(out);
    }
    let mut known: Vec<ItemDraft> = existing.to_vec();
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
        let report = match generate(llm, &req, cfg) {
            Ok(r) => r,
            Err(e) if out.report.accepted.is_empty() => return Err(e),
            Err(_) => break,
        };
        known.extend(report.accepted.iter().cloned());
        out.notes
            .extend(std::iter::repeat_n(group.note, report.accepted.len()));
        out.report.accepted.extend(report.accepted);
        out.report.rejected.extend(report.rejected);
        out.report.malformed += report.malformed;
    }
    Ok(out)
}
