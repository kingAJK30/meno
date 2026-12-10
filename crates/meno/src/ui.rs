//! Rendering. Pure functions of `App` state.

use chrono::Utc;
use meno_core::grade::Given;
use meno_core::model::{ItemDraft, Kind};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{AnswerState, App, Modal, Phase, Run, RunKind, Screen};
use crate::input::TextInput;
use crate::settings::{self, FIELDS};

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
        Screen::Library(lib) => draw_library(f, body, lib),
        Screen::Deck(dv) => draw_deck(f, body, dv),
        Screen::Run(run) => draw_run(f, body, app, run),
        Screen::Results(r) => draw_results(f, body, r),
        Screen::Settings(sv) => draw_settings(f, body, sv),
        Screen::Stats(st) => draw_stats(f, body, st),
    }
    draw_status(f, status, app);
    f.render_widget(Paragraph::new(hint_text(app)).style(dim()), hints);
    if let Some(m) = &app.modal {
        draw_modal(f, m);
    }
}

fn hint_text(app: &App) -> String {
    if let Some(m) = &app.modal {
        return match m {
            Modal::FilePicker(_) => "↑↓ move · Enter open or choose · ← parent · type to filter · Tab all files · Ctrl-H hidden · ~ home · Esc cancel".into(),
            _ => "Enter confirm · Esc cancel".into(),
        };
    }
    match &app.screen {
        Screen::Library(_) => "Enter open · n endless · f cards · F all decks · i import · S stats · s settings · D delete · ? help · q quit".into(),
        Screen::Deck(_) => "n endless · t test · T by tag · f cards · g generate · e export · E Anki · x flag · d delete · Esc back".into(),
        Screen::Run(r) => match (&r.phase, r.kind) {
            (Phase::Waiting, _) => "Esc end session".into(),
            (Phase::Answer(_), RunKind::Endless) => "Enter submit · Ctrl-G I don't know · Ctrl-F flag bad question · Esc end session".into(),
            (Phase::Feedback(_), RunKind::Endless) => "Enter next · y/n override · x flag · Esc end session (a correct answer moves on by itself)".into(),
            (Phase::Answer(_), _) => "Enter submit · Esc end".into(),
            (Phase::Confidence(_), _) => "1 guessing · 2 fairly sure · 3 certain · Enter skip".into(),
            (Phase::Feedback(_), _) => "Enter next · y/n override your mark · x flag question".into(),
            (Phase::Front, _) => "Space show answer · Esc end".into(),
            (Phase::Back, _) => "1 again · 2 hard · 3 good · 4 easy · x flag · Esc end".into(),
        },
        Screen::Results(_) => "Enter continue".into(),
        Screen::Stats(_) => "Esc back".into(),
        Screen::Settings(sv) if sv.editing.is_some() => "Enter apply · Esc cancel".into(),
        Screen::Settings(_) => "↑↓ select · Enter edit · s save · t test connection · Esc back".into(),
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

fn draw_library(f: &mut Frame, area: Rect, lib: &crate::app::Library) {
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

fn due_label(row: &crate::app::ItemRow) -> Span<'static> {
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

fn draw_deck(f: &mut Frame, area: Rect, dv: &crate::app::DeckView) {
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

fn header(run: &Run) -> Line<'static> {
    if run.kind == RunKind::Endless {
        let streak = run
            .endless
            .as_ref()
            .map_or(0, |e| e.stream.improvement().best_streak);
        return Line::from(vec![
            Span::styled(format!(" {} ", run.title), bold()),
            Span::styled(format!("· {} answered  ", run.answered), dim()),
            Span::styled(
                format!("{} correct", run.correct),
                Style::new().fg(Color::Green),
            ),
            Span::styled(format!("  · best streak {streak} "), dim()),
        ]);
    }
    Line::from(vec![
        Span::styled(format!(" {} ", run.title), bold()),
        Span::styled(format!("· {}/{}  ", run.idx + 1, run.items.len()), dim()),
        Span::styled(
            format!("{} correct", run.correct),
            Style::new().fg(Color::Green),
        ),
    ])
}

fn draw_run(f: &mut Frame, area: Rect, app: &App, run: &Run) {
    let block = Block::new().borders(Borders::ALL).title(header(run));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if matches!(run.phase, Phase::Waiting) {
        let spin = SPINNER[app.spinner % SPINNER.len()];
        f.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(format!("  {spin} Writing more questions…")).style(accent()),
                Line::from("  This only happens when the deck has nothing left to ask.")
                    .style(dim()),
            ]),
            inner,
        );
        return;
    }
    let item = run.item();
    let d = &item.draft;
    let badge = Line::from("");
    let prompt_h = (prompt_text(d).lines().count() as u16 + 2).clamp(3, 8);
    let [badge_a, prompt_a, rest] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(prompt_h),
        Constraint::Min(3),
    ])
    .areas(inner);
    f.render_widget(Paragraph::new(badge), badge_a);
    f.render_widget(
        Paragraph::new(prompt_text(d))
            .style(bold())
            .wrap(Wrap { trim: false }),
        prompt_a,
    );

    match &run.phase {
        Phase::Answer(a) => draw_answer(f, rest, d, a),
        Phase::Confidence(given) => {
            let [shown, ask] =
                Layout::vertical([Constraint::Length(3), Constraint::Min(3)]).areas(rest);
            f.render_widget(
                Paragraph::new(given_display(d, given))
                    .block(Block::new().borders(Borders::ALL).title(" Your answer ")),
                shown,
            );
            f.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from("How sure are you?").style(bold()),
                    Line::from(""),
                    Line::from("  1  just guessing"),
                    Line::from("  2  fairly sure"),
                    Line::from("  3  certain"),
                ])),
                ask,
            );
        }
        Phase::Feedback(fb) => {
            let (head, style) = match (fb.verdict, fb.judging) {
                (_, true) => (
                    format!(
                        "{} Checking with the model…",
                        SPINNER[app.spinner % SPINNER.len()]
                    ),
                    accent(),
                ),
                (Some(true), _) => (
                    "✓ Correct".to_string(),
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
                ),
                (Some(false), _) => (
                    "✗ Incorrect".to_string(),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                ),
                (None, _) => (
                    "? Close, but I can't tell. Was it right? y / n".to_string(),
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
            };
            let mut lines = vec![
                Line::from(head).style(style),
                Line::from(""),
                Line::from(vec![
                    Span::styled("You answered: ", dim()),
                    Span::raw(given_display(d, &fb.given)),
                ]),
                Line::from(vec![
                    Span::styled("Expected:     ", dim()),
                    Span::styled(expected_text(d), Style::new().fg(Color::Green)),
                ]),
            ];
            if let Some(e) = &fb.explanation {
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    Span::styled("Why: ", dim()),
                    Span::raw(tx(e)),
                ]));
            } else if fb.explaining {
                lines.push(Line::from(""));
                lines.push(
                    Line::from(format!(
                        "{} Asking the model to explain…",
                        SPINNER[app.spinner % SPINNER.len()]
                    ))
                    .style(dim()),
                );
            }
            f.render_widget(
                Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
                rest,
            );
        }
        Phase::Waiting => {}
        Phase::Front => {
            if let Kind::Choice { options } = &d.kind {
                let lines: Vec<Line> = options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| Line::from(format!("  {}. {}", i + 1, tx(&o.text))))
                    .collect();
                f.render_widget(Paragraph::new(lines), rest);
            } else {
                f.render_widget(
                    Paragraph::new("Think of the answer, then press Space.").style(dim()),
                    rest,
                );
            }
        }
        Phase::Back => {
            let answer = match &d.kind {
                Kind::Cloze => cloze_filled(d),
                _ => expected_text(d),
            };
            let mut lines = vec![Line::from(vec![
                Span::styled("Answer: ", dim()),
                Span::styled(
                    answer,
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
                ),
            ])];
            if let Some(w) = &d.explanation {
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    Span::styled("Why: ", dim()),
                    Span::raw(tx(w)),
                ]));
            }
            lines.push(Line::from(""));
            lines.push(Line::from("How well did you remember?").style(bold()));
            lines.push(Line::from(vec![
                Span::styled(" 1 Again ", Style::new().fg(Color::Red)),
                Span::styled(" 2 Hard ", Style::new().fg(Color::Yellow)),
                Span::styled(" 3 Good ", Style::new().fg(Color::Green)),
                Span::styled(" 4 Easy ", Style::new().fg(Color::Cyan)),
            ]));
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), rest);
        }
    }
}

