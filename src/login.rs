use crate::api::{field, Api, Error, Result};
use crate::{credential, PROVIDER};
use chrono::{TimeDelta, Utc};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, TryLockError},
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

enum Step {
    Device(String),
    Membership(Value),
    Finished,
}

struct Pending {
    step: Step,
    interval: u64,
    next: Instant,
}

struct Session {
    expires: Instant,
    pending: Mutex<Pending>,
}

#[derive(Default)]
pub(crate) struct Logins(Mutex<HashMap<String, Arc<Session>>>);

impl Logins {
    pub(crate) fn start(&self, api: &Api<'_>) -> Result<Value> {
        let issued = Instant::now();
        let issued_at = Utc::now();
        let data = api
            .form("device/code", &[("scope", "model:invoke profile:read")])?
            .success("device authorization")?;
        let seconds = data["expires_in"]
            .as_u64()
            .filter(|s| *s > 0 && *s <= 86_400)
            .ok_or_else(|| Error::new("Invalid Qwen Code device code lifetime"))?;
        let interval = data["interval"].as_u64().unwrap_or(5).clamp(1, seconds);
        let device = field(&data, "device_code")?;
        let code = field(&data, "user_code")?;
        let mut url = Url::parse("https://chat.qwen.ai/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("user_code", code),
            ("client", "plugin"),
            ("entry", "qwen_code"),
            ("paywallScene", "plugin"),
        ]);
        let state = Uuid::new_v4().simple().to_string();
        let expires = issued + Duration::from_secs(seconds);
        let mut sessions = self
            .0
            .lock()
            .map_err(|_| Error::new("Qwen Code session storage unavailable"))?;
        sessions.retain(|_, session| session.expires > Instant::now());
        if sessions.len() >= 256 {
            return Err(Error::new("Too many pending Qwen Code sign-ins"));
        }
        sessions.insert(
            state.clone(),
            Arc::new(Session {
                expires,
                pending: Mutex::new(Pending {
                    step: Step::Device(device.into()),
                    interval,
                    next: issued + Duration::from_secs(interval),
                }),
            }),
        );
        Ok(
            json!({"Provider":PROVIDER, "State":state, "URL":url, "ExpiresAt":issued_at + TimeDelta::seconds(seconds as i64)}),
        )
    }

    pub(crate) fn poll(&self, request: &Value, api: &Api<'_>) -> Result<Value> {
        let session = {
            let mut sessions = self
                .0
                .lock()
                .map_err(|_| Error::new("Qwen Code session storage unavailable"))?;
            sessions.retain(|_, s| s.expires > Instant::now());
            sessions
                .get(field(request, "State")?)
                .cloned()
                .ok_or_else(|| Error::new("Qwen Code authorization expired. Sign in again"))?
        };
        let mut pending = match session.pending.try_lock() {
            Ok(p) => p,
            Err(TryLockError::WouldBlock) => return Ok(json!({"Status":"pending"})),
            Err(_) => return Err(Error::new("Qwen Code session unavailable")),
        };
        if Instant::now() < pending.next {
            return Ok(json!({"Status":"pending"}));
        }
        let result = pending.advance(api, session.expires);
        if result.as_ref().is_err() || result.as_ref().is_ok_and(|v| v["Status"] == "success") {
            pending.step = Step::Finished;
        }
        result
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut sessions) = self.0.lock() {
            sessions.clear();
        }
    }
}

impl Pending {
    fn wait(&mut self, delay: u64, expires: Instant) -> Result<Value> {
        self.next = Instant::now()
            .checked_add(Duration::from_secs(delay))
            .unwrap_or(expires)
            .min(expires);
        Ok(json!({"Status":"pending"}))
    }

