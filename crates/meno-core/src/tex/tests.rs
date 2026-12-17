//! Tests for TeX rendering, through the public functions.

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
    assert!(spans("between $5 and $10")
        .iter()
        .all(|s| matches!(s, Span::Text(_))));
    assert!(spans("area is $\\pi r^2$")
        .iter()
        .any(|s| matches!(s, Span::Math { .. })));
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

#[test]
fn unknown_commands_and_operators_keep_their_word_boundaries() {
    assert_eq!(
        u("$\\foo x$"),
        "\\foo x",
        "an unknown command is not glued to the next word"
    );
    assert_eq!(u("$\\foo\\alpha$"), "\\foo α");
    assert_eq!(u("$\\sin{x}$"), "sin x", "a braced argument is a word too");
    assert_eq!(u("$\\sin(x)$"), "sin(x)", "but a bracket is not");
}

#[test]
fn no_control_characters_can_leak_into_output() {
    for s in [
        "$a & b$",
        "$a \\\\ b$",
        "$\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$",
        "$\\begin{pmatrix} a & \\begin{bmatrix} 1 & 2 \\end{bmatrix} \\\\ c & d \\end{pmatrix}$",
        "$\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}$",
        "$\\begin{cases} x & y",
        "$\\end{pmatrix} & \\\\$",
    ] {
        for rendered in [render(s), render_plain(s)] {
            assert!(
                rendered.chars().all(|c| c == '\n' || !c.is_control()),
                "{s:?} -> {rendered:?}"
            );
        }
    }
}

#[test]
fn nested_environments_render_inside_cells() {
    assert_eq!(u("$\\begin{pmatrix} a & \\begin{bmatrix} 1 & 2 \\end{bmatrix} \\\\ c & d \\end{pmatrix}$"), "(a [1 2]; c d)");
}

#[test]
fn display_and_plain_differ_only_by_style_not_by_structure() {
    let src = "$\\frac{x+1}{2} + \\sqrt{y}$";
    assert_eq!(render(src), "(x+1)/2 + √y");
    assert_eq!(render_plain(src), "x+1/2 + sqrt(y)");
}

#[test]
fn scripts_in_math_become_unicode() {
    assert_eq!(
        render("$x_1$ $H_2O$ $10^{-3}$ $v_{max}$"),
        "x₁ H₂O 10⁻³ vₘₐₓ"
    );
    assert_eq!(render(r"$\text{m s}^{-1}$"), "m s⁻¹");
}

#[test]
fn scripts_written_without_dollars_are_set_too() {
    assert_eq!(render("H_2O and x^2 and 10^{-3}"), "H₂O and x² and 10⁻³");
    assert_eq!(render("2^n and e^x"), "2ⁿ and eˣ");
    // Identifiers and prose are left alone.
    assert_eq!(
        render("my_variable and snake_case"),
        "my_variable and snake_case"
    );
    assert_eq!(render("a ^ b and _x"), "a ^ b and _x");
}

#[test]
fn bare_scripts_are_not_applied_when_grading() {
    assert_eq!(render_plain("x^2"), "x^2");
}
