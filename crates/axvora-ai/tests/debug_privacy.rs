#[cfg(feature = "agents")]
use axvora_ai::agents::PendingToolAction;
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

#[test]
#[cfg(feature = "agents")]
fn debug_omits_pending_tool_arguments() {
    let action = PendingToolAction {
        tool_id: "contracts:approve/v1".to_owned(),
        descriptor_sha256: "digest".to_owned(),
        arguments: serde_json::json!({"private": "argument-value"}),
    };
    for output in [format!("{action:?}"), format!("{action:#?}")] {
        assert!(output.contains("contracts:approve/v1"));
        assert!(!output.contains("argument-value"));
    }
    assert_eq!(
        serde_json::json!(action)["arguments"]["private"],
        "argument-value"
    );
}
