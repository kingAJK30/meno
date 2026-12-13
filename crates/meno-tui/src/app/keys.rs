//! Key bindings as data: one table per screen says which keys do what. The
//! screen's handler looks keys up here and the footer is printed from the same
//! table, so a key cannot do something the footer does not say.

use meno_core::input::KeyCode;

/// One thing a screen can do, the keys that do it and how the footer names it.
pub struct Binding<A> {
    /// Every key that does it. Arrow-key and letter pairs (`↓` and `j`) are one binding.
    pub keys: &'static [KeyCode],
    /// How the footer writes the keys.
    pub shown: &'static str,
    pub label: &'static str,
    pub action: A,
}

/// The action bound to `code`, if any.
pub fn lookup<A: Copy>(table: &[Binding<A>], code: KeyCode) -> Option<A> {
    table
        .iter()
        .find(|b| b.keys.contains(&code))
        .map(|b| b.action)
}

/// The footer for one or more tables, in order. Bindings with no `shown` text
/// are repeats of one already shown.
pub fn footer<A>(tables: &[&[Binding<A>]]) -> String {
    tables
        .iter()
        .flat_map(|t| t.iter())
        .filter(|b| !b.shown.is_empty())
        .map(|b| format!("{} {}", b.shown, b.label))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Whether any binding in `table` uses this printable character.
#[cfg(test)]
pub fn binds_char<A>(table: &[Binding<A>], c: char) -> bool {
    table.iter().any(|b| b.keys.contains(&KeyCode::Char(c)))
}

/// Shorthand for a binding: `bind!([keys], "shown", "label", Action)`.
macro_rules! bind {
    ([$($k:expr),+], $shown:expr, $label:expr, $action:expr) => {
        $crate::app::keys::Binding {
            keys: &[$($k),+],
            shown: $shown,
            label: $label,
            action: $action,
        }
    };
}
pub(crate) use bind;
