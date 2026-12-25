#[path = "../../src/abi.rs"]
mod abi;
#[path = "../../src/api.rs"]
mod api;
#[path = "../../src/credential.rs"]
mod credential;
#[path = "../../src/login.rs"]
mod login;
#[path = "../../src/provider.rs"]
mod provider;
#[path = "../../src/quota.rs"]
mod quota;

use provider::*;
const AUTH_URL: &str = match option_env!("QWEN_TEST_AUTH_URL") {
    Some(url) => url,
    None => "http://127.0.0.1:1/api/oauth",
};
const BASE_URL: &str = match option_env!("QWEN_TEST_API_URL") {
    Some(url) => url,
    None => "http://127.0.0.1:1/v1",
};
