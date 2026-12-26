use axvora_ai::a2a::{AgentEndpointPolicy, sdk};

#[test]
fn a2a_v1_agent_card_fixture_uses_official_types_and_supported_bindings() {
    let card: sdk::AgentCard = serde_json::from_value(serde_json::json!({
        "name": "AXVORA orders agent",
        "description": "Delegated order work",
        "version": "1.0.0",
        "supportedInterfaces": [{
            "url": "https://agents.example.test/a2a",
            "protocolBinding": "JSONRPC",
            "protocolVersion": "1.0"
        }],
        "capabilities": {},
        "defaultInputModes": ["text/plain"],
        "defaultOutputModes": ["text/plain"],
        "skills": []
    }))
    .unwrap_or_else(|error| panic!("official AgentCard fixture deserializes: {error}"));
    let policy = AgentEndpointPolicy::new_with_timeout(
        ["agents.example.test"],
        false,
        std::time::Duration::from_secs(2),
    );

    assert_eq!(sdk::VERSION, "1.0");
    assert!(policy.validate_card(&card).is_ok());
    assert_eq!(
        card.supported_interfaces[0].protocol_binding,
        sdk::TRANSPORT_PROTOCOL_JSONRPC
    );
}
