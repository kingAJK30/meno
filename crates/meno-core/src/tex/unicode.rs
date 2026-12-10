//! Math for people: symbols, superscripts, vulgar fractions.

use super::print::Style;
use super::tables::{Symbol, BLACKBOARD, SUB, SUP, VULGAR};

pub(super) struct Unicode;

impl Unicode {
    /// Put brackets round an argument that is more than one plain word.
    fn wrap(&self, s: &str) -> String {
        if s.chars().count() > 1 && s.chars().any(|c| !c.is_alphanumeric()) {
            format!("({s})")
        } else {
            s.to_string()
        }
    }
}

impl Style for Unicode {
    fn minus(&self) -> char {
        '−'
    }

    fn prime(&self) -> &'static str {
        "′"
    }

    fn symbol(&self, s: &Symbol) -> &'static str {
        s.1
    }

    fn script(&self, body: &str, sup: bool) -> String {
        if body.is_empty() {
            return String::new();
        }
        let marker = if sup { '^' } else { '_' };
        let table = if sup { SUP } else { SUB };
        let mapped: Option<String> = body
            .chars()
            .map(|c| match c {
                '−' => table.iter().find(|(p, _)| *p == '-').map(|(_, u)| *u),
                '∘' if sup => Some('°'),
                '′' if sup => Some('′'),
                c => table
                    .iter()
                    .find(|(p, u)| *p == c || *u == c)
                    .map(|(_, u)| *u),
            })
            .collect();
        match mapped {
            Some(m) => m,
            // No Unicode form for some character: say it plainly instead.
            None if body.chars().count() == 1 => format!("{marker}{body}"),
            None => format!("{marker}({body})"),
        }
    }

    fn fraction(&self, num: &str, den: &str) -> String {
        if let Some((_, _, v)) = VULGAR.iter().find(|(n, d, _)| *n == num && *d == den) {
            return v.to_string();
        }
        let wrap = |s: &str| {
            if s.chars().count() > 1 && s.chars().any(|c| " +−-*×·/=".contains(c)) {
                format!("({s})")
            } else {
                s.to_string()
            }
        };
        format!("{}/{}", wrap(num), wrap(den))
    }

    fn sqrt(&self, index: Option<&str>, body: &str) -> String {
        let radical = match index {
            None | Some("2") => "√".to_string(),
            Some("3") => "∛".to_string(),
            Some("4") => "∜".to_string(),
            Some(n) => format!("{}√", self.script(n, true)),
        };
        format!("{radical}{}", self.wrap(body))
    }

    fn accent(&self, _name: &str, mark: char, body: &str) -> String {
        format!("{body}{mark}")
    }

    fn blackboard(&self, body: &str) -> String {
        body.chars()
            .map(|c| {
                BLACKBOARD
                    .iter()
                    .find(|(k, _)| *k == c)
                    .map_or(c.to_string(), |(_, v)| v.to_string())
            })
            .collect()
    }

    fn tight_spacing(&self) -> bool {
        true
    }

    fn pad_display_math(&self) -> bool {
        true
    }
}