fn given_display(d: &ItemDraft, g: &Given) -> String {
    match g {
        Given::Text(t) if t.trim().is_empty() => "(no answer)".into(),
        Given::Text(t) => t.clone(),
        Given::Blanks(b) => b
            .iter()
            .map(|x| {
                if x.trim().is_empty() {
                    "(blank)"
                } else {
                    x.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join("  ·  "),
        Given::Choice(i) => match &d.kind {
            Kind::Choice { options } => options.get(*i).map(|o| tx(&o.text)).unwrap_or_default(),
            _ => String::new(),
        },
    }
}

fn draw_answer(f: &mut Frame, area: Rect, d: &ItemDraft, a: &AnswerState) {
    match &d.kind {
        Kind::Short { .. } => {
            let [r, _] = Layout::vertical([Constraint::Length(3), Constraint::Min(0)]).areas(area);
            input_line(f, r, "Your answer", &a.input, true);
        }
        Kind::Cloze => {
            let n = a.blanks.len() as u16;
            let areas = Layout::vertical(
                vec![Constraint::Length(3); a.blanks.len()]
                    .into_iter()
                    .chain([Constraint::Min(0)]),
            )
            .split(area);
            for (i, b) in a.blanks.iter().enumerate() {
                if (i as u16) < n {
                    input_line(f, areas[i], &format!("Blank {}", i + 1), b, i == a.cur);
                }
            }
        }
        Kind::Choice { options } => {
            let items: Vec<ListItem> = options
                .iter()
                .enumerate()
                .map(|(i, o)| ListItem::new(format!("{}. {}", i + 1, tx(&o.text))))
                .collect();
            let mut st = ListState::default().with_selected(Some(a.choice));
            f.render_stateful_widget(
                List::new(items)
                    .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
                    .highlight_symbol("▶ "),
                area,
                &mut st,
            );
        }
    }
}

fn draw_results(f: &mut Frame, area: Rect, r: &crate::app::Results) {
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

fn draw_settings(f: &mut Frame, area: Rect, sv: &settings::SettingsView) {
    let [form, help] = Layout::vertical([Constraint::Min(8), Constraint::Length(5)]).areas(area);
    let items: Vec<ListItem> = FIELDS
        .iter()
        .enumerate()
        .map(|(i, (field, label, _))| {
            let mut value = settings::get(&sv.draft, *field);
            if *field == settings::Field::ApiKey && !value.is_empty() {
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
    let mut lines = vec![Line::from(FIELDS[sv.sel].2).style(dim())];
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

const HELP: &str = "Deck file format

  # Deck: Biology 101
  Tags: cells, midterm

  Q: What organelle produces ATP?
  A: Mitochondria
  Alt: mitochondrion            (another accepted answer)
  Why: Oxidative phosphorylation.
  Tags: organelles

  C: Water is {{polar}} because of its shape.

  Q: Which is a prokaryote?
  - [ ] Yeast
  - [x] E. coli

A new Q: or C: starts an item; other lines continue the field above.
CSV/TSV files: question,answer[,tags separated by ;]

Math: TeX between dollar signs is shown as Unicode, e.g. $\\frac{1}{2}$ is ½.

Press any key to close.";

fn draw_modal(f: &mut Frame, m: &Modal) {
    let area = f.area();
    match m {
        Modal::FilePicker(p) => draw_picker(f, p),
        Modal::Help => {
            let r = centered(area, 72, 30);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(HELP)
                    .block(Block::new().borders(Borders::ALL).title(" Help "))
                    .wrap(Wrap { trim: false }),
                r,
            );
        }
        Modal::Confirm { text, .. } => {
            let r = centered(area, (text.chars().count() as u16 + 6).max(30), 3);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(text.as_str()).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(Style::new().fg(Color::Yellow)),
                ),
                r,
            );
        }
        Modal::Prompt { title, input, .. } => {
            let r = centered(area, area.width.saturating_sub(10).clamp(30, 80), 3);
            f.render_widget(Clear, r);
            input_line(f, r, title, input, true);
        }
    }
}

fn draw_stats(f: &mut Frame, area: Rect, st: &meno_core::stats::Stats) {
    use ratatui::widgets::{Bar, BarChart, BarGroup};
    let block = Block::new().borders(Borders::ALL).title(" Stats ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let deck_rows = (st.decks.len() as u16 + 2).clamp(3, 10);
    let [top, decks_a, charts, tags_a] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(deck_rows),
        Constraint::Length(9),
        Constraint::Min(2),
    ])
    .areas(inner);

    let streak = if st.streak_days == 0 {
        "no streak yet".to_string()
    } else {
        format!("{} day streak", st.streak_days)
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(format!(" {streak}"), bold().fg(Color::Yellow)),
                Span::raw(format!("   ·   {} reviewed today", st.reviewed_today)),
            ]),
            Line::from(Span::styled(
                " Reviews per day count tests and flashcards.",
                dim(),
            )),
        ]),
        top,
    );

    let mut lines = vec![Line::from(Span::styled(
        format!(
            " {:<24}{:>6}{:>6}{:>6}{:>8}{:>10}",
            "Deck", "total", "new", "due", "mature", "accuracy"
        ),
        dim(),
    ))];
    for d in &st.decks {
        let acc = d
            .accuracy()
            .map_or("-".to_string(), |a| format!("{:.0}%", a * 100.0));
        lines.push(Line::from(format!(
            " {:<24}{:>6}{:>6}{:>6}{:>8}{:>10}",
            first_line(&d.name, 22),
            d.total,
            d.new,
            d.due,
            d.mature,
            acc
        )));
    }
    f.render_widget(Paragraph::new(lines), decks_a);

    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(charts);
    let bars = |data: &[usize], label: &dyn Fn(usize) -> String| -> Vec<Bar<'static>> {
        data.iter()
            .enumerate()
            .map(|(i, v)| Bar::default().value(*v as u64).label(Line::from(label(i))))
            .collect()
    };
    let last = st.last_14_days.len();
    let past = bars(&st.last_14_days, &|i| {
        if (last - 1 - i).is_multiple_of(2) {
            format!("{}", last - 1 - i)
        } else {
            String::new()
        }
    });
    f.render_widget(
        BarChart::default()
            .block(
                Block::new()
                    .borders(Borders::TOP)
                    .title(" reviews, last 14 days (days ago) "),
            )
            .data(BarGroup::default().bars(&past))
            .bar_width(3)
            .bar_gap(0)
            .bar_style(Style::new().fg(Color::Cyan)),
        left,
    );
    let fut = bars(&st.forecast, &|i| {
        if i == 0 {
            "now".into()
        } else {
            format!("+{i}")
        }
    });
    f.render_widget(
        BarChart::default()
            .block(
                Block::new()
                    .borders(Borders::TOP)
                    .title(" due, next 7 days "),
            )
            .data(BarGroup::default().bars(&fut))
            .bar_width(4)
            .bar_gap(1)
            .bar_style(Style::new().fg(Color::Yellow)),
        right,
    );

    let mut tl = vec![Line::from(Span::styled(" Accuracy by tag", dim()))];
    if st.by_tag.is_empty() {
        tl.push(Line::from(" No reviews yet."));
    }
    for (tag, n, c) in st.by_tag.iter().take(8) {
        tl.push(Line::from(format!(
            " {:<24}{:>4}%  ({} reviews)",
            first_line(tag, 22),
            c * 100 / n.max(&1),
            n
        )));
    }
    f.render_widget(Paragraph::new(tl), tags_a);
}

