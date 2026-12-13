//! The settings page and the connection test.

use super::*;

pub(super) fn conn(i: &crate::state::Inner) -> String {
    view::conn_fragment(i.conn_status.as_deref(), i.running_jobs() > 0)
}

pub(super) async fn settings_page(State(s): State<Shared>) -> Response {
    s.with(|i| {
        let c = conn(i);
        page(view::settings(&i.cfg, &c, i.notice.take()))
    })
    .await
}

pub(super) async fn settings_save(
    State(s): State<Shared>,
    Form(f): Form<Vec<(String, String)>>,
) -> Response {
    s.with(move |i| {
        let mut draft = i.cfg.clone();
        let errors = settings::apply_posted(&mut draft, &f);
        if !errors.is_empty() {
            let notice = crate::state::Notice {
                text: errors.join(". "),
                error: true,
            };
            let c = conn(i);
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                page(view::settings(&draft, &c, Some(notice))),
            )
                .into_response();
        }
        let saved = settings::save(&draft, i.config_path.as_deref());
        i.set_config(draft);
        match saved {
            settings::Saved::Failed(e) => {
                i.notify(format!("Applied for now, but not saved: {e}"), true)
            }
            settings::Saved::SessionOnly => i.notify(
                "Changed for this session; your config is managed by Nix",
                false,
            ),
            _ => i.notify("Settings saved", false),
        }
        to("/settings")
    })
    .await
}

pub(super) async fn settings_test(State(s): State<Shared>, h: HeaderMap) -> Response {
    s.with(move |i| {
        i.test_connection();
        if htmx(&h) {
            page(conn(i))
        } else {
            to("/settings")
        }
    })
    .await
}

pub(super) async fn settings_conn(State(s): State<Shared>) -> Response {
    s.with(|i| page(conn(i))).await
}
