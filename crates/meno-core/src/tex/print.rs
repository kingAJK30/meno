//! Turning the parsed tree into text. One traversal; everything that differs
//! between display and grading lives in a [`Style`].

use super::parse::{parse, Node};
use super::tables::{Symbol, BIG_OPERATORS, LETTER_LIKE};

/// How math is written out.
pub(super) trait Style {
    fn minus(&self) -> char;
    fn prime(&self) -> &'static str;
    fn symbol(&self, s: &Symbol) -> &'static str;
    /// `body` is already rendered.
    fn script(&self, body: &str, sup: bool) -> String;
    fn fraction(&self, num: &str, den: &str) -> String;
    fn sqrt(&self, index: Option<&str>, body: &str) -> String;
    fn accent(&self, name: &str, mark: char, body: &str) -> String;
    fn blackboard(&self, body: &str) -> String;
    /// Adjacent letters and digits lose the space between them, as in TeX.
    fn tight_spacing(&self) -> bool;
    /// Display math (`$$…$$`) stands apart from the text around it.
    fn pad_display_math(&self) -> bool;
}

/// Math source to text in the given style.
pub(super) fn render_math<S: Style>(src: &str, style: &S) -> String {
    tidy(&render(&parse(src), style))
}

/// Collapse runs of spaces (keeping line breaks) and close up bracket padding.
fn tidy(s: &str) -> String {
    let mut out = s
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n");
    for (from, to) in [
        ("( ", "("),
        (" )", ")"),
        ("[ ", "["),
        (" ]", "]"),
        ("⟨ ", "⟨"),
        (" ⟩", "⟩"),
        ("⌊ ", "⌊"),
        (" ⌋", "⌋"),
        ("⌈ ", "⌈"),
        (" ⌉", "⌉"),
    ] {
        out = out.replace(from, to);
    }
    out.trim().to_string()
}

fn next_after(nodes: &[Node], from: usize) -> Option<&Node> {
    nodes[from..].iter().find(|n| !matches!(n, Node::Space))
}

/// Does this node begin a "word", so that a named operator before it needs a space?
fn starts_word(next: Option<&Node>) -> bool {
    match next {
        None => false,
        Some(Node::Char(c)) => c.is_alphanumeric(),
        Some(
            Node::Sup(_)
            | Node::Sub(_)
            | Node::Tie
            | Node::Prime
            | Node::LineBreak
            | Node::RowBreak
            | Node::CellBreak
            | Node::Space,
        ) => false,
        Some(_) => true,
    }
}

fn render<S: Style>(nodes: &[Node], st: &S) -> String {
    let mut out = String::new();
    // After ∑ ∫ and friends (and their limits) a space is kept: TeX adds one.
    let mut after_big_op = false;
    for (i, node) in nodes.iter().enumerate() {
        let next = next_after(nodes, i + 1);
        match node {
            Node::Space => {
                let prev = out.chars().last();
                let tight = st.tight_spacing()
                    && !after_big_op
                    && prev.is_some_and(|p| p.is_alphanumeric() || LETTER_LIKE.contains(p))
                    && matches!(next, Some(Node::Char(c)) if c.is_alphanumeric());
                if !tight && !out.is_empty() && !out.ends_with([' ', '\n']) {
                    out.push(' ');
                }
                continue; // does not change what a following script attaches to
            }
            Node::Sup(_) | Node::Sub(_) | Node::Prime | Node::Tie => {}
            Node::Symbol(s) => after_big_op = BIG_OPERATORS.contains(&s.0),
            _ => after_big_op = false,
        }
        out.push_str(&render_node(node, next, st));
    }
    out
}

fn arg<S: Style>(nodes: &[Node], st: &S) -> String {
    render(nodes, st).trim().to_string()
}

fn render_node<S: Style>(node: &Node, next: Option<&Node>, st: &S) -> String {
    match node {
        Node::Char('-') => st.minus().to_string(),
        Node::Char(c) => c.to_string(),
        Node::Space => String::new(), // handled in `render`, where the neighbours are known
        Node::Tie => " ".into(),
        Node::Prime => st.prime().into(),
        Node::Symbol(s) => st.symbol(s).into(),
        Node::Operator(name) => {
            if starts_word(next) {
                format!("{name} ")
            } else {
                name.to_string()
            }
        }
        Node::Unknown(name) => {
            if starts_word(next) {
                format!("\\{name} ")
            } else {
                format!("\\{name}")
            }
        }
        Node::Group(inner) => render(inner, st),
        Node::Sup(body) => st.script(&arg(body, st), true),
        Node::Sub(body) => st.script(&arg(body, st), false),
        Node::Frac(n, d) => st.fraction(&arg(n, st), &arg(d, st)),
        Node::Binom(n, k) => format!("C({}, {})", arg(n, st), arg(k, st)),
        Node::Sqrt { index, body } => st.sqrt(index.as_deref(), &arg(body, st)),
        Node::Accent { name, mark, body } => st.accent(name, *mark, &arg(body, st)),
        Node::Blackboard(body) => st.blackboard(&arg(body, st)),
        Node::Text(s) => s.clone(),
        Node::Env { name, rows } => environment(name, rows, st),
        Node::LineBreak | Node::RowBreak => "\n".into(),
        Node::CellBreak => " ".into(),
    }
}

/// Matrices and friends, laid out on one line (`(a b; c d)`) since a terminal has no grid.
fn environment<S: Style>(name: &str, rows: &[Vec<Vec<Node>>], st: &S) -> String {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|cell| {
                    render(cell, st)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
        })
        .filter(|r: &Vec<String>| r.iter().any(|c| !c.is_empty()))
        .collect();
    let join = |cell_sep: &str, row_sep: &str| {
        rows.iter()
            .map(|r| r.join(cell_sep))
            .collect::<Vec<_>>()
            .join(row_sep)
    };
    match name {
        "pmatrix" => format!("({})", join(" ", "; ")),
        "bmatrix" | "matrix" | "smallmatrix" | "array" => format!("[{}]", join(" ", "; ")),
        "vmatrix" => format!("|{}|", join(" ", "; ")),
        "Vmatrix" => format!("‖{}‖", join(" ", "; ")),
        "cases" => format!("{{{}}}", join(", ", "; ")),
        _ => join(" ", "\n"),
    }
}
