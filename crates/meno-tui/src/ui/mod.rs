//! Rendering. Pure functions of `App` state, one module per screen.

mod deck;
mod library;
mod modals;
mod results;
mod run;

mod settings;
mod stats;

use crate::app::{App, Screen};
use chrono::Utc;
use meno_core::input::TextInput;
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
    meno_core::markup::plain(s)
}

/// Model text with its light markdown set as styles: bold, italic, code.
/// Math is rendered as Unicode. Lines are split at newlines.
pub fn rich(s: &str) -> Vec<Line<'static>> {
    use meno_core::markup::{display, parse};
    let mut lines: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    for seg in parse(s) {
        let mut style = Style::new();
        if seg.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if seg.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if seg.code {
            style = style.fg(Color::Yellow);
        }
        let text = if seg.code {
            match &seg.piece {
                meno_core::markup::Piece::Text(t) => t.clone(),
                p => display(p),
            }
        } else {
            display(&seg.piece)
        };
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                if let Some(last) = lines.last_mut() {
                    last.push(Span::styled(part.to_string(), style));
                }
            }
        }
    }
    lines.into_iter().map(Line::from).collect()
}

/// `rich` text with a dim label in front of its first line.
pub fn labeled(label: &str, s: &str) -> Vec<Line<'static>> {
    let mut lines = rich(s);
    if let Some(first) = lines.first_mut() {
        first
            .spans
            .insert(0, Span::styled(label.to_string(), dim()));
    }
    lines
}

/// The answer as text, for showing what was expected.
pub fn expected_text(d: &ItemDraft) -> String {
    tx(&d.answer_summary())
}

/// A cloze prompt with blanks filled in, braces removed.
pub fn cloze_filled(d: &ItemDraft) -> String {
    tx(&d.cloze_filled())
}

fn prompt_text(d: &ItemDraft) -> String {
    tx(&d.display_prompt())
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
    // One line of key hints, always: the few keys that matter on this screen,
    // and `?` for the rest. A line that does not fit is cut, not wrapped.
    let hint = app.hint();
    let hint_lines = 1;
    let [body, status, hints] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(hint_lines),
    ])
    .areas(f.area());
    match &app.screen {
        Screen::Library(lib) => library::draw(f, body, lib, app.model_problem.as_deref()),
        Screen::Deck(dv) => deck::draw(f, body, dv),
        Screen::Run(run) => run::draw(f, body, app, run),
        Screen::Results(r) => results::draw(f, body, r),
        Screen::Settings(sv) => settings::draw(f, body, sv),
        Screen::Stats(st) => stats::draw(f, body, st),
    }
    draw_status(f, status, app);
    f.render_widget(Paragraph::new(hint).style(dim()), hints);
    if let Some(m) = &app.modal {
        modals::draw(f, m, &app.screen);
    }
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = Vec::new();
    if app.running_jobs() > 0 {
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
    // A line longer than the box scrolls so the cursor, and the end being typed, stay in view.
    let room = inner.width.saturating_sub(1) as usize;
    let shift = input.cursor().saturating_sub(room);
    f.render_widget(
        Paragraph::new(input.value().to_string())
            .scroll((0, shift as u16))
            .block(block),
        area,
    );
    if focused {
        f.set_cursor_position(Position::new(
            inner.x + (input.cursor() - shift) as u16,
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
