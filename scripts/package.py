import argparse
import hashlib
import json
import subprocess
import tomllib
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PLUGIN_ID = "qwen-code-oauth"


def platform_names(triple):
    architecture = {"x86_64": "amd64", "aarch64": "arm64"}.get(triple.split("-")[0])
    for rust_os, go_os, extension in [("windows", "windows", "dll"), ("linux", "linux", "so"), ("darwin", "darwin", "dylib")]:
        if architecture and rust_os in triple.split("-"):
            return go_os, architecture, extension
    raise ValueError(f"Unsupported release target: {triple}")


def package(output, target):
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    entry, = json.loads((ROOT / "registry.json").read_text(encoding="utf-8"))["plugins"]
    version = manifest["version"]
    if (entry["id"], entry["version"], entry["repository"]) != (PLUGIN_ID, version, manifest["repository"]):
        raise ValueError("registry.json must match the plugin ID, Cargo version and repository")
    if target:
        triple = target
    else:
        rust = subprocess.check_output(["rustc", "-vV"], text=True)
        triple = next(line.removeprefix("host: ") for line in rust.splitlines() if line.startswith("host: "))
    go_os, arch, ext = platform_names(triple)
    command = ["cargo", "build", "--release", "--lib", "--locked", "--message-format=json"]
    if target:
        command.extend(["--target", target])
    result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    library = None
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event.get("reason") == "compiler-message":
            print(event["message"].get("rendered", ""))
        if event.get("target", {}).get("name") == "qwen_code_oauth":
            library = next((Path(p) for p in event.get("filenames", []) if Path(p).suffix == "." + ext), library)
    result.check_returncode()
    if not library or not library.is_file():
        raise RuntimeError("Cargo did not produce the native provider library")
    output.mkdir(parents=True, exist_ok=True)
    archive = output / f"{PLUGIN_ID}_{version}_{go_os}_{arch}.zip"
    member = zipfile.ZipInfo(f"{PLUGIN_ID}.{ext}")
    member.create_system = 3
    member.external_attr = 0o100755 << 16
    with zipfile.ZipFile(archive, "w") as bundle:
        bundle.writestr(member, library.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    entries = sorted(output.glob(f"{PLUGIN_ID}_{version}_*_*.zip"))
    sums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in entries)
    (output / "checksums.txt").write_bytes(sums.encode("ascii"))
    print(archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Build a native CPA plugin release archive and checksums.txt")
    parser.add_argument("--target", help="Rust target triple (defaults to the native host)")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    package(args.output.resolve(), args.target)
