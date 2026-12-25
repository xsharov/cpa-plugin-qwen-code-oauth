# Qwen Code OAuth for CLIProxyAPI

[Русский](README.ru.md)

Connect CLIProxyAPI to a **Qwen Plus or Pro** subscription from `chat.qwen.ai`. Sign in through your browser to use the models available to your account. The plugin refreshes your tokens, and CLIProxyAPI sends chat and streaming requests through its built-in OpenAI-compatible handler. Tested with CLIProxyAPI **8.1.18**. [Qwen Code authentication guide](https://github.com/QwenLM/qwen-code/blob/main/docs/users/configuration/auth.md)

Release ZIPs are available for macOS (`darwin`), Linux (`linux`) and Windows (`windows`), each on `amd64` and `arm64`. Choose the OS and CPU architecture of your CLIProxyAPI binary. The ZIP contains `qwen-code-oauth.dylib` on macOS, `qwen-code-oauth.so` on Linux, or `qwen-code-oauth.dll` on Windows.

## Install in EasyCLIProxyAPI on Windows x64

1. Download the Windows x64 ZIP and `checksums.txt` from GitHub Releases. You can also use the GitHub CLI command below. [Latest release](https://github.com/xsharov/cpa-plugin-qwen-code-oauth/releases/latest)

   ```powershell
   gh release download v0.1.1 --repo xsharov/cpa-plugin-qwen-code-oauth --pattern 'qwen-code-oauth_0.1.1_windows_amd64.zip' --pattern 'checksums.txt'
   ```

2. Check the ZIP's SHA-256 against `checksums.txt` and extract it. In EasyCLIProxyAPI, open **Plugins → Install local plugin** and select `qwen-code-oauth.dll`. Enable plugin support and the **Qwen Code** plugin. Restart the core if prompted.
3. Open **OAuth**, select **Sign In** on the **Qwen Code** card and approve access in your browser. Return to EasyCLIProxyAPI. The core checks the sign-in status and saves the account.
4. Choose a model from the account's catalog and send a standard or streaming chat request to your existing CLIProxyAPI endpoint using your CLIProxyAPI client API key.

If your version has no **Install local plugin** action, extract the DLL to `cpa-core/plugins/windows/amd64/` under the folder containing `EasyCLIProxyAPI.exe`. Create the folders if needed. If you set a custom `plugins.dir`, use its `windows/amd64/` subfolder. Start or restart the core after copying the DLL.

If you use an experimental EasyCLIProxyAPI build with the bundled `ecpa-qwen-oauth` plugin, disable it before enabling this one. Both register the provider ID `qwen-code`. In that build, use **Sign in** on the installed plugin's row under **Plugins**. The built-in Qwen Code card can re-enable the experimental plugin.

## Install in standalone CLIProxyAPI

Copy the library to the core's `plugins/<GOOS>/<GOARCH>/` directory, for example `plugins/windows/amd64/`. Merge these settings into the existing `plugins` section of your configuration file.

```yaml
plugins:
  enabled: true
  configs:
    qwen-code-oauth:
      enabled: true
```

Use `qwen-code-oauth` as the installation ID and `qwen-code` as the OAuth provider ID. To sign in through the v8 management API, send `GET /v8/management/oauth/auth-url?provider=qwen-code`. Open the returned `url` in your browser, then poll `GET /v8/management/oauth/status?state=…` with the returned `state`. Use your CLIProxyAPI management key for both calls. Once the status is `ok`, list the account's models with `GET /v1/models` using your client API key.

To use this repository directly as a plugin store source, add its public registry URL to `plugins.store-sources`. [Plugin registry](https://raw.githubusercontent.com/xsharov/cpa-plugin-qwen-code-oauth/main/registry.json) [CLIProxyAPI plugin and release format](https://help.router-for.me/plugin/development.html)

## Subscription quota

The plugin also registers a native CPA quota provider for `qwen-code`. Refresh
the account in CPA's Quota Management page to see the Plus/Pro plan, remaining
weekly subscription-credit percentage, and next reset time. It uses the account's
existing OAuth credential to query `https://api.qwen.ai/api/v1/usage`, the same
usage endpoint used by Qwen Code. No extra API key or browser cookie is needed.

The server's `remainingPercent` is converted to CPA's remaining fraction, and
`resetAt` is converted from Unix milliseconds to an RFC 3339 timestamp. This is
the server-reported subscription allowance, separate from local request/token
statistics. Missing or invalid percentages, pending usage, and upstream errors
are shown as errors rather than an invented empty or full quota. Invalid or
missing reset times are omitted. Resetting subscription credits is unsupported.

## Credentials

The plugin uses the Qwen Code OAuth device flow and checks your subscription before saving the account. It refreshes tokens and fetches the model catalog from Qwen's subscription gateway. The plugin uses fixed Qwen service URLs and rejects redirects on OAuth requests. CLIProxyAPI stores the access and refresh tokens in its standard credential files. Restrict access to the credentials directory and its backups.

## Build and test

You need a Rust compiler and linker for your target platform, plus Python 3.11 or later for packaging and integration testing. On Windows, use the Rust MSVC toolchain and Visual Studio C++ Build Tools.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python scripts/package.py
python tests/kernel_contract.py --core /path/to/cli-proxy-api --release-zip dist/qwen-code-oauth_0.1.1_windows_amd64.zip
```

The packaging script writes a ZIP for the host platform and `checksums.txt` to `dist/`. For a different platform, install the matching Rust target and linker, then pass `--target <triple>` to the script. Run the integration test on the target platform with the corresponding core binary and ZIP.

The integration test loads the release library into an isolated CLIProxyAPI core. A separate test build uses a local Qwen simulator to check sign-in, cancellation, rejection of accounts without a subscription, model discovery, chat, streaming, quota discovery and normalization, token rotation and recovery after a core restart. Testing with a paid subscription requires the account holder to approve sign-in in their browser.

To prepare a release, run the **Build release archives** workflow on the release commit. Each native runner runs the unit and kernel tests. The final `release-assets` artifact contains the six ZIPs and a single `checksums.txt` for upload to GitHub Releases.
