use super::*;

#[test]
fn repeated_answers_are_collapsed() {
    let (items, _) = parse_candidates(
        r#"[{"type":"short","question":"Q?","answers":["Nucleus","nucleus"," the nucleus "]}]"#,
    );
    assert_eq!(
        items[0].kind,
        Kind::Short {
            answers: vec!["Nucleus".into()]
        }
    );
}
