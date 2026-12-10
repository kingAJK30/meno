//! Rendering. Pure functions of `App` state, one module per screen.

mod deck;
mod library;
mod modals;
mod results;
mod run;
mod settings;
mod stats;

use crate::app::{App, Screen};
use crate::input::TextInput;
use chrono::Utc;
use meno_core::model::{ItemDraft, Kind};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn accent() -> Style {
    Style::new().fg(Color::Cyan)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// TeX math rendered as Unicode, for display. The stored text stays TeX.
pub fn tx(s: &str) -> String {
    meno_core::tex::render(s)
}

/// The answer as text, for showing what was expected.
pub fn expected_text(d: &ItemDraft) -> String {
    tx(&match &d.kind {
        Kind::Short { answers } => answers.join("  /  "),
        Kind::Cloze => d.cloze_blanks().join(", "),
        Kind::Choice { options } => options
            .iter()
            .find(|o| o.correct)
            .map(|o| o.text.clone())
            .unwrap_or_default(),
    })
}

/// A cloze prompt with blanks filled in, braces removed.
pub fn cloze_filled(d: &ItemDraft) -> String {
    tx(&d.prompt.replace("{{", "").replace("}}", ""))
}

fn prompt_text(d: &ItemDraft) -> String {
    tx(&match d.kind {
        Kind::Cloze => d.cloze_masked(),
        _ => d.prompt.clone(),
    })
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() > max {
        format!(
            "{}…",
            line.chars().take(max.saturating_sub(1)).collect::<String>()
        )
    } else {
        line.to_string()
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let [body, status, hints] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());
    match &app.screen {
        Screen::Library(lib) => library::draw(f, body, lib),
        Screen::Deck(dv) => deck::draw(f, body, dv),
        Screen::Run(run) => run::draw(f, body, app, run),
        Screen::Results(r) => results::draw(f, body, r),
        Screen::Settings(sv) => settings::draw(f, body, sv),
        Screen::Stats(st) => stats::draw(f, body, st),
    }
    draw_status(f, status, app);
    f.render_widget(Paragraph::new(app.hint()).style(dim()), hints);
    if let Some(m) = &app.modal {
        modals::draw(f, m);
    }
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = Vec::new();
    if app.running_jobs > 0 {
        spans.push(Span::styled(
            format!("{} ", SPINNER[app.spinner % SPINNER.len()]),
            accent(),
        ));
    }
    if let Some(s) = &app.status {
        let style = if s.error {
            Style::new().fg(Color::Red)
        } else {
            Style::new().fg(Color::Green)
        };
        spans.push(Span::styled(s.text.clone(), style));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn input_line(f: &mut Frame, area: Rect, label: &str, input: &TextInput, focused: bool) {
    let block = Block::new()
        .borders(Borders::ALL)
        .title(format!(" {label} "))
        .border_style(if focused { accent() } else { dim() });
    let inner = block.inner(area);
    f.render_widget(Paragraph::new(input.value().to_string()).block(block), area);
    if focused {
        f.set_cursor_position(Position::new(
            inner.x + input.cursor().min(inner.width.saturating_sub(1) as usize) as u16,
            inner.y,
        ));
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}
