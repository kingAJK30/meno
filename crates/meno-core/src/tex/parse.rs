//! TeX math to a small tree. Parsing knows nothing about how the result is
//! shown; `print` does that, once for Unicode and once for plain text.

use super::tables::{Symbol, ACCENTS, OPERATORS, SYMBOLS};

pub(super) enum Node {
    /// A literal character: letters, digits, operators, punctuation.
    Char(char),
    /// Whitespace in the source (TeX mostly ignores it; the printer decides).
    Space,
    /// `~`: a space that always shows.
    Tie,
    /// `'`
    Prime,
    Symbol(&'static Symbol),
    /// `\sin`, `\lim` and friends, printed upright.
    Operator(&'static str),
    /// A command we do not know, shown as written so nothing disappears.
    Unknown(String),
    /// `{…}`, and commands like `\mathbf{…}` that only group.
    Group(Vec<Node>),
    Sup(Vec<Node>),
    Sub(Vec<Node>),
    Frac(Vec<Node>, Vec<Node>),
    Binom(Vec<Node>, Vec<Node>),
    Sqrt {
        index: Option<String>,
        body: Vec<Node>,
    },
    Accent {
        name: &'static str,
        mark: char,
        body: Vec<Node>,
    },
    Blackboard(Vec<Node>),
    /// `\text{…}`: taken verbatim.
    Text(String),
    /// `\begin{…}…\end{…}`: rows of cells.
    Env {
        name: String,
        rows: Vec<Vec<Vec<Node>>>,
    },
    /// `\\` outside an environment.
    LineBreak,
    /// `\\` and `&` inside an environment's body; consumed when it is split into rows.
    RowBreak,
    CellBreak,
}

pub(super) fn parse(src: &str) -> Vec<Node> {
    Parser::new(src, false).seq(None)
}

struct Parser {
    c: Vec<char>,
    i: usize,
    /// Inside `\begin…\end`, where `&` and `\\` separate cells and rows.
    in_env: bool,
}

fn trim_spaces(mut nodes: Vec<Node>) -> Vec<Node> {
    while matches!(nodes.last(), Some(Node::Space)) {
        nodes.pop();
    }
    let lead = nodes
        .iter()
        .take_while(|n| matches!(n, Node::Space))
        .count();
    nodes.drain(..lead);
    nodes
}

impl Parser {
    fn new(src: &str, in_env: bool) -> Self {
        Parser {
            c: src.chars().collect(),
            i: 0,
            in_env,
        }
    }

    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    /// Parse until `stop` (not consumed) or the end.
    fn seq(&mut self, stop: Option<char>) -> Vec<Node> {
        let mut out = Vec::new();
        while let Some(ch) = self.peek() {
            if Some(ch) == stop {
                break;
            }
            self.i += 1;
            out.push(match ch {
                '{' => {
                    let inner = self.seq(Some('}'));
                    self.i += 1; // the closing brace
                    Node::Group(inner)
                }
                '}' => continue,
                '^' => Node::Sup(self.arg()),
                '_' => Node::Sub(self.arg()),
                '\\' => self.command(),
                '\'' => Node::Prime,
                '~' => Node::Tie,
                '&' if self.in_env => Node::CellBreak,
                c if c.is_whitespace() => Node::Space,
                c => Node::Char(c),
            });
        }
        out
    }

    /// One argument: a `{group}`, a command, or a single character.
    fn arg(&mut self) -> Vec<Node> {
        self.skip_spaces();
        match self.peek() {
            None => vec![],
            Some('{') => {
                self.i += 1;
                let inner = self.seq(Some('}'));
                self.i += 1;
                trim_spaces(inner)
            }
            Some('\\') => {
                self.i += 1;
                vec![self.command()]
            }
            Some(c) => {
                self.i += 1;
                vec![Node::Char(c)]
            }
        }
    }

    /// An argument taken verbatim, for `\text{…}`.
    fn raw_arg(&mut self) -> String {
        self.skip_spaces();
        if self.peek() != Some('{') {
            return self
                .arg()
                .iter()
                .filter_map(|n| {
                    if let Node::Char(c) = n {
                        Some(*c)
                    } else {
                        None
                    }
                })
                .collect();
        }
        self.i += 1;
        let mut depth = 1;
        let mut s = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            s.push(c);
        }
        s
    }

    fn command(&mut self) -> Node {
        let Some(first) = self.peek() else {
            return Node::Char('\\');
        };
        let name: String = if first.is_ascii_alphabetic() {
            let mut n = String::new();
            while let Some(c) = self.peek().filter(|c| c.is_ascii_alphabetic()) {
                n.push(c);
                self.i += 1;
            }
            n
        } else {
            self.i += 1;
            first.to_string()
        };
        match name.as_str() {
            "\\" => {
                return if self.in_env {
                    Node::RowBreak
                } else {
                    Node::LineBreak
                }
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => return Node::Frac(self.arg(), self.arg()),
            "binom" | "dbinom" | "tbinom" => return Node::Binom(self.arg(), self.arg()),
            "sqrt" => return self.sqrt(),
            "text" | "textrm" | "textbf" | "textit" | "textsf" | "texttt" | "mbox" | "hbox" => {
                return Node::Text(self.raw_arg())
            }
            "mathbb" => return Node::Blackboard(self.arg()),
            // Commands that only change how the next thing looks.
            "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathscr"
            | "mathfrak" | "boldsymbol" | "bm" | "operatorname" | "mathop" | "mathrel"
            | "mathbin" | "mathord" | "overbrace" | "underbrace" | "underline" | "phantom"
            | "vphantom" | "hphantom" | "not" => return Node::Group(self.arg()),
            "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits" => {
                return Node::Group(vec![])
            }
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" => {
                if self.peek() == Some('.') {
                    self.i += 1; // `\left.` is an invisible delimiter
                }
                return Node::Group(vec![]);
            }
            "stackrel" | "overset" | "underset" => {
                let _label = self.arg();
                return Node::Group(self.arg());
            }
            "begin" => return self.environment(),
            "end" => {
                let _ = self.raw_arg();
                return Node::Group(vec![]);
            }
            _ => {}
        }
        if let Some((n, mark)) = ACCENTS.iter().find(|(n, _)| *n == name) {
            return Node::Accent {
                name: n,
                mark: *mark,
                body: self.arg(),
            };
        }
        if let Some(op) = OPERATORS.iter().find(|o| **o == name) {
            return Node::Operator(op);
        }
        if let Some(sym) = SYMBOLS.iter().find(|s| s.0 == name) {
            return Node::Symbol(sym);
        }
        Node::Unknown(name)
    }

    fn sqrt(&mut self) -> Node {
        self.skip_spaces();
        let mut index = None;
        if self.peek() == Some('[') {
            self.i += 1;
            let mut s = String::new();
            while let Some(c) = self.peek() {
                self.i += 1;
                if c == ']' {
                    break;
                }
                s.push(c);
            }
            index = Some(s.trim().to_string());
        }
        Node::Sqrt {
            index,
            body: self.arg(),
        }
    }

    fn environment(&mut self) -> Node {
        let name = self.raw_arg();
        if name == "array" {
            let _column_spec = self.raw_arg();
        }
        let end: Vec<char> = format!("\\end{{{name}}}").chars().collect();
        let stop = (self.i..self.c.len())
            .find(|&j| self.c[j..].starts_with(&end))
            .unwrap_or(self.c.len());
        let body: String = self.c[self.i..stop].iter().collect();
        self.i = (stop + end.len()).min(self.c.len());
        let nodes = Parser::new(&body, true).seq(None);
        Node::Env {
            name,
            rows: split_rows(nodes),
        }
    }
}

/// Cut an environment's body at its row and cell breaks.
fn split_rows(nodes: Vec<Node>) -> Vec<Vec<Vec<Node>>> {
    let mut rows = vec![vec![vec![]]];
    for node in nodes {
        match node {
            Node::RowBreak => rows.push(vec![vec![]]),
            Node::CellBreak => rows.last_mut().expect("always one row").push(vec![]),
            n => rows
                .last_mut()
                .expect("always one row")
                .last_mut()
                .expect("always one cell")
                .push(n),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environments_split_into_rows_and_cells_without_in_band_markers() {
        let nodes = parse(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
        let [Node::Env { name, rows }] = nodes.as_slice() else {
            panic!("expected one environment")
        };
        assert_eq!(name, "pmatrix");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.len() == 2), "two cells in each row");
    }

    #[test]
    fn an_ampersand_outside_an_environment_is_just_a_character() {
        let nodes = parse("a & b");
        assert!(nodes.iter().any(|n| matches!(n, Node::Char('&'))));
        assert!(!nodes.iter().any(|n| matches!(n, Node::CellBreak)));
    }

    #[test]
    fn commands_become_typed_nodes() {
        assert!(matches!(parse(r"\frac{1}{2}").as_slice(), [Node::Frac(..)]));
        assert!(
            matches!(parse(r"\sqrt[3]{8}").as_slice(), [Node::Sqrt { index: Some(i), .. }] if i == "3")
        );
        assert!(matches!(parse(r"\sin").as_slice(), [Node::Operator("sin")]));
        assert!(matches!(parse(r"\alpha").as_slice(), [Node::Symbol(_)]));
        assert!(
            matches!(parse(r"\nosuchthing").as_slice(), [Node::Unknown(n)] if n == "nosuchthing")
        );
        assert!(matches!(
            parse(r"x^2_i").as_slice(),
            [Node::Char('x'), Node::Sup(_), Node::Sub(_)]
        ));
    }

    #[test]
    fn malformed_input_still_parses_to_something() {
        for src in [
            r"\frac{1}",
            r"\begin{pmatrix} a",
            r"{{{",
            r"}}}",
            r"\",
            r"x^",
            r"\end{x}",
            r"\sqrt[",
        ] {
            let _ = parse(src);
        }
    }
}
