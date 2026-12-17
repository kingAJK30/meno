//! The settings form: settings listed under their section headings.

use super::*;
use crate::settings;
use ratatui::widgets::Clear;

pub(super) fn draw(f: &mut Frame, area: Rect, sv: &settings::SettingsView) {
    let [form, help] = Layout::vertical([Constraint::Min(8), Constraint::Length(5)]).areas(area);
    let mut items: Vec<ListItem> = Vec::new();
    // Headings are rows in the list but never selectable, so the selection
    // is the setting's index plus the headings above it.
    let mut selected_row = 0;
    let mut section = "";
    for (i, setting) in settings::all().iter().enumerate() {
        if setting.section != section {
            section = setting.section;
            if !items.is_empty() {
                items.push(ListItem::new(""));
            }
            items.push(ListItem::new(Line::from(section).style(accent())));
        }
        let mut value = setting.shown(&sv.draft);
        if setting.secret && !value.is_empty() {
            value = "•".repeat(value.chars().count().min(24));
        }
        let mut value_spans = vec![Span::raw(value)];
        if let (true, Some(input)) = (i == sv.sel, &sv.editing) {
            value_spans = with_cursor(input.value(), input.cursor());
        }
        if i == sv.sel {
            selected_row = items.len();
        }
        items.push(ListItem::new(Line::from(
            vec![Span::styled(format!("  {:<26}", setting.label), bold())]
                .into_iter()
                .chain(value_spans)
                .collect::<Vec<_>>(),
        )));
    }
    let mut st = ListState::default().with_selected(Some(selected_row));
    let title = " Settings ";
    f.render_stateful_widget(
        List::new(items)
            .block(Block::new().borders(Borders::ALL).title(title))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        form,
        &mut st,
    );
    if let Some(p) = &sv.picking {
        draw_picker(f, form, sv.selected().map_or("", |s| s.label), p);
    }
    let help_text = sv.selected().map_or("", |s| s.help);
    let mut lines = vec![Line::from(help_text).style(dim())];
    if let Some(c) = &sv.conn_status {
        lines.push(Line::from(c.clone()).style(accent()));
    }
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::new().borders(Borders::ALL)),
        help,
    );
}

/// The text being edited, with the character under the cursor shown reversed
/// (a space at the end), so arrow keys visibly move it.
fn with_cursor(text: &str, cursor: usize) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let at = cursor.min(chars.len());
    let before: String = chars[..at].iter().collect();
    let under = chars.get(at).copied().unwrap_or(' ');
    let after: String = chars.iter().skip(at + 1).collect();
    vec![
        Span::raw(before),
        Span::styled(
            under.to_string(),
            Style::new().add_modifier(Modifier::REVERSED),
        ),
        Span::raw(after),
    ]
}

/// The options of a pick-from-a-list setting, over the form: a tick box each.
fn draw_picker(f: &mut Frame, area: Rect, title: &str, p: &settings::Picker) {
    let height = (p.options.len() as u16 + 2).clamp(5, area.height.max(5));
    let width = p
        .options
        .iter()
        .map(|o| o.label.chars().count() as u16)
        .max()
        .unwrap_or(0)
        .saturating_add(10)
        .max(34);
    let r = centered(area, width, height);
    f.render_widget(Clear, r);
    let items: Vec<ListItem> = p
        .options
        .iter()
        .map(|o| ListItem::new(format!("[{}] {}", if o.on { "x" } else { " " }, o.label)))
        .collect();
    let mut st = ListState::default().with_selected(Some(p.cursor));
    f.render_stateful_widget(
        List::new(items)
            .block(
                Block::new()
                    .borders(Borders::ALL)
                    .border_style(accent())
                    .title(format!(" {title} ")),
            )
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        r,
        &mut st,
    );
}

#[cfg(test)]
mod cursor_tests {
    use super::with_cursor;

    fn parts(text: &str, at: usize) -> Vec<String> {
        with_cursor(text, at)
            .into_iter()
            .map(|s| s.content.to_string())
            .collect()
    }

    #[test]
    fn the_cursor_is_drawn_where_the_arrow_keys_put_it() {
        assert_eq!(parts("qwen3", 2), ["qw", "e", "n3"]);
        assert_eq!(parts("qwen3", 0), ["", "q", "wen3"]);
        assert_eq!(parts("qwen3", 5), ["qwen3", " ", ""]);
        assert_eq!(parts("", 0), ["", " ", ""]);
    }
}
