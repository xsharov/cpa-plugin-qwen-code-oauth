use crate::{
    api::{Api, Error, Result},
    credential, login, quota,
};
use serde_json::{json, Value};
use std::sync::LazyLock;

pub(crate) const PROVIDER: &str = "qwen-code";
pub(crate) const CLIENT_ID: &str = "qwen-code-cli";
pub(crate) const USER_AGENT: &str = concat!("CPA-Qwen-Code-OAuth/", env!("CARGO_PKG_VERSION"));
pub(crate) static LOGINS: LazyLock<login::Logins> = LazyLock::new(login::Logins::default);

pub(crate) fn dispatch(method: &str, request: &Value, api: &Api<'_>) -> Result<Value> {
    match method {
        "plugin.register" | "plugin.reconfigure" => Ok(json!({
            "schema_version": 10,
            "metadata": {"Name": "Qwen Code", "Version": env!("CARGO_PKG_VERSION"), "Author": env!("CARGO_PKG_AUTHORS"),
                         "GitHubRepository": env!("CARGO_PKG_REPOSITORY")},
            "capabilities": {"auth_provider": true, "model_provider": true, "quota_provider": true}
        })),
        "plugin.quiesce" => Ok(json!({"quiesced":true})),
        "plugin.shutdown" => {
            LOGINS.clear();
            Ok(json!({"shutdown":true}))
        }
        "auth.identifier" => Ok(
            json!({"identifier": PROVIDER, "entries": [{"identifier": PROVIDER, "name": "Qwen Code"}]}),
        ),
        "auth.login.start" => LOGINS.start(api),
        "auth.login.poll" => LOGINS.poll(request, api),
        "auth.parse" => credential::parse(request),
        "auth.refresh" => credential::refresh(request, api),
        "model.static" => Ok(json!({"Provider": PROVIDER, "Models": []})),
        "model.for_auth" => credential::models(request, api),
        "quota.identifier" => Ok(json!({"identifier": PROVIDER})),
        "quota.describe" => Ok(json!({
            "supported_providers": [PROVIDER],
            "display_name": "Qwen Code",
            "supports_reset": false
        })),
        "quota.fetch" => quota::fetch(request, api),
        "quota.reset" => Ok(json!({
            "success": false,
            "message": "Qwen subscription credits cannot be reset by the plugin"
        })),
        _ => Err(Error::new("Unsupported Qwen Code plugin method")),
    }
}
