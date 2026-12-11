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


def release_version():
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    entry, = json.loads((ROOT / "registry.json").read_text(encoding="utf-8"))["plugins"]
    version = manifest["version"]
    if (entry["id"], entry["version"], entry["repository"]) != (PLUGIN_ID, version, manifest["repository"]):
        raise ValueError("registry.json must match the plugin ID, Cargo version and repository")
    return version


def write_checksums(output, archives):
    sums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(archives))
    (output / "checksums.txt").write_bytes(sums.encode("ascii"))


def assemble(output):
    version = release_version()
    expected = {
        f"{PLUGIN_ID}_{version}_{os_name}_{arch}.zip": f"{PLUGIN_ID}.{extension}"
        for os_name, extension in (("darwin", "dylib"), ("linux", "so"), ("windows", "dll"))
        for arch in ("amd64", "arm64")
    }
    archives = {path.name: path for path in output.glob("*.zip")}
    if archives.keys() != expected.keys():
        missing = sorted(expected.keys() - archives.keys())
        extra = sorted(archives.keys() - expected.keys())
        raise ValueError(f"Release archive set mismatch. Missing {missing}, unexpected {extra}")
    for name, member in expected.items():
        with zipfile.ZipFile(archives[name]) as bundle:
            if bundle.namelist() != [member] or not bundle.getinfo(member).file_size or bundle.testzip():
                raise ValueError(f"{name} must contain one intact {member} at the archive root")
    write_checksums(output, archives.values())


def package(output, target):
    version = release_version()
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
    write_checksums(output, output.glob(f"{PLUGIN_ID}_{version}_*_*.zip"))
    print(archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Build a native CPA plugin release archive and checksums.txt")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--target", help="Rust target triple (defaults to the native host)")
    mode.add_argument("--assemble", action="store_true", help="Verify all six existing release ZIPs and write a combined checksums.txt")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    if args.assemble:
        assemble(args.output.resolve())
    else:
        package(args.output.resolve(), args.target)
