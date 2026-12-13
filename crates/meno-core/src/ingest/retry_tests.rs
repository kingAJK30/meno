use super::*;
use crate::llm::FakeLlm;

#[test]
fn an_empty_reply_from_the_vision_model_is_tried_once_more() {
    let llm = FakeLlm::new([
        Err(LlmError::BadResponse("empty".into())),
        Ok("the text".to_string()),
    ]);
    let png = test_support::encode(8, 8, image::ImageFormat::Png);
    assert_eq!(extract("a.png", &png, Some(&llm)).unwrap().text, "the text");
    let down = FakeLlm::new([Err(LlmError::Unreachable("x".into()))]);
    assert!(extract("a.png", &png, Some(&down)).is_err());
    assert_eq!(
        down.seen.lock().unwrap().len(),
        1,
        "an unreachable server is not retried"
    );
}
