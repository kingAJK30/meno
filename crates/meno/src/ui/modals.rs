//! Modal dialogs: help, confirmations, prompts and the file picker.

use super::*;
use crate::app::Modal;
use ratatui::widgets::Clear;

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

pub(super) fn draw(f: &mut Frame, m: &Modal) {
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
