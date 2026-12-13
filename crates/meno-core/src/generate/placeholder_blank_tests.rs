use super::*;

fn cloze(text: &str) -> String {
    format!(r#"[{{"type":"cloze","text":"{text}"}}]"#)
}

#[test]
fn clozes_whose_blank_is_a_placeholder_are_rejected_as_malformed() {
    for bad in [
        "{{answer}}",
        "{{ Answer }}",
        "{{blank}}",
        "{{...}}",
        "{{ }}",
        "{{the answer}}",
        "{{____}}",
    ] {
        let (items, skipped) = parse_candidates(&cloze(&format!(
            "Photosynthesis occurs in the {bad} of the plant cell."
        )));
        assert!(items.is_empty(), "{bad} should be rejected");
        assert_eq!(skipped, 1, "{bad}");
    }
    // One bad blank among good ones still spoils the question.
    let (items, _) = parse_candidates(&cloze("{{Plants}} make {{answer}}."));
    assert!(items.is_empty());
}

#[test]
fn real_blanks_are_accepted_including_ones_that_merely_contain_a_placeholder_word() {
    let (items, skipped) = parse_candidates(&cloze(
        "Photosynthesis occurs in the {{chloroplast}} of the plant cell.",
    ));
    assert_eq!((items.len(), skipped), (1, 0));
    let (items, _) = parse_candidates(&cloze("The {{answer key}} is hidden."));
    assert_eq!(items.len(), 1, "only a bare placeholder word is rejected");
}

#[test]
fn the_prompt_never_shows_the_model_a_placeholder_to_copy() {
    assert!(
        !SCHEMA.contains("{{answer}}"),
        "that example is what made the model write {{{{answer}}}} into real questions"
    );
    assert!(!SCHEMA.contains("{{blank}}"));
    let example = SCHEMA
        .lines()
        .find(|l| l.contains("\"type\":\"cloze\""))
        .unwrap();
    let (items, _) = parse_candidates(&format!("[{}]", example.replace("\"...\"", "\"x\"")));
    assert_eq!(
        items.len(),
        1,
        "the schema's own cloze example is a valid question: {example}"
    );
}
