//! TeX math for a terminal.
//!
//! A terminal cannot typeset, so math is approximated in Unicode: `\frac{1}{2}`
//! becomes ½, `x^2` becomes x², `\sqrt{x}` becomes √x, and Greek letters,
//! operators and arrows become their symbols. What has no Unicode form falls
//! back to a readable one (`x^(n+1)`). The TeX source is always what is
//! stored; only display (and grading) go through this module.
//!
//! Math is recognised between `$…$`, `$$…$$`, `\(…\)` and `\[…\]`. A dollar
//! sign is only an opener when followed by a non-space and only a closer when
//! preceded by a non-space and not followed by a digit, so prose such as
//! "between $5 and $10" is left alone. `\$` is a literal dollar.

/// How to render.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// For people: symbols, superscripts, vulgar fractions.
    Unicode,
    /// For comparing typed answers: ASCII-ish, no added punctuation.
    Plain,
}

/// A piece of text, either prose or math.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Math { src: String, display: bool },
}

fn find_seq(chars: &[char], from: usize, seq: &[char]) -> Option<usize> {
    (from..chars.len().saturating_sub(seq.len() - 1)).find(|&j| chars[j..].starts_with(seq))
}

/// Where an inline `$` opened at `i` closes, if it does.
fn inline_close(chars: &[char], i: usize) -> Option<usize> {
    if i + 1 >= chars.len() || chars[i + 1].is_whitespace() {
        return None;
    }
    let mut j = i + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' => j += 1, // skip the escaped character
            '\n' if chars.get(j + 1) == Some(&'\n') => return None,
            '$' => {
                let ok = j > i + 1
                    && !chars[j - 1].is_whitespace()
                    && !chars.get(j + 1).is_some_and(|c| c.is_ascii_digit());
                return ok.then_some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Split text into prose and math spans.
pub fn spans(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<Span>| {
        if !buf.is_empty() {
            out.push(Span::Text(std::mem::take(buf)));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => {
                    buf.push('$');
                    i += 2;
                    continue;
                }
                '(' | '[' => {
                    let (close, display) = if chars[i + 1] == '(' {
                        (['\\', ')'], false)
                    } else {
                        (['\\', ']'], true)
                    };
                    if let Some(j) = find_seq(&chars, i + 2, &close) {
                        flush(&mut buf, &mut out);
                        out.push(Span::Math {
                            src: chars[i + 2..j].iter().collect(),
                            display,
                        });
                        i = j + 2;
                        continue;
                    }
                }
                _ => {}
            }
        }
        if c == '$' {
            if chars.get(i + 1) == Some(&'$') {
                if let Some(j) = find_seq(&chars, i + 2, &['$', '$']) {
                    flush(&mut buf, &mut out);
                    out.push(Span::Math {
                        src: chars[i + 2..j].iter().collect(),
                        display: true,
                    });
                    i = j + 2;
                    continue;
                }
            } else if let Some(j) = inline_close(&chars, i) {
                flush(&mut buf, &mut out);
                out.push(Span::Math {
                    src: chars[i + 1..j].iter().collect(),
                    display: false,
                });
                i = j + 1;
                continue;
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}

/// True if the text contains any math.
pub fn has_math(text: &str) -> bool {
    spans(text).iter().any(|s| matches!(s, Span::Math { .. }))
}

fn render_with(text: &str, mode: Mode) -> String {
    if !text.contains('$') && !text.contains('\\') {
        return text.to_string();
    }
    spans(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => t,
            Span::Math { src, display } => {
                let m = Conv::new(&src, mode).run();
                if display && mode == Mode::Unicode {
                    format!(" {m} ")
                } else {
                    m
                }
            }
        })
        .collect()
}

/// Render for display: math becomes Unicode.
pub fn render(text: &str) -> String {
    render_with(text, Mode::Unicode)
}

/// Render for comparing answers: math becomes plain text.
pub fn render_plain(text: &str) -> String {
    render_with(text, Mode::Plain)
}

/// Convert `$…$` to Anki's `\(…\)` and `$$…$$` to `\[…\]`, which Anki renders itself.
pub fn to_anki_math(text: &str) -> String {
    if !text.contains('$') && !text.contains('\\') {
        return text.to_string();
    }
    spans(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => t,
            Span::Math {
                src,
                display: false,
            } => format!("\\({src}\\)"),
            Span::Math { src, display: true } => format!("\\[{src}\\]"),
        })
        .collect()
}

/// A plain ASCII stand-in for a Unicode math character that people type
/// differently (superscripts, Greek letters, √), so `x²` and `x^2` compare equal.
pub fn fold_for_grading(c: char) -> Option<String> {
    if let Some(p) = SUP
        .iter()
        .chain(SUB.iter())
        .find(|(_, u)| *u == c)
        .map(|(p, _)| *p)
    {
        return Some(p.to_string());
    }
    if let Some((name, _, _)) = SYMBOLS
        .iter()
        .find(|(_, u, _)| u.chars().eq([c]))
        .filter(|(n, _, _)| GREEK.contains(n))
    {
        // A trailing space keeps "πr" two words, like "pi r".
        return Some(format!("{name} "));
    }
    match c {
        '√' => Some("sqrt ".into()),
        '∞' => Some("inf".into()),
        '−' => Some("-".into()),
        _ => None,
    }
}

// -------------------------------------------------------------- tables

const GREEK: &[&str] = &[
    "alpha",
    "beta",
    "gamma",
    "delta",
    "epsilon",
    "varepsilon",
    "zeta",
    "eta",
    "theta",
    "vartheta",
    "iota",
    "kappa",
    "lambda",
    "mu",
    "nu",
    "xi",
    "pi",
    "rho",
    "sigma",
    "tau",
    "upsilon",
    "phi",
    "varphi",
    "chi",
    "psi",
    "omega",
    "Gamma",
    "Delta",
    "Theta",
    "Lambda",
    "Xi",
    "Pi",
    "Sigma",
    "Phi",
    "Psi",
    "Omega",
];

/// (command, unicode, plain)
const SYMBOLS: &[(&str, &str, &str)] = &[
    ("alpha", "α", "alpha"),
    ("beta", "β", "beta"),
    ("gamma", "γ", "gamma"),
    ("delta", "δ", "delta"),
    ("epsilon", "ε", "epsilon"),
    ("varepsilon", "ε", "epsilon"),
    ("zeta", "ζ", "zeta"),
    ("eta", "η", "eta"),
    ("theta", "θ", "theta"),
    ("vartheta", "ϑ", "theta"),
    ("iota", "ι", "iota"),
    ("kappa", "κ", "kappa"),
    ("lambda", "λ", "lambda"),
    ("mu", "μ", "mu"),
    ("nu", "ν", "nu"),
    ("xi", "ξ", "xi"),
    ("pi", "π", "pi"),
    ("rho", "ρ", "rho"),
    ("sigma", "σ", "sigma"),
    ("tau", "τ", "tau"),
    ("upsilon", "υ", "upsilon"),
    ("phi", "φ", "phi"),
    ("varphi", "φ", "phi"),
    ("chi", "χ", "chi"),
    ("psi", "ψ", "psi"),
    ("omega", "ω", "omega"),
    ("Gamma", "Γ", "Gamma"),
    ("Delta", "Δ", "Delta"),
    ("Theta", "Θ", "Theta"),
    ("Lambda", "Λ", "Lambda"),
    ("Xi", "Ξ", "Xi"),
    ("Pi", "Π", "Pi"),
    ("Sigma", "Σ", "Sigma"),
    ("Phi", "Φ", "Phi"),
    ("Psi", "Ψ", "Psi"),
    ("Omega", "Ω", "Omega"),
    ("infty", "∞", "inf"),
    ("partial", "∂", "d"),
    ("nabla", "∇", "nabla"),
    ("pm", "±", "+-"),
    ("mp", "∓", "-+"),
    ("times", "×", "*"),
    ("div", "÷", "/"),
    ("cdot", "·", "*"),
    ("ast", "∗", "*"),
    ("star", "⋆", "*"),
    ("circ", "∘", "o"),
    ("bullet", "•", "*"),
    ("ldots", "…", "..."),
    ("dots", "…", "..."),
    ("cdots", "⋯", "..."),
    ("vdots", "⋮", "..."),
    ("ddots", "⋱", "..."),
    ("leq", "≤", "<="),
    ("le", "≤", "<="),
    ("geq", "≥", ">="),
    ("ge", "≥", ">="),
    ("neq", "≠", "!="),
    ("ne", "≠", "!="),
    ("approx", "≈", "~"),
    ("equiv", "≡", "=="),
    ("sim", "∼", "~"),
    ("simeq", "≃", "~"),
    ("cong", "≅", "~"),
    ("propto", "∝", "~"),
    ("ll", "≪", "<<"),
    ("gg", "≫", ">>"),
    ("in", "∈", "in"),
    ("notin", "∉", "notin"),
    ("ni", "∋", "ni"),
    ("subset", "⊂", "subset"),
    ("subseteq", "⊆", "subseteq"),
    ("supset", "⊃", "supset"),
    ("supseteq", "⊇", "supseteq"),
    ("cup", "∪", "union"),
    ("cap", "∩", "intersect"),
    ("setminus", "∖", "\\"),
    ("emptyset", "∅", "emptyset"),
    ("varnothing", "∅", "emptyset"),
    ("forall", "∀", "forall"),
    ("exists", "∃", "exists"),
    ("nexists", "∄", "nexists"),
    ("neg", "¬", "not"),
    ("lnot", "¬", "not"),
    ("land", "∧", "and"),
    ("wedge", "∧", "and"),
    ("lor", "∨", "or"),
    ("vee", "∨", "or"),
    ("oplus", "⊕", "+"),
    ("otimes", "⊗", "*"),
    ("to", "→", "->"),
    ("rightarrow", "→", "->"),
    ("leftarrow", "←", "<-"),
    ("gets", "←", "<-"),
    ("leftrightarrow", "↔", "<->"),
    ("Rightarrow", "⇒", "=>"),
    ("Leftarrow", "⇐", "<="),
    ("Leftrightarrow", "⇔", "<=>"),
    ("implies", "⟹", "=>"),
    ("impliedby", "⟸", "<="),
    ("iff", "⟺", "<=>"),
    ("mapsto", "↦", "->"),
    ("uparrow", "↑", "up"),
    ("downarrow", "↓", "down"),
    ("longrightarrow", "⟶", "->"),
    ("perp", "⊥", "perp"),
    ("parallel", "∥", "||"),
    ("angle", "∠", "angle"),
    ("triangle", "△", "triangle"),
    ("degree", "°", "deg"),
    ("prime", "′", "'"),
    ("hbar", "ℏ", "hbar"),
    ("ell", "ℓ", "l"),
    ("Re", "ℜ", "Re"),
    ("Im", "ℑ", "Im"),
    ("aleph", "ℵ", "aleph"),
    ("wp", "℘", "wp"),
    ("therefore", "∴", "therefore"),
    ("because", "∵", "because"),
    ("sum", "∑", "sum"),
    ("prod", "∏", "prod"),
    ("coprod", "∐", "coprod"),
    ("int", "∫", "int"),
    ("iint", "∬", "int"),
    ("iiint", "∭", "int"),
    ("oint", "∮", "int"),
    ("bigcup", "⋃", "union"),
    ("bigcap", "⋂", "intersect"),
    ("langle", "⟨", "<"),
    ("rangle", "⟩", ">"),
    ("lfloor", "⌊", "floor"),
    ("rfloor", "⌋", ""),
    ("lceil", "⌈", "ceil"),
    ("rceil", "⌉", ""),
    ("lbrace", "{", "{"),
    ("rbrace", "}", "}"),
    ("vert", "|", "|"),
    ("Vert", "‖", "||"),
    ("mid", "∣", "|"),
    ("backslash", "\\", "\\"),
    ("colon", ":", ":"),
    ("quad", "  ", " "),
    ("qquad", "    ", " "),
    ("textdegree", "°", "deg"),
    ("checkmark", "✓", "ok"),
    ("dagger", "†", "+"),
    ("S", "§", "S"),
    ("P", "¶", "P"),
    ("pounds", "£", "GBP"),
    ("euro", "€", "EUR"),
    ("%", "%", "%"),
    ("&", "&", "&"),
    ("#", "#", "#"),
    ("_", "_", "_"),
    ("$", "$", "$"),
    ("{", "{", "{"),
    ("}", "}", "}"),
    ("|", "‖", "||"),
    (",", " ", " "),
    (";", " ", " "),
    (":", " ", " "),
    (" ", " ", " "),
    ("!", "", ""),
    (">", " ", " "),
    ("<", "<", "<"),
];

/// Operator names that print upright without a backslash.
const OPERATORS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "coth", "log", "ln", "lg", "exp", "lim", "limsup", "liminf", "max", "min", "sup", "inf", "det",
    "dim", "ker", "gcd", "lcm", "deg", "arg", "Pr", "hom", "mod", "Tr", "tr", "rank", "sgn",
];

/// (plain char, superscript)
const SUP: &[(char, char)] = &[
    ('0', '⁰'),
    ('1', '¹'),
    ('2', '²'),
    ('3', '³'),
    ('4', '⁴'),
    ('5', '⁵'),
    ('6', '⁶'),
    ('7', '⁷'),
    ('8', '⁸'),
    ('9', '⁹'),
    ('+', '⁺'),
    ('-', '⁻'),
    ('=', '⁼'),
    ('(', '⁽'),
    (')', '⁾'),
    ('a', 'ᵃ'),
    ('b', 'ᵇ'),
    ('c', 'ᶜ'),
    ('d', 'ᵈ'),
    ('e', 'ᵉ'),
    ('f', 'ᶠ'),
    ('g', 'ᵍ'),
    ('h', 'ʰ'),
    ('i', 'ⁱ'),
    ('j', 'ʲ'),
    ('k', 'ᵏ'),
    ('l', 'ˡ'),
    ('m', 'ᵐ'),
    ('n', 'ⁿ'),
    ('o', 'ᵒ'),
    ('p', 'ᵖ'),
    ('r', 'ʳ'),
    ('s', 'ˢ'),
    ('t', 'ᵗ'),
    ('u', 'ᵘ'),
    ('v', 'ᵛ'),
    ('w', 'ʷ'),
    ('x', 'ˣ'),
    ('y', 'ʸ'),
    ('z', 'ᶻ'),
    ('A', 'ᴬ'),
    ('B', 'ᴮ'),
    ('D', 'ᴰ'),
    ('E', 'ᴱ'),
    ('G', 'ᴳ'),
    ('H', 'ᴴ'),
    ('I', 'ᴵ'),
    ('J', 'ᴶ'),
    ('K', 'ᴷ'),
    ('L', 'ᴸ'),
    ('M', 'ᴹ'),
    ('N', 'ᴺ'),
    ('O', 'ᴼ'),
    ('P', 'ᴾ'),
    ('R', 'ᴿ'),
    ('T', 'ᵀ'),
    ('U', 'ᵁ'),
    ('V', 'ⱽ'),
    ('W', 'ᵂ'),
];

const SUB: &[(char, char)] = &[
    ('0', '₀'),
    ('1', '₁'),
    ('2', '₂'),
    ('3', '₃'),
    ('4', '₄'),
    ('5', '₅'),
    ('6', '₆'),
    ('7', '₇'),
    ('8', '₈'),
    ('9', '₉'),
    ('+', '₊'),
    ('-', '₋'),
    ('=', '₌'),
    ('(', '₍'),
    (')', '₎'),
    ('a', 'ₐ'),
    ('e', 'ₑ'),
    ('h', 'ₕ'),
    ('i', 'ᵢ'),
    ('j', 'ⱼ'),
    ('k', 'ₖ'),
    ('l', 'ₗ'),
    ('m', 'ₘ'),
    ('n', 'ₙ'),
    ('o', 'ₒ'),
    ('p', 'ₚ'),
    ('r', 'ᵣ'),
    ('s', 'ₛ'),
    ('t', 'ₜ'),
    ('u', 'ᵤ'),
    ('v', 'ᵥ'),
    ('x', 'ₓ'),
];

const VULGAR: &[(&str, &str, &str)] = &[
    ("1", "2", "½"),
    ("1", "3", "⅓"),
    ("2", "3", "⅔"),
    ("1", "4", "¼"),
    ("3", "4", "¾"),
    ("1", "5", "⅕"),
    ("2", "5", "⅖"),
    ("3", "5", "⅗"),
    ("4", "5", "⅘"),
    ("1", "6", "⅙"),
    ("5", "6", "⅚"),
    ("1", "7", "⅐"),
    ("1", "8", "⅛"),
    ("3", "8", "⅜"),
    ("5", "8", "⅝"),
    ("7", "8", "⅞"),
    ("1", "9", "⅑"),
    ("1", "10", "⅒"),
];

const BLACKBOARD: &[(char, &str)] = &[
    ('R', "ℝ"),
    ('N', "ℕ"),
    ('Z', "ℤ"),
    ('Q', "ℚ"),
    ('C', "ℂ"),
    ('P', "ℙ"),
    ('H', "ℍ"),
    ('E', "𝔼"),
    ('1', "𝟙"),
];

/// (command, combining mark)
const ACCENTS: &[(&str, char)] = &[
    ("hat", '\u{302}'),
    ("widehat", '\u{302}'),
    ("tilde", '\u{303}'),
    ("widetilde", '\u{303}'),
    ("bar", '\u{304}'),
    ("overline", '\u{305}'),
    ("vec", '\u{20D7}'),
    ("overrightarrow", '\u{20D7}'),
    ("dot", '\u{307}'),
    ("ddot", '\u{308}'),
    ("acute", '\u{301}'),
    ("grave", '\u{300}'),
    ("check", '\u{30C}'),
    ("breve", '\u{306}'),
];

/// Symbols that bind to the variable after them, like letters do.
const LETTER_LIKE: &str = "∀∃∄∇∂∞ℏℓℵℝℕℤℚℂℙℍ";

const SEP_COL: char = '\u{1E}';
const SEP_ROW: char = '\u{1F}';

// -------------------------------------------------------------- converter

struct Conv {
    c: Vec<char>,
    i: usize,
    mode: Mode,
    in_env: usize,
}

impl Conv {
    fn new(src: &str, mode: Mode) -> Self {
        Conv {
            c: src.chars().collect(),
            i: 0,
            mode,
            in_env: 0,
        }
    }

    fn run(mut self) -> String {
        let s = self.seq(None);
        // Collapse runs of spaces but keep line breaks, then tidy the inside of brackets.
        let tidy = s
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n");
        let mut tidy = tidy;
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
            tidy = tidy.replace(from, to);
        }
        tidy.trim().to_string()
    }

    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    fn unicode(&self) -> bool {
        self.mode == Mode::Unicode
    }

    /// Render until `stop` (not consumed) or the end.
    fn seq(&mut self, stop: Option<char>) -> String {
        let mut out = String::new();
        // After ∑ ∫ and friends (and their limits) a space is kept: TeX adds one.
        let mut after_big_op = false;
        while let Some(ch) = self.peek() {
            if Some(ch) == stop {
                break;
            }
            self.i += 1;
            match ch {
                '{' => {
                    let inner = self.seq(Some('}'));
                    self.i += 1; // the closing brace
                    out.push_str(&inner);
                    after_big_op = false;
                }
                '}' => {}
                '^' => {
                    let a = self.arg();
                    out.push_str(&self.script(&a, true));
                }
                '_' => {
                    let a = self.arg();
                    out.push_str(&self.script(&a, false));
                }
                '\\' => {
                    let s = self.command();
                    after_big_op = matches!(
                        s.as_str(),
                        "∑" | "∏"
                            | "∐"
                            | "∫"
                            | "∬"
                            | "∭"
                            | "∮"
                            | "⋃"
                            | "⋂"
                            | "sum"
                            | "prod"
                            | "int"
                    );
                    out.push_str(&s);
                }
                '\'' => out.push(if self.unicode() { '′' } else { '\'' }),
                '-' => {
                    out.push(if self.unicode() { '−' } else { '-' });
                    after_big_op = false;
                }
                '~' => out.push(' '),
                '&' if self.in_env > 0 => out.push(SEP_COL),
                c if c.is_whitespace() => {
                    // TeX sets no space between adjacent letters and digits in math,
                    // so `\Delta x` is "Δx"; spaces around operators are kept.
                    let prev = out.chars().last();
                    let next = self.c[self.i..]
                        .iter()
                        .find(|c| !c.is_whitespace())
                        .copied();
                    // Only for display: in plain mode "pi" and "r" must stay two words.
                    let tight = self.unicode()
                        && !after_big_op
                        && prev.is_some_and(|p| p.is_alphanumeric() || LETTER_LIKE.contains(p))
                        && next.is_some_and(char::is_alphanumeric);
                    if !tight && !out.is_empty() && !out.ends_with(' ') && !out.ends_with('\n') {
                        out.push(' ');
                    }
                }
                c => {
                    out.push(c);
                    after_big_op = false;
                }
            }
        }
        out
    }

    /// One argument: a `{group}`, a command, or a single character.
    fn arg(&mut self) -> String {
        self.skip_spaces();
        match self.peek() {
            None => String::new(),
            Some('{') => {
                self.i += 1;
                let s = self.seq(Some('}'));
                self.i += 1;
                s.trim().to_string()
            }
            Some('\\') => {
                self.i += 1;
                self.command()
            }
            Some(c) => {
                self.i += 1;
                match c {
                    '-' if self.unicode() => "−".into(),
                    c => c.to_string(),
                }
            }
        }
    }

    /// An argument taken verbatim, for `\text{…}`.
    fn raw_arg(&mut self) -> String {
        self.skip_spaces();
        if self.peek() != Some('{') {
            return self.arg();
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

    fn script(&self, arg: &str, sup: bool) -> String {
        let marker = if sup { '^' } else { '_' };
        if arg.is_empty() {
            return String::new();
        }
        if self.unicode() {
            let table = if sup { SUP } else { SUB };
            let mapped: Option<String> = arg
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
            if let Some(m) = mapped {
                return m;
            }
            return if arg.chars().count() == 1 {
                format!("{marker}{arg}")
            } else {
                format!("{marker}({arg})")
            };
        }
        format!("{marker}{arg}")
    }

    fn fraction(&self, num: &str, den: &str) -> String {
        if !self.unicode() {
            return format!("{num}/{den}");
        }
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

    fn wrap_arg(&self, s: &str) -> String {
        if s.chars().count() > 1 && s.chars().any(|c| !c.is_alphanumeric()) {
            format!("({s})")
        } else {
            s.to_string()
        }
    }

    fn command(&mut self) -> String {
        let Some(first) = self.peek() else {
            return "\\".into();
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
                return if self.in_env > 0 {
                    SEP_ROW.to_string()
                } else {
                    "\n".into()
                }
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (n, d) = (self.arg(), self.arg());
                return self.fraction(&n, &d);
            }
            "binom" | "dbinom" | "tbinom" => {
                let (n, k) = (self.arg(), self.arg());
                return format!("C({n}, {k})");
            }
            "sqrt" => return self.sqrt(),
            "text" | "textrm" | "textbf" | "textit" | "textsf" | "texttt" | "mbox" | "hbox" => {
                return self.raw_arg()
            }
            "mathbb" => {
                let a = self.arg();
                if self.unicode() {
                    return a
                        .chars()
                        .map(|c| {
                            BLACKBOARD
                                .iter()
                                .find(|(k, _)| *k == c)
                                .map_or(c.to_string(), |(_, v)| v.to_string())
                        })
                        .collect();
                }
                return a;
            }
            "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathscr"
            | "mathfrak" | "boldsymbol" | "bm" | "operatorname" | "displaystyle" | "textstyle"
            | "scriptstyle" | "limits" | "nolimits" | "mathop" | "mathrel" | "mathbin"
            | "mathord" => {
                return if matches!(
                    name.as_str(),
                    "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits"
                ) {
                    String::new()
                } else {
                    self.arg()
                };
            }
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" => {
                if self.peek() == Some('.') {
                    self.i += 1;
                }
                return String::new();
            }
            "begin" => return self.environment(),
            "end" => {
                let _ = self.raw_arg();
                return String::new();
            }
            "overbrace" | "underbrace" | "underline" | "phantom" | "vphantom" | "hphantom"
            | "not" => return self.arg(),
            "stackrel" | "overset" | "underset" => {
                let (_, b) = (self.arg(), self.arg());
                return b;
            }
            _ => {}
        }
        if let Some((_, mark)) = ACCENTS.iter().find(|(n, _)| *n == name) {
            let a = self.arg();
            return if self.unicode() {
                format!("{a}{mark}")
            } else {
                format!("{name}({a})")
            };
        }
        if OPERATORS.contains(&name.as_str()) {
            let next_is_word = self.c[self.i..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| c.is_alphanumeric() || *c == '\\');
            return if next_is_word {
                format!("{name} ")
            } else {
                name
            };
        }
        if let Some((_, u, p)) = SYMBOLS.iter().find(|(n, _, _)| *n == name) {
            return if self.unicode() {
                u.to_string()
            } else {
                p.to_string()
            };
        }
        // Unknown: show it as written so nothing silently disappears.
        let next_is_word = self.peek().is_some_and(|c| c.is_alphanumeric() || c == '{');
        if next_is_word {
            format!("\\{name} ")
        } else {
            format!("\\{name}")
        }
    }

    fn sqrt(&mut self) -> String {
        let mut index = None;
        self.skip_spaces();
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
        let a = self.arg();
        if !self.unicode() {
            return match index {
                Some(n) => format!("root({n})({a})"),
                None => format!("sqrt({a})"),
            };
        }
        let radical = match index.as_deref() {
            None | Some("2") => "√".to_string(),
            Some("3") => "∛".to_string(),
            Some("4") => "∜".to_string(),
            Some(n) => format!("{}√", self.script(n, true)),
        };
        format!("{radical}{}", self.wrap_arg(&a))
    }

    fn environment(&mut self) -> String {
        let env = self.raw_arg();
        if env == "array" {
            let _ = self.raw_arg(); // column spec
        }
        let end = format!("\\end{{{env}}}");
        let end_chars: Vec<char> = end.chars().collect();
        let stop = (self.i..self.c.len())
            .find(|&j| self.c[j..].starts_with(&end_chars))
            .unwrap_or(self.c.len());
        let body: String = self.c[self.i..stop].iter().collect();
        self.i = (stop + end_chars.len()).min(self.c.len());

        let mut inner = Conv::new(&body, self.mode);
        inner.in_env = self.in_env + 1;
        let text = inner.seq(None);
        let rows: Vec<Vec<String>> = text
            .split(SEP_ROW)
            .map(|r| {
                r.split(SEP_COL)
                    .map(|c| c.split_whitespace().collect::<Vec<_>>().join(" "))
                    .collect()
            })
            .filter(|r: &Vec<String>| r.iter().any(|c| !c.is_empty()))
            .collect();
        let join = |sep_col: &str, sep_row: &str| {
            rows.iter()
                .map(|r| r.join(sep_col))
                .collect::<Vec<_>>()
                .join(sep_row)
        };
        match env.as_str() {
            "pmatrix" => format!("({})", join(" ", "; ")),
            "bmatrix" | "matrix" | "smallmatrix" | "array" => format!("[{}]", join(" ", "; ")),
            "vmatrix" => format!("|{}|", join(" ", "; ")),
            "Vmatrix" => format!("‖{}‖", join(" ", "; ")),
            "cases" => format!("{{{}}}", join(", ", "; ")),
            _ => join(" ", "\n"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> String {
        render(s)
    }

    #[test]
    fn plain_text_is_untouched() {
        for s in [
            "no math here",
            "costs between $5 and $10",
            "a $ alone",
            "100% sure",
            "path\\to\\file",
            "",
        ] {
            assert_eq!(u(s), s, "{s}");
        }
        assert!(!has_math("between $5 and $10"));
        assert!(has_math("area is $\\pi r^2$"));
    }

    #[test]
    fn dollar_rules_follow_the_pandoc_convention() {
        assert_eq!(u("$x$"), "x");
        assert_eq!(u("so $a+b$ holds"), "so a+b holds");
        assert_eq!(
            u("$ x$ is not math"),
            "$ x$ is not math",
            "space after the opener"
        );
        assert_eq!(
            u("$x $ is not math"),
            "$x $ is not math",
            "space before the closer"
        );
        assert_eq!(
            u("$x$5"),
            "$x$5",
            "a digit right after the closer means it was money"
        );
        assert_eq!(
            u("price \\$5 and $y$"),
            "price $5 and y",
            "escaped dollar is literal"
        );
        assert_eq!(u("unterminated $x"), "unterminated $x");
    }

    #[test]
    fn all_four_delimiters_work() {
        assert_eq!(
            u("$x^2$ and \\(y^2\\) and $$z^2$$ and \\[w^2\\]"),
            "x² and y² and  z²  and  w² "
        );
        assert_eq!(spans("a $x$ b").len(), 3);
    }

    #[test]
    fn superscripts_and_subscripts() {
        assert_eq!(u("$x^2$"), "x²");
        assert_eq!(u("$x^{10}$"), "x¹⁰");
        assert_eq!(u("$x_1$"), "x₁");
        assert_eq!(u("$a_{i+1}$"), "aᵢ₊₁");
        assert_eq!(u("$e^{-x}$"), "e⁻ˣ");
        assert_eq!(u("$x^{n+1}$"), "xⁿ⁺¹");
        assert_eq!(u("$90^\\circ$"), "90°");
        assert_eq!(
            u("$x^{a+q}$"),
            "x^(a+q)",
            "q has no superscript form, so it falls back readably"
        );
        assert_eq!(
            u("$x_{\\max}$"),
            "xₘₐₓ",
            "every letter has a subscript form here"
        );
        assert_eq!(
            u("$x_{ab}$"),
            "x_(ab)",
            "b has none, so it falls back readably"
        );
        assert_eq!(u("$x_b$"), "x_b");
        assert_eq!(u("$f'(x)$"), "f′(x)");
    }

    #[test]
    fn fractions() {
        assert_eq!(u("$\\frac{1}{2}$"), "½");
        assert_eq!(u("$\\frac{3}{4}$"), "¾");
        assert_eq!(u("$\\frac{a}{b}$"), "a/b");
        assert_eq!(u("$\\frac{x+1}{2}$"), "(x+1)/2");
        assert_eq!(u("$\\frac{a+b}{c-d}$"), "(a+b)/(c−d)");
        assert_eq!(u("$\\dfrac{\\pi}{2}$"), "π/2");
        assert_eq!(u("$\\frac12$"), "½", "braceless arguments");
    }

    #[test]
    fn roots() {
        assert_eq!(u("$\\sqrt{x}$"), "√x");
        assert_eq!(u("$\\sqrt{x+1}$"), "√(x+1)");
        assert_eq!(u("$\\sqrt[3]{8}$"), "∛8");
        assert_eq!(u("$\\sqrt[5]{x}$"), "⁵√x");
        assert_eq!(u("$\\sqrt 2$"), "√2");
    }

    #[test]
    fn greek_operators_and_relations() {
        assert_eq!(u("$\\alpha + \\beta = \\gamma$"), "α + β = γ");
        assert_eq!(u("$\\Delta x \\to 0$"), "Δx → 0");
        assert_eq!(u("$a \\leq b \\neq c \\geq d$"), "a ≤ b ≠ c ≥ d");
        assert_eq!(u("$x \\in \\mathbb{R}$"), "x ∈ ℝ");
        assert_eq!(u("$A \\cup B \\cap C$"), "A ∪ B ∩ C");
        assert_eq!(u("$\\forall x \\exists y$"), "∀x ∃y");
        assert_eq!(u("$a \\times b \\cdot c \\pm d$"), "a × b · c ± d");
        assert_eq!(u("$\\infty$"), "∞");
        assert_eq!(u("$p \\Rightarrow q \\iff r$"), "p ⇒ q ⟺ r");
        assert_eq!(u("$1, 2, \\ldots, n$"), "1, 2, …, n");
    }

    #[test]
    fn big_operators_with_limits() {
        assert_eq!(u("$\\sum_{i=1}^{n} i$"), "∑ᵢ₌₁ⁿ i");
        assert_eq!(u("$\\int_0^1 x\\,dx$"), "∫₀¹ x dx");
        assert_eq!(u("$\\prod_{k=1}^n k$"), "∏ₖ₌₁ⁿ k");
        assert_eq!(
            u("$\\lim_{x\\to 0} \\frac{\\sin x}{x}$"),
            "lim_(x→ 0) (sin x)/x"
        );
        assert_eq!(u("$\\sin(x) + \\log x$"), "sin(x) + log x");
    }

    #[test]
    fn text_fonts_accents_and_delimiters() {
        assert_eq!(u("$x \\text{ if } y > 0$"), "x if y > 0");
        assert_eq!(u("$\\mathbf{v} \\cdot \\mathbf{w}$"), "v · w");
        assert_eq!(u("$\\vec{v}$"), "v⃗");
        assert_eq!(u("$\\hat{x}$"), "x̂");
        assert_eq!(u("$\\bar{x}$"), "x̄");
        assert_eq!(u("$\\left( \\frac{a}{b} \\right)$"), "(a/b)");
        assert_eq!(u("$\\left. x \\right|_0$"), "x |₀");
        assert_eq!(u("$\\langle a, b \\rangle$"), "⟨a, b⟩");
        assert_eq!(u("$\\lfloor x \\rfloor$"), "⌊x⌋");
        assert_eq!(u("$\\mathbb{N} \\subset \\mathbb{Z}$"), "ℕ ⊂ ℤ");
    }

    #[test]
    fn matrices_and_cases() {
        assert_eq!(
            u("$\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$"),
            "(a b; c d)"
        );
        assert_eq!(
            u("$\\begin{bmatrix} 1 & 0 \\\\ 0 & 1 \\end{bmatrix}$"),
            "[1 0; 0 1]"
        );
        assert_eq!(
            u("$\\begin{cases} x & x>0 \\\\ 0 & \\text{otherwise} \\end{cases}$"),
            "{x, x>0; 0, otherwise}"
        );
        assert_eq!(
            u("$\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}$"),
            "a = b\nc = d"
        );
    }

    #[test]
    fn unknown_commands_are_shown_not_swallowed() {
        assert_eq!(u("$\\foo{x}$"), "\\foo x");
        assert_eq!(u("$\\unknowncommand$"), "\\unknowncommand");
    }

    #[test]
    fn malformed_input_never_panics() {
        for s in [
            "$\\frac{1}$",
            "$\\frac$",
            "$\\sqrt[$",
            "$x^$",
            "$_$",
            "$\\begin{pmatrix} a$",
            "$\\end{x}$",
            "$\\$",
            "$$",
            "$$$$",
            "$a^{b^{c}$",
            "$}$",
            "$\\left$",
            "\\(",
            "\\[x",
            "$\\text{unterminated$",
            "$\\\\$",
            "$&$",
            "$\\begin{array}{cc} 1 & 2 \\end{array}$",
        ] {
            let _ = render(s);
            let _ = render_plain(s);
            let _ = to_anki_math(s);
        }
    }

    #[test]
    fn plain_mode_is_what_a_person_would_type() {
        assert_eq!(render_plain("$x^2$"), "x^2");
        assert_eq!(render_plain("$x^{10}$"), "x^10");
        assert_eq!(render_plain("$\\frac{1}{2}$"), "1/2");
        assert_eq!(render_plain("$\\frac{x+1}{2}$"), "x+1/2");
        assert_eq!(render_plain("$\\sqrt{x}$"), "sqrt(x)");
        assert_eq!(render_plain("$\\pi r^2$"), "pi r^2");
        assert_eq!(render_plain("$a \\leq b$"), "a <= b");
        assert_eq!(
            render_plain("area is $\\pi r^2$ units"),
            "area is pi r^2 units"
        );
    }

    #[test]
    fn anki_gets_mathjax_delimiters() {
        assert_eq!(
            to_anki_math("area $\\pi r^2$ and $$E=mc^2$$"),
            "area \\(\\pi r^2\\) and \\[E=mc^2\\]"
        );
        assert_eq!(to_anki_math("costs $5"), "costs $5");
        assert_eq!(to_anki_math("plain"), "plain");
    }

    #[test]
    fn grading_folds_unicode_scripts_and_greek() {
        assert_eq!(fold_for_grading('²').as_deref(), Some("2"));
        assert_eq!(fold_for_grading('ₙ').as_deref(), Some("n"));
        assert_eq!(fold_for_grading('π').as_deref(), Some("pi "));
        assert_eq!(fold_for_grading('√').as_deref(), Some("sqrt "));
        assert_eq!(fold_for_grading('a'), None);
    }

    #[test]
    fn every_symbol_in_the_table_is_reachable_and_unicode_is_nonempty_where_it_should_be() {
        for (name, uni, _) in SYMBOLS {
            if name.chars().all(|c| c.is_ascii_alphabetic()) && !matches!(*name, "quad" | "qquad") {
                assert_eq!(
                    render(&format!("${}$", format_args!("\\{name}"))),
                    uni.trim(),
                    "\\{name}"
                );
            }
        }
    }
}
