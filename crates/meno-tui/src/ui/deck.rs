//! One deck: its questions and the selected question in detail.

use super::*;
use crate::app::{DeckView, ItemRow, Pane};

fn due_label(row: &ItemRow) -> Span<'static> {
    match &row.state {
        None => Span::styled("new", Style::new().fg(Color::Blue)),
        Some(s) => {
            let secs = (s.due - Utc::now()).num_seconds();
            if secs <= 0 {
                Span::styled("due", Style::new().fg(Color::Yellow))
            } else if secs < 3600 * 24 {
                Span::styled(format!("in {}h", secs / 3600 + 1), dim())
            } else {
                Span::styled(format!("in {}d", secs / 86400), dim())
            }
        }
    }
}

/// The questions and the notes side by side, so both are in view at once. On a
/// terminal too narrow for two panes, only the one with the cursor is shown.
pub(super) fn draw(f: &mut Frame, area: Rect, dv: &DeckView) {
    if area.width < 72 {
        match dv.focus {
            Pane::Questions => draw_questions(f, area, dv),
            Pane::Notes => draw_notes(f, area, dv),
        }
        return;
    }
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(area);
    draw_questions(f, left, dv);
    draw_notes(f, right, dv);
}

fn draw_questions(f: &mut Frame, area: Rect, dv: &DeckView) {
    let focused = dv.focus == Pane::Questions;
    let [list_area, detail_area] =
        Layout::vertical([Constraint::Min(5), Constraint::Length(9)]).areas(area);
    let title = format!(" {} · {} questions ", dv.deck.name, dv.rows.len());
    // What is left of the row after the flag mark and the due label.
    let width = (list_area.width as usize).saturating_sub(2 + 2 + 9).max(10);
    let items: Vec<ListItem> = dv
        .rows
        .iter()
        .map(|r| {
            let mut spans = Vec::new();
            spans.push(if r.item.flagged {
                Span::styled("⚑ ", Style::new().fg(Color::Red))
            } else {
                Span::raw("  ")
            });
            spans.push(Span::raw(format!(
                "{:<width$}",
                first_line(&prompt_text(&r.item.draft), width.saturating_sub(1))
            )));
            spans.push(due_label(r));
            ListItem::new(Line::from(spans))
        })
        .collect();
    let mut state = ListState::default().with_selected((!dv.rows.is_empty()).then_some(dv.sel));
    let list = List::new(items)
        .block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(pane_border(focused))
                .title(title),
        )
        .highlight_style(Style::new().add_modifier(if focused {
            Modifier::REVERSED
        } else {
            Modifier::BOLD
        }));
    f.render_stateful_widget(list, list_area, &mut state);

    let detail = match dv.rows.get(dv.sel) {
        None => Text::from("This deck is empty."),
        Some(r) => {
            let d = &r.item.draft;
            let mut lines = vec![Line::from(prompt_text(d)).style(bold()), Line::from("")];
            if let Kind::Choice { options } = &d.kind {
                for o in options {
                    lines.push(Line::from(format!(
                        "  {} {}",
                        if o.correct { "✓" } else { "·" },
                        tx(&o.text)
                    )));
                }
            } else {
                lines.push(Line::from(vec![
                    Span::styled("Answer: ", dim()),
                    Span::raw(expected_text(d)),
                ]));
            }
            if let Some(w) = &d.explanation {
                lines.push(Line::from(vec![
                    Span::styled("Why: ", dim()),
                    Span::raw(tx(w)),
                ]));
            }
            if r.item.flagged {
                lines.push(
                    Line::from("Flagged: excluded from tests and study (x to unflag)")
                        .style(Style::new().fg(Color::Red)),
                );
            }
            Text::from(lines)
        }
    };
    f.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: false })
            .block(Block::new().borders(Borders::ALL).title(" Question ")),
        detail_area,
    );
}

/// The border of a pane: bright when it has the cursor.
fn pane_border(focused: bool) -> Style {
    if focused {
        accent()
    } else {
        dim()
    }
}

/// The deck's notes: one entry each, with how much was read from it.
fn draw_notes(f: &mut Frame, area: Rect, dv: &DeckView) {
    let focused = dv.focus == Pane::Notes;
    let block = Block::new()
        .borders(Borders::ALL)
        .border_style(pane_border(focused))
        .title(format!(" Notes · {} ", dv.notes.len()));
    if dv.notes.is_empty() {
        f.render_widget(
            Paragraph::new(
                "No notes yet.\n\nPress a to add some: notes files (md, txt, pdf, docx, html, epub, png, jpg), one or a whole folder. New questions are written from them.",
            )
            .style(dim())
            .wrap(Wrap { trim: false })
            .block(block),
            area,
        );
        return;
    }
    let width = (area.width as usize).saturating_sub(4).max(10);
    let items: Vec<ListItem> = dv
        .notes
        .iter()
        .map(|n| {
            ListItem::new(vec![
                Line::from(first_line(&n.filename, width)).style(bold()),
                Line::from(format!("  ~{} words", n.chars / 6)).style(dim()),
            ])
        })
        .collect();
    let mut state = ListState::default().with_selected(focused.then_some(dv.note_sel));
    f.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        area,
        &mut state,
    );
}