    fn advance(&mut self, api: &Api<'_>, expires: Instant) -> Result<Value> {
        if let Step::Device(device) = &self.step {
            let response = match api.form(
                "token",
                &[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", device),
                ],
            ) {
                Ok(response) => response,
                Err(_) => return self.wait(self.interval, expires),
            };
            if response.status == 400 && response.body["error"] == "slow_down" {
                self.interval = self.interval.saturating_add(5);
                return self.wait(self.interval, expires);
            }
            if (response.status == 400 && response.body["error"] == "authorization_pending")
                || response.status == 429
                || response.status >= 500
            {
                return self.wait(self.interval.max(response.retry_after), expires);
            }
            let token = response.success("device authorization")?;
            let mut record = json!({});
            credential::apply_tokens(&mut record, &token, Utc::now())?;
            self.step = Step::Membership(record);
        }
        let Step::Membership(record) = &self.step else {
            return Ok(json!({"Status":"pending"}));
        };
        let response = match api.get(
            &format!("{}/userinfo", crate::AUTH_URL),
            field(record, "access_token")?,
        ) {
            Ok(response) => response,
            Err(_) => return self.wait(self.interval, expires),
        };
        if response.status == 429 || response.status >= 500 {
            return self.wait(self.interval.max(response.retry_after), expires);
        }
        let auth = credential::account(record, &response.success("membership check")?)?;
        Ok(json!({"Status":"success", "Auth":auth}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Payload, Response};
    use std::{cell::RefCell, collections::VecDeque};

    #[test]
    fn polling_obeys_device_interval_slowdown_and_retries_membership_without_redeeming_twice() {
        let replies = RefCell::new(VecDeque::from([
            (
                200,
                json!({"user_code":"AB C","device_code":"test-device-secret","expires_in":600,"interval":5}),
            ),
            (400, json!({"error":"authorization_pending"})),
            (400, json!({"error":"slow_down"})),
            (
                200,
                json!({"access_token":"a","refresh_token":"r","token_type":"Bearer","expires_in":3600}),
            ),
            (503, Value::Null),
            (
                200,
                json!({"sub":"123","email":"one@example.invalid","member_type":"Pro"}),
            ),
        ]));
        let send = |url: &str, payload: Payload<'_>| {
            match payload {
                Payload::Form(body) if url.ends_with("/device/code") => {
                    assert!(
                        body.contains("scope=model%3Ainvoke+profile%3Aread")
                            && body.contains("client_id=qwen-code-cli")
                    );
                }
                Payload::Form(body) => {
                    assert!(
                        url.ends_with("/token") && body.contains("device_code=test-device-secret")
                    );
                }
                Payload::Bearer(token) => assert!(url.ends_with("/userinfo") && token == "a"),
            }
            let (status, body) = replies.borrow_mut().pop_front().unwrap();
            Ok(Response {
                status,
                body,
                retry_after: 0,
            })
        };
        let api = Api { send: &send };
        let logins = Logins::default();
        let started = logins.start(&api).unwrap();
        assert!(!started.to_string().contains("test-device-secret"));
        let url = Url::parse(started["URL"].as_str().unwrap()).unwrap();
        assert_eq!(url.host_str(), Some("chat.qwen.ai"));
        assert!(url
            .query_pairs()
            .any(|(k, v)| k == "user_code" && v == "AB C"));
        let state = &started["State"];
        let request = json!({"State":state});
        let session = logins.0.lock().unwrap()[state.as_str().unwrap()].clone();
        assert_eq!(logins.poll(&request, &api).unwrap()["Status"], "pending");
        assert_eq!(replies.borrow().len(), 5);
        for expected_interval in [5, 10, 10] {
            session.pending.lock().unwrap().next = Instant::now();
            assert_eq!(logins.poll(&request, &api).unwrap()["Status"], "pending");
            assert_eq!(session.pending.lock().unwrap().interval, expected_interval);
        }
        session.pending.lock().unwrap().next = Instant::now();
        let complete = logins.poll(&request, &api).unwrap();
        assert_eq!(complete["Status"], "success");
        assert_eq!(complete["Auth"]["Metadata"]["sub"], "123");
        assert!(replies.borrow().is_empty());
        assert_eq!(logins.poll(&request, &api).unwrap()["Status"], "pending");
        assert!(logins
            .poll(&json!({"State":"another-login"}), &api)
            .is_err());
    }
}
