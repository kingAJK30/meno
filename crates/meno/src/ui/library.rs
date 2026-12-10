//! The deck library screen.

use super::*;
use crate::app::Library;

pub(super) fn draw(f: &mut Frame, area: Rect, lib: &Library) {
    let block = Block::new().borders(Borders::ALL).title(" Meno · decks ");
    if lib.rows.is_empty() {
        let text = Text::from(vec![
            Line::from(""),
            Line::from("  No decks yet.").style(bold()),
            Line::from(""),
            Line::from("  Press i to import a deck file (.txt in the Meno format, or .csv/.tsv)."),
            Line::from("  Press ? for the file format."),
        ]);
        f.render_widget(Paragraph::new(text).block(block), area);
        return;
    }
    let items: Vec<ListItem> = lib
        .rows
        .iter()
        .map(|r| {
            let due = if r.progress.due > 0 {
                Span::styled(
                    format!("{} due", r.progress.due),
                    Style::new().fg(Color::Yellow),
                )
            } else {
                Span::styled("0 due", dim())
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{:<32}", first_line(&r.deck.name, 30)), bold()),
                Span::raw(format!("{:>5} questions   ", r.deck.item_count)),
                due,
                Span::styled(format!(" · {} new", r.progress.new), dim()),
            ]))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(lib.sel));
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, area, &mut state);
}
