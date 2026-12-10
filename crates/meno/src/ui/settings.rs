//! The settings form.

use super::*;
use crate::settings;

pub(super) fn draw(f: &mut Frame, area: Rect, sv: &settings::SettingsView) {
    let [form, help] = Layout::vertical([Constraint::Min(8), Constraint::Length(5)]).areas(area);
    let items: Vec<ListItem> = settings::all()
        .iter()
        .enumerate()
        .map(|(i, setting)| {
            let label = setting.label;
            let mut value = setting.get(&sv.draft);
            if setting.secret && !value.is_empty() {
                value = "•".repeat(value.chars().count().min(24));
            }
            if let (true, Some(input)) = (i == sv.sel, &sv.editing) {
                value = format!("{}▏", input.value());
            }
            ListItem::new(Line::from(vec![
                Span::styled(format!("{label:<22}"), bold()),
                Span::raw(value),
            ]))
        })
        .collect();
    let mut st = ListState::default().with_selected(Some(sv.sel));
    let title = format!(" Settings{} ", if sv.dirty { " (unsaved)" } else { "" });
    f.render_stateful_widget(
        List::new(items)
            .block(Block::new().borders(Borders::ALL).title(title))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        form,
        &mut st,
    );
    let mut lines = vec![Line::from(sv.selected().help).style(dim())];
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
