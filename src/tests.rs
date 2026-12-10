use super::*;
use crate::api::{decode, Api, Payload, Response, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

fn response(body: Value) -> Result<Response> {
    Ok(Response {
        status: 200,
        body,
        retry_after: 0,
    })
}

fn issued(access: &str, refresh: &str) -> Value {
    json!({"access_token":access,"refresh_token":refresh,"expires_in":3600,"token_type":"Bearer"})
}

fn alice() -> Value {
    let mut record = json!({});
    credential::apply_tokens(
        &mut record,
        &issued("test-access", "test-refresh"),
        Utc::now(),
    )
    .unwrap();
    credential::account(
        &record,
        &json!({"sub":"a/b","email":"a@example.invalid","member_type":"PLUS"}),
    )
    .unwrap()
}

#[test]
fn account_round_trip_preserves_identity_and_credential_settings() {
    let auth = alice();
    let name = field_name(&auth);
    assert!(name.starts_with("qwen-code-") && name.ends_with(".json") && !name.contains('/'));
    let mut stored = decode(&auth["StorageJSON"]).unwrap();
    stored["disabled"] = true.into();
    stored["prefix"] = "work".into();
    stored["priority"] = 3.into();
    stored["base_url"] = "https://example.invalid/v1".into();
    stored["origin"] = "https://example.invalid".into();
    let parsed = credential::parse(
        &json!({"RawJSON":STANDARD.encode(stored.to_string()),"FileName":"renamed.json"}),
    )
    .unwrap();
    let restored = &parsed["Auth"];
    assert_eq!(parsed["Handled"], true);
    assert_eq!(restored["FileName"], "renamed.json");
    assert_eq!(restored["Disabled"], true);
    assert_eq!(restored["Prefix"], "work");
    assert_eq!(restored["Metadata"]["priority"], 3);
    assert_eq!(restored["Attributes"]["auth_kind"], "oauth");
    assert_eq!(restored["Attributes"]["api_key"], "test-access");
    assert_eq!(restored["Attributes"]["base_url"], BASE_URL);
    assert!(
        restored["NextRefreshAfter"]
            .as_str()
            .unwrap()
            .parse::<DateTime<Utc>>()
            .unwrap()
            > Utc::now()
    );
    let other = STANDARD.encode(br#"{"type":"codex"}"#);
    assert_eq!(
        credential::parse(&json!({"RawJSON":other})).unwrap()["Handled"],
        false
    );
}

fn field_name(auth: &Value) -> &str {
    auth["FileName"].as_str().unwrap()
}

#[test]
fn refresh_rotates_both_tokens_and_preserves_record_fields() {
    let mut stored = decode(&alice()["StorageJSON"]).unwrap();
    stored["priority"] = 7.into();
    let send = |url: &str, payload: Payload<'_>| {
        assert_eq!(url, "https://auth.qwen.ai/api/oauth/token");
        let Payload::Form(body) = payload else {
            panic!("expected token form")
        };
        assert!(
            body.contains("grant_type=refresh_token")
                && body.contains("refresh_token=test-refresh")
        );
        response(issued("rotated-access", "rotated-refresh"))
    };
    let result = credential::refresh(
        &json!({"StorageJSON":STANDARD.encode(stored.to_string())}),
        &Api { send: &send },
    )
    .unwrap();
    let refreshed = &result["Auth"];
    assert_eq!(refreshed["Attributes"]["api_key"], "rotated-access");
    let persisted = decode(&refreshed["StorageJSON"]).unwrap();
    assert_eq!(persisted["refresh_token"], "rotated-refresh");
    assert_eq!(persisted["priority"], 7);
    assert_eq!(result["NextRefreshAfter"], refreshed["NextRefreshAfter"]);
    assert_eq!(refreshed["FileName"], "");
}

#[test]
fn catalog_belongs_to_the_account_and_exposes_gateway_model_ids() {
    let send = |url: &str, payload: Payload<'_>| {
        assert_eq!(url, "https://api.qwen.ai/compatible-mode/v1/models");
        assert!(matches!(payload, Payload::Bearer("test-access")));
        response(
            json!({"data":[{"id":"paid-model","context_window_tokens":100000,"input_modalities":["text","image"]},{"id":"paid-model"},{"id":""}]}),
        )
    };
    let api = Api { send: &send };
    let mut stored = decode(&alice()["StorageJSON"]).unwrap();
    stored["base_url"] = "https://example.invalid/v1".into();
    let result = credential::models(
        &json!({"AuthProvider":PROVIDER,"StorageJSON":STANDARD.encode(stored.to_string())}),
        &api,
    )
    .unwrap();
    assert_eq!(result["Models"].as_array().unwrap().len(), 1);
    assert_eq!(result["Models"][0]["ID"], "paid-model");
    assert_eq!(result["Models"][0]["ContextLength"], 100000);
    assert_eq!(
        result["Models"][0]["SupportedInputModalities"],
        json!(["text", "image"])
    );
    assert_eq!(
        credential::models(&json!({"AuthProvider":"qwenwork"}), &api).unwrap(),
        json!({})
    );
}

#[test]
fn rejects_ineligible_plan_and_sanitizes_service_errors() {
    assert!(
        credential::account(&json!({}), &json!({"sub":"a","member_type":"lite"}))
            .unwrap_err()
            .message
            .contains("Plus or Pro")
    );
    let error = Response {
        status: 400,
        body: json!({"error":"invalid_grant","error_description":"SECRET"}),
        retry_after: 0,
    }
    .success("refresh")
    .unwrap_err();
    assert!(error.message.contains("invalid_grant") && !error.message.contains("SECRET"));
}