fn draw_picker(f: &mut Frame, p: &crate::picker::FilePicker) {
    let area = f.area();
    let r = centered(
        area,
        area.width.saturating_sub(6).min(100),
        area.height.saturating_sub(4).min(30),
    );
    f.render_widget(Clear, r);
    let mut dir = p.dir.display().to_string();
    let max = r.width.saturating_sub(24) as usize;
    if dir.chars().count() > max {
        let tail: String = dir
            .chars()
            .rev()
            .take(max.saturating_sub(1))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        dir = format!("…{tail}");
    }
    let kinds = if p.show_all {
        "all files"
    } else {
        ".txt .csv .tsv"
    };
    let block = Block::new()
        .borders(Borders::ALL)
        .border_style(accent())
        .title(format!(" Import deck · {dir} "))
        .title_bottom(format!(" showing {kinds} "));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let [filter_a, list_a, preview_a] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(2),
    ])
    .areas(inner);

    let filter = p.filter.value();
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" filter: ", dim()),
            Span::raw(filter.to_string()),
            Span::styled(
                if filter.is_empty() {
                    "type to narrow the list"
                } else {
                    "▏"
                },
                dim(),
            ),
        ])),
        filter_a,
    );

    let visible = p.visible();
    let items: Vec<ListItem> = visible
        .iter()
        .map(|e| {
            if e.is_dir {
                ListItem::new(Line::from(Span::styled(
                    format!("{}/", e.name),
                    accent().add_modifier(Modifier::BOLD),
                )))
            } else {
                ListItem::new(Line::from(e.name.clone()))
            }
        })
        .collect();
    let mut state = ListState::default().with_selected((!visible.is_empty()).then_some(p.sel));
    if let Some(err) = &p.error {
        f.render_widget(
            Paragraph::new(err.as_str())
                .style(Style::new().fg(Color::Red))
                .wrap(Wrap { trim: false }),
            list_a,
        );
    } else if visible.len() <= 1 && visible.iter().all(|e| e.name == "..") {
        let msg = if filter.is_empty() {
            "No deck files here. Tab shows all files; ← goes up."
        } else {
            "Nothing matches the filter."
        };
        f.render_widget(Paragraph::new(msg).style(dim()), list_a);
    } else {
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
                .highlight_symbol("▶ "),
            list_a,
            &mut state,
        );
    }

    let preview = match &p.preview {
        Some((_, Ok((name, n)))) => Line::from(vec![
            Span::styled(" Will import ", dim()),
            Span::styled(format!("\"{name}\""), bold()),
            Span::raw(format!(" · {n} question{}", if *n == 1 { "" } else { "s" })),
        ]),
        Some((_, Err(e))) => Line::from(Span::styled(
            format!(" Can't import this: {e}"),
            Style::new().fg(Color::Red),
        )),
        None => Line::from(Span::styled(
            " Enter on a folder opens it; Enter on a file imports it.",
            dim(),
        )),
    };
    f.render_widget(
        Paragraph::new(preview).wrap(Wrap { trim: false }),
        preview_a,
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
