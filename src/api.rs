use crate::{AUTH_URL, CLIENT_ID, USER_AGENT};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{blocking::Client, header, redirect::Policy, Method};
use serde_json::Value;
use std::{io::Read, time::Duration};
use url::form_urlencoded::Serializer;

#[derive(Debug)]
pub(crate) struct Error {
    pub(crate) message: String,
    pub(crate) status: u16,
}

impl Error {
    pub(crate) fn new(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            status: 0,
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

pub(crate) fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::new(&format!("Qwen Code response is missing {key}")))
}

pub(crate) fn decode(value: &Value) -> Result<Value> {
    let bytes = STANDARD
        .decode(value.as_str().unwrap_or_default())
        .map_err(|_| Error::new("Invalid encoded Qwen Code data"))?;
    serde_json::from_slice(&bytes).map_err(|_| Error::new("Invalid Qwen Code JSON"))
}

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) body: Value,
    pub(crate) retry_after: u64,
}

impl Response {
    pub(crate) fn success(self, action: &str) -> Result<Value> {
        if (200..300).contains(&self.status) {
            return Ok(self.body);
        }
        let detail = match self.body["error"].as_str() {
            Some("invalid_grant") => "invalid_grant. Sign in to Qwen Code again",
            Some("access_denied") => "authorization was denied",
            Some("expired_token") => "the device code expired",
            _ => "request rejected",
        };
        Err(Error {
            message: format!("Qwen Code {action} (HTTP {}): {detail}", self.status),
            status: self.status,
        })
    }
}

pub(crate) enum Payload<'a> {
    Form(String),
    Bearer(&'a str),
}
pub(crate) type SendRequest<'a> = dyn Fn(&str, Payload<'_>) -> Result<Response> + 'a;
pub(crate) struct Api<'a> {
    pub(crate) send: &'a SendRequest<'a>,
}

impl Api<'_> {
    pub(crate) fn form(&self, path: &str, fields: &[(&str, &str)]) -> Result<Response> {
        let mut form = Serializer::new(String::new());
        form.append_pair("client_id", CLIENT_ID);
        form.extend_pairs(fields.iter().copied());
        (self.send)(&format!("{AUTH_URL}/{path}"), Payload::Form(form.finish()))
    }

    pub(crate) fn get(&self, url: &str, token: &str) -> Result<Response> {
        (self.send)(url, Payload::Bearer(token))
    }
}

pub(crate) fn proxy_url(request: &Value) -> &str {
    // Auth/model ABI requests use PascalCase; quota requests use snake_case.
    for (context, field) in [
        ("Metadata", "proxy_url"),
        ("metadata", "proxy_url"),
        ("Host", "ProxyURL"),
        ("host", "ProxyURL"),
    ] {
        if let Some(value) = request[context][field]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return value;
        }
    }
    ""
}

pub(crate) fn send(request: &Value, url: &str, payload: Payload<'_>) -> Result<Response> {
    let proxy = proxy_url(request);
    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20));
    if matches!(proxy, "direct" | "none") {
        builder = builder.no_proxy();
    } else if !proxy.is_empty() {
        builder = builder
            .proxy(reqwest::Proxy::all(proxy).map_err(|_| Error::new("Invalid CPA proxy URL"))?);
    }
    let client = builder
        .build()
        .map_err(|_| Error::new("Could not initialize Qwen Code HTTP client"))?;
    let call = match payload {
        Payload::Form(body) => client
            .request(Method::POST, url)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body),
        Payload::Bearer(token) => client.get(url).bearer_auth(token),
    };
    let response = call
        .header(header::ACCEPT, "application/json")
        .send()
        .map_err(|_| Error::new("Could not reach the Qwen Code service"))?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut bytes = Vec::new();
    const LIMIT: u64 = 2 * 1024 * 1024;
    response
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::new("Could not read the Qwen Code response"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::new("Qwen Code response too large"));
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok(Response {
        status,
        body,
        retry_after,
    })
}
