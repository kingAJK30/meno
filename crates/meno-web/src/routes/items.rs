//! Questions: edit and delete.

use super::*;

/// The edit page. `?run=ID` says the question is being edited from a study
/// session, which Save and Cancel return to.
pub(super) async fn edit_form(
    State(s): State<Shared>,
    Path(id): Path<i64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    s.with(move |i| match i.store.item(id) {
        Ok(Some(item)) => {
            let text = meno_core::format::write_item(&item.draft);
            let run = q.get("run").map(String::as_str).filter(|r| !r.is_empty());
            page(view::edit_item(&item, &text, run, i.notice.take()))
        }
        Ok(None) => to("/"),
        Err(e) => fail(e),
    })
    .await
}

pub(super) async fn edit_save(
    State(s): State<Shared>,
    Path(id): Path<i64>,
    Form(f): Form<TextForm>,
) -> Response {
    s.with(move |i| {
        let Ok(Some(item)) = i.store.item(id) else {
            return to("/");
        };
        let run = f.run.clone().filter(|r| !r.is_empty());
        let (back, again) = match &run {
            Some(r) => (format!("/run/{r}"), format!("/items/{id}/edit?run={r}")),
            None => (
                format!("/decks/{}", item.deck_id),
                format!("/items/{id}/edit"),
            ),
        };
        let draft = match parse_deck(&f.text) {
            Ok(mut d) if d.items.len() == 1 => d.items.remove(0),
            Ok(_) => {
                i.notify("Edit one question at a time", true);
                return to(again);
            }
            Err(e) => {
                i.notify(format!("Could not read that: {e}"), true);
                return to(again);
            }
        };
        match i.store.update_item(id, &draft) {
            Ok(()) => {
                if let Some(r) = &run {
                    i.item_edited(r, id, draft);
                }
                i.notify("Question saved", false)
            }
            Err(e) => i.notify(meno_core::friendly::save_problem(&e), true),
        }
        to(back)
    })
    .await
}

pub(super) async fn delete_item(State(s): State<Shared>, Path(id): Path<i64>) -> Response {
    s.with(move |i| match i.store.item(id) {
        Ok(Some(item)) => {
            if let Err(e) = i.store.delete_item(id) {
                i.notify(e.to_string(), true);
            }
            to(format!("/decks/{}", item.deck_id))
        }
        Ok(None) => to("/"),
        Err(e) => fail(e),
    })
    .await
}
