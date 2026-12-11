//! The summary after a study session.

use super::*;
use crate::app::{Results, RunKind};

pub(super) fn draw(f: &mut Frame, area: Rect, r: &Results) {
    let pct = (r.summary.correct * 100)
        .checked_div(r.summary.total)
        .unwrap_or(0);
    let mut lines = vec![Line::from("")];
    if r.improvement.is_none() {
        lines.push(Line::from(vec![
            Span::raw("  Score: "),
            Span::styled(
                format!("{}/{}  ({pct}%)", r.summary.correct, r.summary.total),
                bold().fg(if pct >= 70 {
                    Color::Green
                } else {
                    Color::Yellow
                }),
            ),
        ]));
        lines.push(Line::from(""));
    }
    if let Some(imp) = &r.improvement {
        lines.extend(improvement_lines(imp, r.generated_kept));
    }
    if r.kind == RunKind::Test && r.generating {
        lines
            .push(Line::from("  ⠿ Generating new questions from what you missed…").style(accent()));
        lines.push(Line::from(""));
    }
    if r.missed.is_empty() {
        lines.push(
            Line::from(if r.improvement.is_some() {
                "  Nothing left unsolved."
            } else {
                "  Nothing missed."
            })
            .style(Style::new().fg(Color::Green)),
        );
    } else {
        lines.push(
            Line::from(match r.kind {
                RunKind::Test => "  Missed:",
                RunKind::Endless => "  Still to work on:",
                RunKind::Cards => "  Marked 'Again':",
            })
            .style(bold()),
        );
        for m in &r.missed {
            lines.push(Line::from(format!(
                "   • {}",
                first_line(&prompt_text(&m.draft), 70)
            )));
            lines.push(Line::from(vec![
                Span::raw("       → "),
                Span::styled(expected_text(&m.draft), Style::new().fg(Color::Green)),
            ]));
        }
    }
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::new()
                .borders(Borders::ALL)
                .title(format!(" {} · results ", r.title)),
        ),
        area,
    );
}

/// The improvement summary shown when an endless session ends.
fn improvement_lines(
    imp: &meno_core::endless::Improvement,
    generated_kept: usize,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    match imp.recovery_percent() {
        Some(p) => {
            let colour = if p >= 70 { Color::Green } else { Color::Yellow };
            lines.push(Line::from(vec![
                Span::raw("  Improvement: "),
                Span::styled(format!("{p}%"), bold().fg(colour)),
                Span::raw(format!(
                    "   you fixed {} of the {} question{} you got wrong",
                    imp.recovered,
                    imp.missed_items,
                    if imp.missed_items == 1 { "" } else { "s" }
                )),
            ]));
        }
        None => lines.push(Line::from(vec![
            Span::raw("  Improvement: "),
            Span::styled("no mistakes to fix", bold().fg(Color::Green)),
            Span::raw("   everything was right first time"),
        ])),
    }
    let mut detail = Vec::new();
    if imp.newly_learned > 0 {
        detail.push(format!(
            "{} new question{} learned",
            imp.newly_learned,
            if imp.newly_learned == 1 { "" } else { "s" }
        ));
    }
    if imp.strengthened > 0 {
        detail.push(format!(
            "{} weak spot{} strengthened",
            imp.strengthened,
            if imp.strengthened == 1 { "" } else { "s" }
        ));
    }
    detail.push(format!("{} right first time", imp.first_try_correct));
    detail.push(format!("best streak {}", imp.best_streak));
    lines.push(Line::from(format!("  {}", detail.join(" · "))).style(dim()));
    lines.push(
        Line::from(format!(
            "  {} of {} answers correct across {} questions",
            imp.correct, imp.attempts, imp.items_seen
        ))
        .style(dim()),
    );
    if generated_kept > 0 {
        lines.push(
            Line::from(format!(
                "  {generated_kept} new question{} added to the deck along the way",
                if generated_kept == 1 { "" } else { "s" }
            ))
            .style(dim()),
        );
    }
    lines.push(Line::from(""));
    lines
}
