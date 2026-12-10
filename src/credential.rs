use crate::api::{decode, field, Api, Error, Result};
use crate::{BASE_URL, PROVIDER, USER_AGENT};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub(crate) fn apply_tokens(record: &mut Value, tokens: &Value, now: DateTime<Utc>) -> Result<()> {
    let access = field(tokens, "access_token")?;
    let refresh = tokens["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| record["refresh_token"].as_str().filter(|s| !s.is_empty()))
        .ok_or_else(|| Error::new("Qwen Code did not return a refresh token"))?;
    if !field(tokens, "token_type")?.eq_ignore_ascii_case("bearer") {
        return Err(Error::new("Unsupported Qwen Code token type"));
    }
    let seconds = tokens["expires_in"]
        .as_i64()
        .filter(|s| *s > 0)
        .ok_or_else(|| Error::new("Invalid Qwen Code token lifetime"))?;
    let expiry = TimeDelta::try_seconds(seconds)
        .and_then(|d| now.checked_add_signed(d))
        .ok_or_else(|| Error::new("Invalid Qwen Code token expiry"))?;
    record["refresh_token"] = refresh.to_owned().into();
    record["access_token"] = access.into();
    record["expires_at"] = expiry.to_rfc3339().into();
    record["last_refresh"] = now.to_rfc3339().into();
    record["refresh_interval_seconds"] = (seconds / 2).max(1).into();
    Ok(())
}

fn auth(record: &Value, file_name: Option<&str>) -> Result<Value> {
    let token = field(record, "access_token")?;
    field(record, "refresh_token")?;
    let subject = field(record, "sub")?;
    let expiry = field(record, "expires_at")?
        .parse::<DateTime<Utc>>()
        .map_err(|_| Error::new("Invalid Qwen Code credential expiry"))?;
    let lead = record["refresh_interval_seconds"]
        .as_i64()
        .unwrap_or(60)
        .clamp(1, 60);
    let refresh_at = expiry
        .checked_sub_signed(TimeDelta::seconds(lead))
        .unwrap_or(expiry);
    Ok(json!({
        "Provider": PROVIDER,
        "FileName": file_name.unwrap_or_default(),
        "Label": record["email"].as_str().filter(|s| !s.is_empty()).unwrap_or(subject),
        "Metadata": record,
        "StorageJSON": STANDARD.encode(record.to_string()),
        "Attributes": {"auth_kind":"oauth", "api_key":token, "base_url":BASE_URL, "header:User-Agent":USER_AGENT},
        "Prefix": record["prefix"].as_str().unwrap_or_default(),
        "ProxyURL": record["proxy_url"].as_str().unwrap_or_default(),
        "Disabled": record["disabled"].as_bool().unwrap_or(false),
        "NextRefreshAfter": refresh_at.to_rfc3339()
    }))
}

pub(crate) fn account(tokens: &Value, user: &Value) -> Result<Value> {
    let subject = field(user, "sub")?;
    let plan = field(user, "member_type")?;
    if !plan.eq_ignore_ascii_case("plus") && !plan.eq_ignore_ascii_case("pro") {
        return Err(Error::new(
            "Qwen Code requires an active Qwen Plus or Pro subscription",
        ));
    }
    let mut record = tokens.clone();
    record["type"] = PROVIDER.into();
    record["sub"] = subject.into();
    record["email"] = user["email"].clone();
    record["member_type"] = plan.into();
    let filename = format!("qwen-code-{:x}.json", Sha256::digest(subject));
    auth(&record, Some(&filename))
}

pub(crate) fn parse(request: &Value) -> Result<Value> {
    let record = decode(&request["RawJSON"])?;
    if record["type"] != PROVIDER {
        return Ok(json!({"Handled":false}));
    }
    Ok(json!({"Handled":true, "Auth":auth(&record, request["FileName"].as_str())?}))
}

pub(crate) fn refresh(request: &Value, api: &Api<'_>) -> Result<Value> {
    let mut record = decode(&request["StorageJSON"])?;
    if record["type"] != PROVIDER {
        return Err(Error::new("Unexpected Qwen Code credential type"));
    }
    let tokens = api
        .form(
            "token",
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", field(&record, "refresh_token")?),
            ],
        )?
        .success("token refresh")?;
    apply_tokens(&mut record, &tokens, Utc::now())?;
    let auth = auth(&record, None)?;
    Ok(json!({"NextRefreshAfter":auth["NextRefreshAfter"], "Auth":auth}))
}

pub(crate) fn models(request: &Value, api: &Api<'_>) -> Result<Value> {
    if request["AuthProvider"] != PROVIDER {
        return Ok(json!({}));
    }
    let record = decode(&request["StorageJSON"])?;
    let data = api
        .get(
            &format!("{BASE_URL}/models"),
            field(&record, "access_token")?,
        )?
        .success("model discovery")?;
    let catalog = data["data"]
        .as_array()
        .ok_or_else(|| Error::new("Invalid Qwen Code model catalog"))?;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for model in catalog {
        let Some(id) = model["id"]
            .as_str()
            .filter(|id| !id.trim().is_empty() && seen.insert(*id))
        else {
            continue;
        };
        let mut entry =
            json!({"ID":id,"DisplayName":id,"Object":"model","OwnedBy":"qwen","Type":PROVIDER});
        if let Some(window) = model["context_window_tokens"].as_i64().filter(|n| *n > 0) {
            entry["ContextLength"] = window.into();
        }
        if let Some(inputs) = model["input_modalities"].as_array() {
            entry["SupportedInputModalities"] =
                json!(inputs.iter().filter_map(Value::as_str).collect::<Vec<_>>());
        }
        models.push(entry);
    }
    Ok(json!({"Provider":PROVIDER, "Models":models}))
}
