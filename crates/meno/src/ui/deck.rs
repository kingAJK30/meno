//! One deck: its questions and the selected question in detail.

use super::*;
use crate::app::{DeckView, ItemRow};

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

pub(super) fn draw(f: &mut Frame, area: Rect, dv: &DeckView) {
    let [list_area, detail_area] =
        Layout::vertical([Constraint::Min(5), Constraint::Length(9)]).areas(area);
    let title = format!(" {} · {} questions ", dv.deck.name, dv.rows.len());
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
                "{:<60}",
                first_line(&prompt_text(&r.item.draft), 58)
            )));
            spans.push(due_label(r));
            ListItem::new(Line::from(spans))
        })
        .collect();
    let mut state = ListState::default().with_selected((!dv.rows.is_empty()).then_some(dv.sel));
    let list = List::new(items)
        .block(Block::new().borders(Borders::ALL).title(title))
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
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
