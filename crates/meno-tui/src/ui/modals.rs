//! Modal dialogs: help, confirmations, prompts and the file picker.

use super::*;
use crate::app::Modal;
use meno_core::config::QuestionType;
use ratatui::widgets::Clear;

const HELP_LIBRARY: &str = "Library

  Study
    Enter   study the selected deck, endlessly
    F       flashcards for every deck
    o       open the deck

  Make and manage
    N       new deck (from your notes, or from a file)
    D       delete the deck

  Elsewhere
    S stats      s settings      q quit

Press any key to close.";

const HELP_CATEGORIES: &str = "Deck

  Study
    n       study this deck, endlessly
    f       flashcards
    t       write new questions while studying, on or off

  Write
    g       write questions (add more, or replace them all from the notes)
    a       add notes
    m       question style: how hard, which kinds, and the rules from critiques
    e       export (a backup, a copy to share, or for Anki)

  Categories (this list)
    c       new category        r  rename it (a name that exists merges them)
    d       delete it           T  let the model group them into broad ones
    P       find categories for everything in your notes (adds the missing ones)
    R       file the questions under the categories again (after changing them)
    l       every question      Tab  notes      Esc  back

Press any key to close.";

const HELP_QUESTIONS: &str = "Questions

  Enter   edit the question
  +       add a question
  d       delete the question

  Tab     the notes        Esc  back to the categories

Press any key to close.";

const HELP_NOTES: &str = "Notes

  a       add notes (a file, a folder, or several files with Space)
  d       delete the note; its questions are kept

  Tab     back to the list        Esc  back

Press any key to close.";

const HELP_ANSWER: &str = "Answering

  Enter   check your answer
  Ctrl-G  I don't know
  Esc     end the session; what you answered is kept

Press any key to close.";

const HELP_FEEDBACK: &str = "After an answer

  Enter   next question
  y / n   overrule the mark
  f       ask about the explanation

  e       edit the question          d  delete it (press twice)
  u       the question is unclear    c  critique it: it is removed,
                                        and your note becomes a rule

  Esc     end the session; what you answered is kept

Press any key to close.";

const HELP_CARDS: &str = "Flashcards

  Space   show the answer
  1 Again   2 Hard   3 Good   4 Easy
  Esc     end the session; what you answered is kept

Press any key to close.";

const HELP_SETTINGS: &str = "Settings

  Enter   change a setting (it is saved at once)
  t       test the connection to your model
  Esc     back

Press any key to close.";

const HELP_OTHER: &str = "Meno

  Esc     back
  ?       help for the screen you are on

The deck file format is described in docs/decks.md.

Press any key to close.";

/// The help for the screen under the modal: only the keys that work there.
pub(super) fn help_for(screen: &crate::app::Screen) -> &'static str {
    use crate::app::{Pane, Screen, Step};
    match screen {
        Screen::Library(_) => HELP_LIBRARY,
        Screen::Deck(dv) => match dv.focus {
            Pane::Categories => HELP_CATEGORIES,
            Pane::Questions => HELP_QUESTIONS,
            Pane::Notes => HELP_NOTES,
        },
        Screen::Run(run) => match run.active().map(|a| &a.step) {
            Some(Step::Feedback(_)) => HELP_FEEDBACK,
            Some(Step::Front | Step::Back) => HELP_CARDS,
            _ => HELP_ANSWER,
        },
        Screen::Settings(_) => HELP_SETTINGS,
        _ => HELP_OTHER,
    }
}

