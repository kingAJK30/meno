//! A study session: question, answer field, feedback.

use meno_core::grade::Given;

use super::*;
use crate::app::{Active, AnswerState, Explanation, Feedback, Mark, Phase, Run, Step};

fn header(run: &Run) -> Line<'static> {
    let progress = match (run.total(), run.best_streak()) {
        (Some(total), _) => format!("· {}/{total}  ", run.answered() + 1),
        (None, _) => format!("· {} answered  ", run.answered()),
    };
    let mut spans = vec![
        Span::styled(format!(" {} ", run.title), bold()),
        Span::styled(progress, dim()),
        Span::styled(
            format!("{} correct", run.correct),
            Style::new().fg(Color::Green),
        ),
    ];
    if let Some(streak) = run.best_streak() {
        spans.push(Span::styled(format!("  · best streak {streak} "), dim()));
    }
    Line::from(spans)
}

pub(super) fn draw(f: &mut Frame, area: Rect, app: &App, run: &Run) {
    let block = Block::new().borders(Borders::ALL).title(header(run));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let spin = SPINNER[app.spinner % SPINNER.len()];
    let Phase::Active(Active { item, step }) = &run.phase else {
        return draw_waiting(f, inner, spin);
    };
    let d = &item.draft;
    let prompt_h = (prompt_text(d).lines().count() as u16 + 2).clamp(3, 8);
    let [_, prompt_area, rest] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(prompt_h),
        Constraint::Min(3),
    ])
    .areas(inner);
    f.render_widget(
        Paragraph::new(rich(&d.display_prompt()))
            .style(bold())
            .wrap(Wrap { trim: false }),
        prompt_area,
    );
    match step {
        Step::Answer(a) => draw_answer(f, rest, d, a),
        Step::Feedback(fb) => draw_feedback(f, rest, d, fb, spin),
        Step::Front => draw_front(f, rest, d),
        Step::Back => draw_back(f, rest, d),
    }
}

fn draw_waiting(f: &mut Frame, area: Rect, spin: &str) {
    f.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(format!("  {spin} Writing more questions…")).style(accent()),
            Line::from("  This only happens when the deck has nothing left to ask.").style(dim()),
        ]),
        area,
    );
}

/// A 0 to 1 mastery as a whole percent.
fn pct(m: f64) -> u32 {
    (m * 100.0).round() as u32
}

fn draw_feedback(f: &mut Frame, area: Rect, d: &ItemDraft, fb: &Feedback, spin: &str) {
    let (head, style) = match fb.mark {
        Mark::Judging => (format!("{spin} Checking with the model…"), accent()),
        Mark::Decided(true) => (
            "✓ Correct".to_string(),
            Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ),
        Mark::Decided(false) => (
            "✗ Incorrect".to_string(),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Mark::Undecided => (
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
    if !fb.mastery.is_empty() && fb.verdict().is_some() {
        let mut spans = vec![Span::styled("Mastery:      ", dim())];
        for (i, c) in fb.mastery.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled("  ·  ", dim()));
            }
            let (b, a) = (pct(c.before), pct(c.after));
            let colour = match a.cmp(&b) {
                std::cmp::Ordering::Greater => Color::Green,
                std::cmp::Ordering::Less => Color::Red,
                std::cmp::Ordering::Equal => Color::Reset,
            };
            spans.push(Span::raw(format!("{} {b}% → ", c.name)));
            spans.push(Span::styled(format!("{a}%"), Style::new().fg(colour)));
        }
        lines.push(Line::from(spans));
    }
    match &fb.explanation {
        Explanation::Ready(why) => {
            lines.push(Line::from(""));
            lines.extend(labeled("Why: ", why));
        }
        Explanation::Pending => {
            lines.push(Line::from(""));
            lines.push(Line::from(format!("{spin} Working out why…")).style(dim()));
        }
        Explanation::Absent => {}
    }
    for q in &fb.followups {
        lines.push(Line::from(""));
        lines.extend(labeled("You asked: ", &q.question));
        match &q.answer {
            Some(a) => lines.extend(rich(a)),
            None => lines.push(Line::from(format!("{spin} Thinking…")).style(dim())),
        }
    }
    if let Some(src) = &fb.source {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled("Source: ", dim()),
            Span::raw(src.filename.clone()),
        ]));
        if !src.excerpt.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("  “{}”", tx(&src.excerpt)),
                dim(),
            )));
        }
    }
    f.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_front(f: &mut Frame, area: Rect, d: &ItemDraft) {
    if let Kind::Choice { options } = &d.kind {
        let lines: Vec<Line> = options
            .iter()
            .enumerate()
            .map(|(i, o)| Line::from(format!("  {}. {}", i + 1, tx(&o.text))))
            .collect();
        f.render_widget(Paragraph::new(lines), area);
    } else {
        f.render_widget(
            Paragraph::new("Think of the answer, then press Space.").style(dim()),
            area,
        );
    }
}

fn draw_back(f: &mut Frame, area: Rect, d: &ItemDraft) {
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
    if let Some(why) = &d.explanation {
        lines.push(Line::from(""));
        lines.extend(labeled("Why: ", why));
    }
    lines.push(Line::from(""));
    lines.push(Line::from("How well did you remember?").style(bold()));
    lines.push(Line::from(vec![
        Span::styled(" 1 Again ", Style::new().fg(Color::Red)),
        Span::styled(" 2 Hard ", Style::new().fg(Color::Yellow)),
        Span::styled(" 3 Good ", Style::new().fg(Color::Green)),
        Span::styled(" 4 Easy ", Style::new().fg(Color::Cyan)),
    ]));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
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
