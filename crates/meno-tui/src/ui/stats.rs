//! The statistics screen.

use super::*;

pub(super) fn draw(f: &mut Frame, area: Rect, st: &meno_core::stats::Stats) {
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
                " Reviews per day count every answer: endless and flashcards.",
                dim(),
            )),
        ]),
        top,
    );

    let mut lines = vec![Line::from(Span::styled(
        format!(
            " {:<24}{:>9}{:>6}{:>6}{:>6}{:>10}",
            "Deck", "mastery", "total", "new", "due", "accuracy"
        ),
        dim(),
    ))];
    for d in &st.decks {
        let acc = d
            .accuracy()
            .map_or("-".to_string(), |a| format!("{:.0}%", a * 100.0));
        lines.push(Line::from(format!(
            " {:<24}{:>9}{:>6}{:>6}{:>6}{:>10}",
            first_line(&d.name, 22),
            d.mastery()
                .map_or("-".to_string(), |m| format!("{:.0}%", m * 100.0)),
            d.total,
            d.new,
            d.due,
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

    let [tags_a, weak_a] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(tags_a);

    let mut tl = Vec::new();
    if !st.by_type.is_empty() {
        tl.push(Line::from(Span::styled(
            " Accuracy by question type",
            dim(),
        )));
        for t in &st.by_type {
            tl.push(Line::from(format!(
                " {:<24}{:>4.0}%  ({} reviews)",
                t.kind.label(),
                t.accuracy() * 100.0,
                t.reviews
            )));
        }
        tl.push(Line::from(""));
    }
    if tl.is_empty() {
        tl.push(Line::from(" No reviews yet."));
    }
    f.render_widget(Paragraph::new(tl), tags_a);

    let mut wl = vec![Line::from(Span::styled(" Questions to work on", dim()))];
    if st.weak.is_empty() {
        wl.push(Line::from(" Nothing missed yet."));
    }
    for w in &st.weak {
        wl.push(Line::from(format!(
            " {:>2}/{:<2} {}",
            w.misses,
            w.reviews,
            first_line(&w.prompt, 40)
        )));
    }
    f.render_widget(Paragraph::new(wl), weak_a);
}
