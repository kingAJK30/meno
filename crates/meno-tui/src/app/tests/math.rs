//! TeX in questions and answers, through the real screens.

use super::support::{quick, quiet, TestApp};
use crate::app::Screen;

const DECK: &str = "# Deck: Maths\n\n\
    Q: What is the area of a circle of radius $r$?\nA: $\\pi r^2$\nWhy: Because $A = \\pi r^2$, from $\\int_0^r 2\\pi x\\,dx$.\n\n\
    Q: What is $\\frac{1}{2} + \\frac{1}{4}$?\nA: $\\frac{3}{4}$\n\n\
    C: The solutions of $ax^2+bx+c=0$ are $x = \\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}$ for {{$a \\neq 0$}}.\n";

fn app() -> TestApp {
    let mut cfg = quick();
    cfg.study.test_length = 10;
    TestApp::new(DECK, cfg, vec![])
}

#[test]
fn the_deck_screen_shows_math_not_tex_source() {
    let mut t = app();
    t.enter();
    let s = t.text_at(120, 34);
    assert!(
        s.contains("What is the area of a circle of radius r?"),
        "{s}"
    );
    assert!(s.contains("What is ½ + ¼?"), "{s}");
    assert!(
        !s.contains("\\frac") && !s.contains('$'),
        "no TeX source on screen: {s}"
    );
    assert!(s.contains("Answer: πr²"), "{s}");
    assert!(s.contains("Because A = πr², from ∫₀ʳ 2πx dx."), "{s}");
}

#[test]
fn a_test_shows_rendered_questions_and_accepts_plain_typed_math() {
    let mut t = app();
    t.enter();
    t.key('t');
    let (mut seen_area, mut seen_fraction) = (false, false);
    for _ in 0..3 {
        let prompt = t.prompt();
        let s = t.text_at(120, 34);
        assert!(
            !s.contains('$') && !s.contains("\\frac") && !s.contains("\\pi"),
            "TeX leaked onto the question screen: {s}"
        );
        if prompt.starts_with("What is the area") {
            seen_area = true;
            t.type_str("pi r^2"); // how a person types it
        } else if prompt.starts_with("What is $\\frac") {
            seen_fraction = true;
            assert!(s.contains("What is ½ + ¼?"), "{s}");
            t.type_str("3/4");
        } else {
            assert!(
                s.contains("for […]."),
                "the blank is masked and the math rendered: {s}"
            );
            assert!(
                s.contains("x = (−b ± √(b²−4ac))/2a"),
                "the quadratic formula renders: {s}"
            );
            t.type_str("a != 0");
        }
        t.enter();
        let feedback = t.text_at(120, 34);
        assert!(
            feedback.contains("Correct"),
            "typed plain math should be accepted: {feedback}"
        );
        assert!(feedback.contains("Expected:"), "{feedback}");
        t.enter();
    }
    assert!(seen_area && seen_fraction);
    assert!(matches!(t.app.screen, Screen::Results(_)));
}

#[test]
fn a_wrong_math_answer_shows_the_rendered_expectation() {
    let mut t = app();
    t.enter();
    t.key('t');
    while !t.prompt().starts_with("What is the area") {
        t.enter(); // answer nothing: marked wrong, move on
        t.enter();
    }
    t.type_str("pi r^3");
    t.enter();
    let s = t.text_at(120, 34);
    assert!(
        s.contains("Incorrect") && s.contains("Expected:     πr²"),
        "{s}"
    );
}

#[test]
fn flashcards_render_math_on_both_sides() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('f');
    let front = t.text();
    assert!(!front.contains('$'), "{front}");
    t.key(' ');
    let back = t.text();
    assert!(
        back.contains("Answer:") && !back.contains('$') && !back.contains('\\'),
        "{back}"
    );
}
