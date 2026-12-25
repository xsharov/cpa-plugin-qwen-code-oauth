use crate::{
    api::{decode, field, Api, Error, Result},
    BASE_URL, PROVIDER,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use url::Url;

pub(crate) fn fetch(request: &Value, api: &Api<'_>) -> Result<Value> {
    if request["provider"] != PROVIDER {
        return Err(Error::new("Unexpected Qwen Code quota provider"));
    }
    let record = decode(&request["storage_json"])?;
    if record["type"] != PROVIDER {
        return Err(Error::new("Unexpected Qwen Code credential type"));
    }
    // Use the same fixed gateway origin as inference, never a credential URL.
    let url = Url::parse(BASE_URL)
        .and_then(|base| base.join("/api/v1/usage"))
        .map_err(|_| Error::new("Invalid Qwen Code quota service URL"))?;
    let usage = api
        .get(url.as_str(), field(&record, "access_token")?)?
        .success("quota lookup")?;
    normalize(&usage, &record)
}

fn normalize(usage: &Value, record: &Value) -> Result<Value> {
    match usage.get("status") {
        Some(Value::String(status)) if status == "PENDING" => {
            return Err(Error {
                message: "Qwen Code quota is being prepared; try again shortly".into(),
                status: 503,
            });
        }
        None => {}
        Some(Value::String(status)) if status == "ACTIVE" => {}
        _ => return Err(Error::new("Unexpected Qwen Code quota status")),
    }
    // Missing or malformed data is unknown, not zero remaining or a full quota.
    let percent = usage["remainingPercent"]
        .as_f64()
        .filter(|value| value.is_finite() && value.fract() == 0.0 && (0.0..=100.0).contains(value))
        .ok_or_else(|| Error::new("Qwen Code quota response has no valid remaining percentage"))?;
    let mut bucket = json!({
        "window": "weekly",
        "remainingFraction": percent / 100.0,
        "description": "Qwen subscription credits"
    });
    // The Qwen usage API returns Unix milliseconds; CPA expects RFC 3339.
    if let Some(reset) = usage["resetAt"]
        .as_i64()
        .filter(|value| *value > 0)
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .filter(|time| (0..=9999).contains(&chrono::Datelike::year(time)))
    {
        bucket["resetTime"] = reset.to_rfc3339().into();
    }
    let mut result = json!({"groups": [{
        "displayName": "Qwen Code",
        "buckets": [bucket]
    }]});
    if let Some(plan) = usage["memberType"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| record["member_type"].as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let id = plan.to_ascii_lowercase();
        let label = match id.as_str() {
            "plus" => "Plus",
            "pro" => "Pro",
            "lite" => "Lite",
            "free" => "Free",
            _ => plan,
        };
        result["subscription"] = json!({"plan": id, "tierName": label, "tierId": id});
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{Payload, Response},
        provider::dispatch,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};

    fn request() -> Value {
        json!({"provider": PROVIDER, "storage_json": STANDARD.encode(json!({
            "type": PROVIDER, "access_token": "fixture-access", "member_type": "plus",
            "base_url": "https://example.invalid/v1"
        }).to_string())})
    }

    #[test]
    fn dispatch_advertises_native_quota_without_reset_or_network_calls() {
        let send = |_: &str, _: Payload<'_>| panic!("quota metadata must not contact the service");
        let api = Api { send: &send };
        assert_eq!(
            dispatch("plugin.register", &Value::Null, &api).unwrap()["capabilities"]
                ["quota_provider"],
            true
        );
        assert_eq!(
            dispatch("quota.identifier", &Value::Null, &api).unwrap()["identifier"],
            PROVIDER
        );
        let descriptor = dispatch("quota.describe", &Value::Null, &api).unwrap();
        assert_eq!(descriptor["supported_providers"], json!([PROVIDER]));
        assert_eq!(descriptor["supports_reset"], false);
        assert_eq!(
            dispatch("quota.reset", &request(), &api).unwrap()["success"],
            false
        );
    }

    #[test]
    fn fetch_uses_oauth_and_the_fixed_usage_origin_and_converts_milliseconds() {
        let send = |url: &str, payload: Payload<'_>| {
            assert_eq!(url, "https://api.qwen.ai/api/v1/usage");
            assert!(matches!(payload, Payload::Bearer("fixture-access")));
            Ok(Response {
                status: 200,
                retry_after: 0,
                body: json!({
                    "status": "ACTIVE", "remainingPercent": 37, "resetAt": 1700000000000_i64,
                    "memberType": "PRO", "lowCredits": {"warnCredits": true}
                }),
            })
        };
        let value = fetch(&request(), &Api { send: &send }).unwrap();
        assert_eq!(value["subscription"]["tierName"], "Pro");
        assert_eq!(value["subscription"]["plan"], "pro");
        let bucket = &value["groups"][0]["buckets"][0];
        assert_eq!(bucket["remainingFraction"], 0.37);
        assert_eq!(bucket["window"], "weekly");
        assert_eq!(bucket["resetTime"], "2023-11-14T22:13:20+00:00");
    }

    #[test]
    fn accepts_empty_and_full_allowance_without_a_reset_time() {
        for percent in [0.0, 100.0] {
            let value = normalize(
                &json!({"remainingPercent": percent}),
                &json!({"member_type": "plus"}),
            )
            .unwrap();
            let bucket = &value["groups"][0]["buckets"][0];
            assert_eq!(bucket["remainingFraction"], percent / 100.0);
            assert!(bucket.get("resetTime").is_none());
            assert_eq!(value["subscription"]["tierName"], "Plus");
        }
    }

    #[test]
    fn rejects_unknown_remaining_values_and_pending_or_unknown_status() {
        for usage in [
            json!({}),
            json!({"remainingPercent": null}),
            json!({"remainingPercent": -1}),
            json!({"remainingPercent": 101}),
            json!({"remainingPercent": "50"}),
            json!({"remainingPercent": 50.5}),
            json!({"status": "PENDING", "remainingPercent": 100}),
            json!({"status": "UNKNOWN", "remainingPercent": 100}),
        ] {
            assert!(normalize(&usage, &Value::Null).is_err(), "accepted {usage}");
        }
        assert_eq!(
            normalize(&json!({"status": "PENDING"}), &Value::Null)
                .unwrap_err()
                .status,
            503
        );
    }

    #[test]
    fn malformed_reset_does_not_invent_a_reset_time_or_plan() {
        for reset in [
            json!(null),
            json!(-1),
            json!(0),
            json!("1700000000000"),
            json!(i64::MAX),
        ] {
            let value = normalize(
                &json!({"remainingPercent": 75, "resetAt": reset}),
                &Value::Null,
            )
            .unwrap();
            assert!(value["groups"][0]["buckets"][0].get("resetTime").is_none());
            assert!(value.get("subscription").is_none());
        }
    }

    #[test]
    fn service_failures_preserve_status_without_exposing_response_details() {
        for status in [401, 403, 429, 503] {
            let send = |_: &str, _: Payload<'_>| {
                Ok(Response {
                    status,
                    retry_after: 0,
                    body: json!({"error_description": "SECRET"}),
                })
            };
            let error = fetch(&request(), &Api { send: &send }).unwrap_err();
            assert_eq!(error.status, status);
            assert!(!error.message.contains("SECRET"));
        }
    }

    #[test]
    fn wrong_provider_or_missing_credentials_never_send_a_request() {
        let send = |_: &str, _: Payload<'_>| panic!("invalid quota credentials must not be sent");
        let api = Api { send: &send };
        for request in [
            json!({"provider": "qwencloud"}),
            json!({"provider": PROVIDER}),
            json!({"provider": PROVIDER, "storage_json": "not base64"}),
            json!({"provider": PROVIDER, "storage_json": STANDARD.encode(r#"{"type":"codex"}"#)}),
            json!({"provider": PROVIDER, "storage_json": STANDARD.encode(r#"{"type":"qwen-code"}"#)}),
        ] {
            assert!(fetch(&request, &api).is_err());
        }
    }

    #[test]
    fn quota_proxy_context_preserves_credential_precedence_and_direct_mode() {
        assert_eq!(
            crate::api::proxy_url(
                &json!({"metadata": {"proxy_url": "direct"}, "host": {"ProxyURL": "http://global.invalid"}})
            ),
            "direct"
        );
        assert_eq!(
            crate::api::proxy_url(
                &json!({"metadata": {"proxy_url": "  "}, "host": {"ProxyURL": "http://global.invalid"}})
            ),
            "http://global.invalid"
        );
        assert_eq!(
            crate::api::proxy_url(
                &json!({"Metadata": {"proxy_url": "http://credential.invalid"}, "Host": {"ProxyURL": "http://global.invalid"}})
            ),
            "http://credential.invalid"
        );
    }
}
