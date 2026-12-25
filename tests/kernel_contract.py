import argparse
import contextlib
import json
import os
import platform
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
MODEL = "qwen-contract-model"
MANAGEMENT = "/v8/management"


class QwenFixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body, status=200, content_type="application/json"):
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def authorized(self):
        return self.headers.get("Authorization") == "Bearer " + self.server.access

    def do_GET(self):
        if not self.authorized():
            return self.reply({"error": "invalid_token"}, 401)
        if self.path == "/api/oauth/userinfo":
            return self.reply({"sub": "fixture/1", "email": "one@example.invalid", "member_type": self.server.plan})
        if self.path == "/v1/models":
            return self.reply({"data": [{"id": MODEL, "context_window_tokens": 32000}]})
        if self.path == "/api/v1/usage":
            return self.reply(self.server.quota)
        self.reply({}, 404)

    def do_POST(self):
        data = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if self.path.startswith("/api/oauth/"):
            form = urllib.parse.parse_qs(data.decode())
            if form.get("client_id") != ["qwen-code-cli"]:
                return self.reply({}, 401)
            if self.path == "/api/oauth/device/code" and form.get("scope") == ["model:invoke profile:read"]:
                return self.reply({"user_code": "Q-CODE", "device_code": "fixture-device", "expires_in": 60, "interval": 1})
            if self.path == "/api/oauth/token":
                if form.get("grant_type") == ["refresh_token"] and form.get("refresh_token") == [self.server.refresh]:
                    self.server.rotations += 1
                    self.server.access = f"fixture-access-{self.server.rotations}"
                    self.server.refresh = f"fixture-refresh-{self.server.rotations}"
                elif form.get("device_code") != ["fixture-device"]:
                    return self.reply({"error": "invalid_grant"}, 400)
                return self.reply({"access_token": self.server.access, "refresh_token": self.server.refresh,
                                   "expires_in": 3600 if self.server.rotations else 6, "token_type": "Bearer"})
        if self.path == "/v1/chat/completions" and self.authorized():
            request = json.loads(data)
            if request["model"] != MODEL:
                return self.reply({}, 404)
            common = {"id": "chatcmpl-fixture", "created": 1, "model": MODEL}
            if request.get("stream"):
                packet = {**common, "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"content": "hello"}}]}
                stop = {**packet, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}
                return self.reply(f"data: {json.dumps(packet)}\n\ndata: {json.dumps(stop)}\n\ndata: [DONE]\n\n".encode(), content_type="text/event-stream")
            return self.reply({**common, "object": "chat.completion", "choices": [{"index": 0, "finish_reason": "stop",
                               "message": {"role": "assistant", "content": "hello"}}]})
        self.reply({}, 404)


def build_fixture(origin):
    env = {**os.environ, "QWEN_TEST_AUTH_URL": origin + "/api/oauth", "QWEN_TEST_API_URL": origin + "/v1"}
    result = subprocess.run(["cargo", "build", "--locked", "--manifest-path", str(ROOT / "Cargo.toml"),
                             "--example", "qwen_loopback_fixture", "--message-format=json"],
                            check=True, stdout=subprocess.PIPE, text=True, env=env)
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event.get("target", {}).get("name") == "qwen_loopback_fixture":
            return next(Path(p) for p in event["filenames"] if Path(p).suffix in {".dll", ".so", ".dylib"})
    raise RuntimeError("Cargo did not produce the fixture plugin")


def wait_for(check, description, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.2)
    raise RuntimeError(f"Timed out waiting for {description}")


def run_contract(directory, exe, library, gateway=None):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def api(path, body=None, method=None, stream=False):
        key = "fixture-admin" if path.startswith(MANAGEMENT) else "fixture-client"
        request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", method=method,
                                         data=None if body is None else json.dumps(body).encode(),
                                         headers={"Authorization": "Bearer " + key, "Content-Type": "application/json"})
        with opener.open(request, timeout=12) as result:
            data = result.read()
            return data.decode() if stream else json.loads(data)

    os_name = {"win32": "windows", "darwin": "darwin", "linux": "linux"}[sys.platform]
    arch = {"amd64": "amd64", "x86_64": "amd64", "aarch64": "arm64", "arm64": "arm64"}[platform.machine().lower()]
    plugin_dir = directory / "plugins" / os_name / arch
    plugin_dir.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(library, plugin_dir / ("qwen-code-oauth" + library.suffix))
    config = directory / "config.yaml"
    config.write_text(f"""config-version: 8
server: {{host: 127.0.0.1, port: {port}}}
management: {{secret-key: fixture-admin, disable-control-panel: true, disable-auto-update-panel: true}}
access: {{api-keys: [fixture-client]}}
oauth: {{auth-dir: ./auth}}
plugins: {{enabled: true, dir: {json.dumps(str(directory / 'plugins'))}, configs: {{qwen-code-oauth: {{enabled: true}}}}}}
""", encoding="utf-8")

    @contextlib.contextmanager
    def core():
        with (directory / "kernel.log").open("a", encoding="utf-8") as log:
            process = subprocess.Popen([str(exe), "-config", str(config), "-local-model"], cwd=directory,
                                       stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            try:
                def started():
                    if process.poll() is not None:
                        raise RuntimeError("CPA exited before startup")
                    try:
                        return bool(api(MANAGEMENT + "/config"))
                    except urllib.error.URLError:
                        return False
                wait_for(started, "the kernel")
                yield
            finally:
                process.terminate()
                process.wait(timeout=10)

    def complete(stream=False):
        body = {"model": MODEL, "messages": [{"role": "user", "content": "fixture"}], "stream": stream}
        reply = api("/v1/chat/completions", body, stream=stream)
        if stream:
            assert "hello" in reply and "[DONE]" in reply, reply
        else:
            assert reply["choices"][0]["message"]["content"] == "hello", reply

    def listed():
        return any(model["id"] == MODEL for model in api("/v1/models")["data"])

    def registered():
        return next((p for p in api(MANAGEMENT + "/plugins")["plugins"]
                     if p["id"] == "qwen-code-oauth" and p.get("registered") and p.get("effective_enabled")), None)

    def oauth_result(state, expected):
        event = api(MANAGEMENT + "/oauth/status?state=" + state)
        if event["status"] == "wait":
            return None
        assert event["status"] == expected, event
        return event

    def quota():
        credential = next(item for item in api(MANAGEMENT + "/credentials")["files"]
                          if item.get("provider") == "qwen-code")
        return api(MANAGEMENT + "/plugins/qwen-code-oauth/quota", {"auth_index": credential["auth_index"]})

    with core():
        plugins = api(MANAGEMENT + "/plugins")
        assert Path(plugins["plugins_dir"]).resolve() == (directory / "plugins").resolve(), plugins
        plugin = wait_for(registered, "Qwen Code plugin activation")
        entry, = json.loads((ROOT / "registry.json").read_text(encoding="utf-8"))["plugins"]
        assert plugin["supports_oauth"] and plugin["oauth_provider"] == "qwen-code", plugin
        assert plugin["supports_quota"] and plugin["quota_provider"] == "qwen-code", plugin
        assert plugin["metadata"]["github_repository"] == entry["repository"], plugin
        assert plugin["metadata"]["version"] == entry["version"], plugin
        if gateway is None:
            return

        cancelled = api(MANAGEMENT + "/oauth/auth-url?provider=qwen-code")["state"]
        api(MANAGEMENT + "/oauth/session?state=" + cancelled, method="DELETE")
        assert api(MANAGEMENT + "/oauth/status?state=" + cancelled)["status"] == "error"
        assert not list((directory / "auth").glob("qwen-code-*.json"))

        rejected = api(MANAGEMENT + "/oauth/auth-url?provider=qwen-code")["state"]
        denial = wait_for(lambda: oauth_result(rejected, "error"), "membership rejection")
        assert "Plus or Pro" in denial.get("error", ""), denial
        assert not list((directory / "auth").glob("*.json")) and not listed()

        gateway.plan = "plus"
        grant = api(MANAGEMENT + "/oauth/auth-url?provider=qwen-code")
        assert urllib.parse.urlparse(grant["url"]).hostname == "chat.qwen.ai" and "Q-CODE" in grant["url"]
        assert "fixture-device" not in json.dumps(grant)

        wait_for(lambda: oauth_result(grant["state"], "ok"), "device authorization")
        wait_for(listed, "the account model catalog")
        complete()
        complete(stream=True)
        usage = quota()
        assert usage["subscription"]["tierName"] == "Plus", usage
        bucket, = usage["groups"][0]["buckets"]
        assert bucket["remainingFraction"] == 0.75 and bucket["resetTime"], bucket
        gateway.quota["remainingPercent"] = 0
        assert quota()["groups"][0]["buckets"][0]["remainingFraction"] == 0
        gateway.quota["remainingPercent"] = 100
        assert quota()["groups"][0]["buckets"][0]["remainingFraction"] == 1
        gateway.quota["status"] = "PENDING"
        try:
            quota()
            raise AssertionError("pending usage was reported as an allowance")
        except urllib.error.HTTPError as error:
            assert error.code == 502 and "being prepared" in error.read().decode()
        gateway.quota["status"] = "ACTIVE"
        name = next((directory / "auth").glob("qwen-code-*.json")).name
        wait_for(lambda: gateway.rotations > 0, "automatic renewal of the short-lived token")
        before_refresh = gateway.rotations
        api(MANAGEMENT + "/credentials/refresh", {"name": name})
        wait_for(lambda: gateway.rotations > before_refresh, "explicit refresh token rotation")
        assert json.loads((directory / "auth" / name).read_text(encoding="utf-8"))["refresh_token"] == gateway.refresh
        complete()
        assert quota()["groups"][0]["buckets"][0]["remainingFraction"] == 1
    with core():
        wait_for(listed, "model restoration after restart")
        complete()
        assert quota()["groups"][0]["buckets"][0]["remainingFraction"] == 1


def check_kernel(exe, library, gateway=None):
    with tempfile.TemporaryDirectory(prefix="qwen-oauth-core-") as work:
        directory = Path(work)
        try:
            run_contract(directory, exe, library, gateway)
        except Exception:
            log = directory / "kernel.log"
            if log.exists():
                print(log.read_text(encoding="utf-8", errors="replace")[-5000:], file=sys.stderr)
            raise


def check_release(exe, archive):
    extension = {"win32": "dll", "darwin": "dylib", "linux": "so"}[sys.platform]
    member = f"qwen-code-oauth.{extension}"
    with tempfile.TemporaryDirectory(prefix="qwen-oauth-release-") as work, zipfile.ZipFile(archive) as bundle:
        assert bundle.namelist() == [member], bundle.namelist()
        library = Path(work) / member
        library.write_bytes(bundle.read(member))
        check_kernel(exe, library)
    print(f"Release plugin loaded from {archive.name}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--core", type=Path, required=True)
    parser.add_argument("--release-zip", type=Path, help="also load the packaged, native-host plugin in an isolated kernel")
    args = parser.parse_args()
    exe = args.core.resolve(strict=True)
    if args.release_zip:
        check_release(exe, args.release_zip)
    with ThreadingHTTPServer(("127.0.0.1", 0), QwenFixture) as gateway:
        gateway.access, gateway.refresh, gateway.rotations = "fixture-access", "fixture-refresh", 0
        gateway.plan = "lite"
        gateway.quota = {"status": "ACTIVE", "remainingPercent": 75,
                         "resetAt": 1800000000000, "memberType": "plus"}
        thread = threading.Thread(target=gateway.serve_forever, daemon=True)
        thread.start()
        try:
            origin = f"http://127.0.0.1:{gateway.server_port}"
            library = build_fixture(origin)
            check_kernel(exe, library, gateway)
        finally:
            gateway.shutdown()
            thread.join()
    print("Qwen Code OAuth sign-in, cancellation, membership denial, catalog, chat, SSE, quota, refresh and restart passed")
