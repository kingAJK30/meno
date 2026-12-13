//! The deck library screen.

use super::*;
use crate::app::Library;

pub(super) fn draw(f: &mut Frame, area: Rect, lib: &Library, problem: Option<&str>) {
    let (banner, area) = match problem {
        Some(p) => {
            let [b, rest] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(area);
            (Some((p, b)), rest)
        }
        None => (None, area),
    };
    if let Some((p, b)) = banner {
        f.render_widget(
            Paragraph::new(format!("{p}  Open settings: s")).style(Style::new().fg(Color::Yellow)),
            b,
        );
    }
    let block = Block::new().borders(Borders::ALL).title(" Meno · decks ");
    let actions =
        Line::from("▶ Study (Enter) · Open deck (o) · New deck (N) · More keys (?)").style(dim());
    if lib.rows.is_empty() {
        let text = Text::from(vec![
            Line::from(""),
            Line::from("  Welcome to Meno.").style(bold()),
            Line::from(""),
            Line::from("  Meno writes questions from your notes, then quizzes you on them."),
            Line::from(""),
            Line::from("  1. Connect an AI model:  press s (then t to test it)"),
            Line::from("  2. Make a deck from your notes:  press N"),
            Line::from("  3. Start studying:  press Enter on the deck"),
            Line::from(""),
            Line::from(
                "  No model yet? You can still study: press N, choose \"from a deck file\",",
            )
            .style(dim()),
            Line::from("  then open the deck (o) and press f for flashcards.").style(dim()),
        ]);
        f.render_widget(Paragraph::new(text).block(block), area);
        return;
    }
    let items: Vec<ListItem> = lib
        .rows
        .iter()
        .map(|r| {
            let status = if r.deck.item_count == 0 {
                Span::styled("Add notes to begin", dim())
            } else if r.progress.due > 0 {
                Span::styled(
                    format!("{} to review", r.progress.due),
                    Style::new().fg(Color::Yellow),
                )
            } else {
                Span::styled("Ready to study", dim())
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{:<34}", first_line(&r.deck.name, 32)), bold()),
                status,
            ]))
        })
        .collect();
    let [list_area, action_area] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);
    f.render_widget(Paragraph::new(actions), action_area);
    let mut state = ListState::default().with_selected(Some(lib.sel));
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, list_area, &mut state);
}
