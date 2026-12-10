//! Math as a person would type it, for comparing answers: no added
//! punctuation, no Unicode, `x^2` and `1/2` and `sqrt(x)`.

use super::print::Style;
use super::tables::Symbol;

pub(super) struct Plain;

impl Style for Plain {
    fn minus(&self) -> char {
        '-'
    }

    fn prime(&self) -> &'static str {
        "'"
    }

    fn symbol(&self, s: &Symbol) -> &'static str {
        s.2
    }

    fn script(&self, body: &str, sup: bool) -> String {
        if body.is_empty() {
            return String::new();
        }
        format!("{}{body}", if sup { '^' } else { '_' })
    }

    fn fraction(&self, num: &str, den: &str) -> String {
        format!("{num}/{den}")
    }

    fn sqrt(&self, index: Option<&str>, body: &str) -> String {
        match index {
            Some(n) => format!("root({n})({body})"),
            None => format!("sqrt({body})"),
        }
    }

    fn accent(&self, name: &str, _mark: char, body: &str) -> String {
        format!("{name}({body})")
    }

    fn blackboard(&self, body: &str) -> String {
        body.to_string()
    }

    // "pi" and "r" must stay two words.
    fn tight_spacing(&self) -> bool {
        false
    }

    fn pad_display_math(&self) -> bool {
        false
    }
}
