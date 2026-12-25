mod abi;
mod api;
mod credential;
mod login;
mod provider;
mod quota;

use provider::*;
const AUTH_URL: &str = "https://auth.qwen.ai/api/oauth";
const BASE_URL: &str = "https://api.qwen.ai/compatible-mode/v1";

#[cfg(test)]
mod tests;
