//! The settings page.

use super::*;

pub fn conn_fragment(status: Option<&str>, running: bool) -> String {
    let poll = if running {
        r##" hx-get="/settings/conn" hx-trigger="every 1s" hx-swap="outerHTML""##
    } else {
        ""
    };
    let text = match (status, running) {
        (Some(s), _) => esc(s),
        (None, true) => r#"<span class="spin">⠿</span> Testing…"#.into(),
        (None, false) => String::new(),
    };
    format!(r#"<span id="conn" class="dim"{poll}>{text}</span>"#)
}

/// A setting chosen by ticking options: a check box each, under the label.
///
/// The hidden empty field is always sent, so the save can tell "nothing
/// ticked" from "this field was not on the form" (when the options could not
/// be listed, there are no boxes and no hidden field, and the value is left
/// alone).
fn picks_field(
    b: &mut String,
    s: &settings::Setting,
    cfg: &Config,
    options: Result<Vec<settings::Pick>, String>,
) {
    let k = s.key();
    let _ = write!(b, r#"<label class="set">{}</label>"#, esc(s.label));
    match options {
        Ok(options) => {
            let _ = write!(
                b,
                r#"<div class="picks"><input type="hidden" name="{k}" value="">"#
            );
            for o in options {
                let _ = write!(
                    b,
                    r#"<label class="pick"><input type="checkbox" name="{k}" value="{}" {}> {}</label>"#,
                    esc(&o.value),
                    if o.on { "checked" } else { "" },
                    esc(&o.label)
                );
            }
            b.push_str("</div>");
        }
        Err(why) => {
            let _ = write!(
                b,
                r#"<p class="warn">Cannot list the choices: {}. Now: {}.</p>"#,
                esc(&why),
                esc(&s.shown(cfg))
            );
        }
    }
    let _ = write!(b, r#"<small class="help">{}</small>"#, esc(s.help));
}

pub fn settings(cfg: &Config, conn: &str, notice: Option<Notice>) -> String {
    let mut b =
        String::from(r#"<h1>Settings</h1><form method="post" action="/settings" class="card">"#);
    let mut section = "";
    for s in settings::all() {
        let k = s.key();
        if s.section != section {
            section = s.section;
            let _ = write!(b, "<h2>{}</h2>", esc(section));
        }
        if let Some(options) = s.options(cfg) {
            picks_field(&mut b, s, cfg, options);
        } else if s.secret {
            let _ = write!(
                b,
                r#"<label class="set" for="{k}">{}</label><input id="{k}" type="password" name="{k}" placeholder="{}" autocomplete="off"><small class="help">{} Leave blank to keep the current key.</small>"#,
                esc(s.label),
                if s.get(cfg).is_empty() {
                    "not set"
                } else {
                    "set"
                },
                esc(s.help)
            );
        } else {
            let _ = write!(
                b,
                r#"<label class="set" for="{k}">{}</label><input id="{k}" type="text" name="{k}" value="{}"><small class="help">{}</small>"#,
                esc(s.label),
                esc(&s.get(cfg)),
                esc(s.help)
            );
        }
    }
    b.push_str(r##"<div class="row"><button class="primary">Save</button><button type="submit" formaction="/settings/test" hx-post="/settings/test" hx-target="#conn" hx-swap="outerHTML" formnovalidate>Test connection</button>"##);
    b.push_str(conn);
    b.push_str("</div></form>");
    layout("Settings", notice, true, &b)
}
