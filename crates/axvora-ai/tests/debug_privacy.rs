use axvora_ai::{ChatMessage, ChatRole};

#[test]
fn debug_omits_message_content_without_changing_the_wire_format() {
    for role in [ChatRole::System, ChatRole::User, ChatRole::Assistant] {
        let message = ChatMessage {
            role,
            content: "private-message".into(),
        };
        for output in [format!("{message:?}"), format!("{message:#?}")] {
            assert!(output.contains(&format!("{role:?}")));
            assert!(!output.contains("private-message"));
        }
        assert_eq!(serde_json::json!(message)["content"], "private-message");
    }
}