pub(super) fn draw(f: &mut Frame, m: &Modal, screen: &crate::app::Screen) {
    let area = f.area();
    match m {
        Modal::FilePicker(p) => draw_picker(f, p),
        Modal::Clash(incoming) => {
            let s = incoming.summary();
            let text = format!(
                "A deck named \"{}\" already exists ({} questions in the file).\n\nr  replace it (its history is lost)\nn  import it beside the old one under a new name\nEsc  cancel",
                s.name, s.questions
            );
            let r = centered(area, 64, 7);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(text).wrap(Wrap { trim: false }).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(Style::new().fg(Color::Yellow))
                        .title(" Deck already exists "),
                ),
                r,
            );
        }
        Modal::Note(review) => {
            let r = centered(
                area,
                area.width.saturating_sub(8).min(90),
                area.height.saturating_sub(6).min(24),
            );
            f.render_widget(Clear, r);
            let more = review.waiting().len().saturating_sub(1);
            let current = review.waiting().first();
            let title = format!(
                " Read from {}{} ",
                current.map_or("", |n| n.filename.as_str()),
                if more > 0 {
                    format!(" ({more} more after this)")
                } else {
                    String::new()
                }
            );
            let room = r.height.saturating_sub(5) as usize;
            let text = current.map_or("", |n| n.text.as_str());
            let mut shown: Vec<&str> = text.lines().take(room).collect();
            let hidden = text.lines().count().saturating_sub(shown.len());
            let more = format!("… {hidden} more lines are kept when you keep the note");
            if hidden > 0 {
                shown.push(&more);
            }
            let text = format!(
                "{}\n\ny keep as a note   n drop it   Esc drop the rest",
                shown.join("\n")
            );
            f.render_widget(
                Paragraph::new(text).wrap(Wrap { trim: false }).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(accent())
                        .title(title),
                ),
                r,
            );
        }
        Modal::Help => {
            let text = help_for(screen);
            let r = centered(area, 72, text.lines().count() as u16 + 2);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(text)
                    .block(Block::new().borders(Borders::ALL).title(" Help "))
                    .wrap(Wrap { trim: false }),
                r,
            );
        }
        Modal::Menu(menu) => {
            let r = centered(area, 58, menu.items.len() as u16 + 4);
            f.render_widget(Clear, r);
            let mut lines = vec![Line::from("")];
            for (key, label, _) in &menu.items {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {key}  "), accent().add_modifier(Modifier::BOLD)),
                    Span::raw(label.clone()),
                ]));
            }
            f.render_widget(
                Paragraph::new(lines).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(accent())
                        .title(format!(" {} ", menu.title)),
                ),
                r,
            );
        }
        Modal::Style(form) => {
            let r = centered(
                area,
                60,
                15 + form.avoid.len().min(6) as u16 + u16::from(!form.avoid.is_empty()) * 2,
            );
            f.render_widget(Clear, r);
            let row = |i: usize, on: bool, label: &str| -> Line<'static> {
                let mark = if on { "[x]" } else { "[ ]" };
                let text = format!(" {mark} {label}");
                if i == form.cursor {
                    Line::from(Span::styled(
                        text,
                        accent().add_modifier(Modifier::REVERSED),
                    ))
                } else {
                    Line::from(text)
                }
            };
            let mut lines = vec![Line::from(Span::styled(
                " How hard (none ticked: match the deck)",
                dim(),
            ))];
            let levels = [
                "Easy: recall a fact",
                "Medium: explain why",
                "Hard: apply and compare",
            ];
            for (i, label) in levels.iter().enumerate() {
                lines.push(row(i, form.difficulty[i], label));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " What kinds (none ticked: all)",
                dim(),
            )));
            for (i, t) in QuestionType::ALL.iter().enumerate() {
                lines.push(row(i + 3, form.types[i], t.label()));
            }
            if !form.avoid.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    " Rules from your critiques (x removes)",
                    dim(),
                )));
                for (i, rule) in form.avoid.iter().enumerate() {
                    let text = format!("  · {rule}");
                    lines.push(if form.cursor == i + 6 {
                        Line::from(Span::styled(
                            text,
                            accent().add_modifier(Modifier::REVERSED),
                        ))
                    } else {
                        Line::from(text)
                    });
                }
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " Applies to questions written from now on.",
                dim(),
            )));
            f.render_widget(
                Paragraph::new(lines).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(accent())
                        .title(" Question style for this deck "),
                ),
                r,
            );
        }
        Modal::Confirm { text, .. } => {
            // As wide as the text wants, up to the screen, and as tall as it
            // then wraps to: a long warning must be read whole.
            let width = (text.chars().count() as u16 + 6)
                .max(30)
                .min(area.width.saturating_sub(4).max(30));
            let inner = (width as usize).saturating_sub(2).max(1);
            let lines = text.chars().count().div_ceil(inner).max(1) as u16;
            let r = centered(area, width, lines + 2);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(text.as_str())
                    .wrap(Wrap { trim: false })
                    .block(
                        Block::new()
                            .borders(Borders::ALL)
                            .border_style(Style::new().fg(Color::Yellow)),
                    ),
                r,
            );
        }
        Modal::EditItem {
            id, area: editor, ..
        } => {
            let r = centered(
                area,
                f.area().width.saturating_sub(8).min(90),
                f.area().height.saturating_sub(6).min(18),
            );
            f.render_widget(Clear, r);
            let (line, col) = editor.position();
            let mut lines: Vec<String> = editor.value().split('\n').map(String::from).collect();
            if let Some(l) = lines.get_mut(line) {
                let at = l.char_indices().nth(col).map_or(l.len(), |(i, _)| i);
                l.insert(at, '▏');
            }
            f.render_widget(
                Paragraph::new(lines.join("\n")).block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_style(accent())
                        .title(if id.is_some() {
                            " Edit question "
                        } else {
                            " New question "
                        })
                        .title_bottom(" Ctrl-S save · Esc cancel "),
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
    let notes_mode = matches!(p.mode, crate::picker::PickMode::Notes(_));
    let kinds = if p.show_all {
        "all files"
    } else if notes_mode {
        "md txt pdf docx html epub png jpg"
    } else {
        ".meno .txt .csv .tsv"
    };
    let heading = match &p.mode {
        crate::picker::PickMode::Decks => "Import deck".to_string(),
        crate::picker::PickMode::Notes(crate::picker::NotesTarget::New(name)) => {
            format!("Notes for new deck \"{name}\"")
        }
        crate::picker::PickMode::Notes(crate::picker::NotesTarget::Deck(_)) => {
            "Add notes".to_string()
        }
        crate::picker::PickMode::Folder(_) => "Save the export in".to_string(),
    };
    let block = Block::new()
        .borders(Borders::ALL)
        .border_style(accent())
        .title(format!(" {heading} · {dir} "))
        .title_bottom(format!(
            " showing {kinds}{} ",
            if p.picked.is_empty() {
                String::new()
            } else {
                format!(" · {} ticked: Enter adds them", p.picked.len())
            }
        ));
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
                let mark = if p.picked.contains(&e.path) {
                    "[x] "
                } else if notes_mode {
                    "[ ] "
                } else {
                    ""
                };
                ListItem::new(Line::from(format!("{mark}{}", e.name)))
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
            if notes_mode {
                "No note files here. Tab shows all files; ← goes up."
            } else {
                "No deck files here. Tab shows all files; ← goes up."
            }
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
        None if notes_mode => Line::from(Span::styled(
            " Enter on a file adds it; Ctrl-D adds the whole folder (this one, or the highlighted one).",
            dim(),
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
