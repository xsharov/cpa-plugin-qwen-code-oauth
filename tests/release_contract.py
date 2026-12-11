import argparse
import hashlib
import io
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path

CORE_VERSION = "8.1.18"
CORE_DIGESTS = {
    "darwin_amd64": "0d964c9d6ead108f9e95a2d5637bb77b17e991b14506f51b5625151d191cb136",
    "darwin_arm64": "dedbb5b69e4f84dfc3624a9f3daff60b185df7e88c358c42948fe858b0cbaafb",
    "linux_amd64": "67ee9854c9ce27646a42d9a42d274a463d5120e4824ecf7289a6edb3f9ce7c1c",
    "linux_arm64": "917b530a14111b1a27d3f0e24a1623685936bdff324044c2a1bd09b7dabf0301",
    "windows_amd64": "a15472d6e23b3931d34551d029922c7d1d173a3230ffe79b468f0d151f8c79c5",
    "windows_arm64": "1eccac9d201b8dcec3c46aea987dd4b61a81315e152366df417f98d438e2d05b",
}


def fetch_core(platform, directory):
    os_name, arch = platform.split("_")
    upstream_arch = "aarch64" if arch == "arm64" else arch
    windows = os_name == "windows"
    suffix = "zip" if windows else "tar.gz"
    filename = f"CLIProxyAPI_{CORE_VERSION}_{os_name}_{upstream_arch}.{suffix}"
    url = f"https://github.com/router-for-me/CLIProxyAPI/releases/download/v{CORE_VERSION}/{filename}"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != CORE_DIGESTS[platform]:
        raise ValueError(f"Unexpected SHA-256 for {filename}")

    binary = directory / ("cli-proxy-api.exe" if windows else "cli-proxy-api")
    if windows:
        with zipfile.ZipFile(io.BytesIO(data)) as archive, archive.open(binary.name) as source, binary.open("wb") as out:
            shutil.copyfileobj(source, out)
    else:
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            member, = (item for item in archive if item.isfile() and Path(item.name).name == binary.name)
            with archive.extractfile(member) as source, binary.open("wb") as out:
                shutil.copyfileobj(source, out)
        binary.chmod(0o755)
    return binary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Test a native release ZIP against a pinned stock CLIProxyAPI build")
    parser.add_argument("platform", choices=sorted(CORE_DIGESTS))
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    if not args.archive.name.endswith(f"_{args.platform}.zip"):
        parser.error("The release ZIP must match the selected platform")
    with tempfile.TemporaryDirectory(prefix="qwen-stock-core-") as work:
        core = fetch_core(args.platform, Path(work))
        test = Path(__file__).with_name("kernel_contract.py")
        subprocess.run([sys.executable, str(test), "--core", str(core), "--release-zip",
                        str(args.archive.resolve(strict=True))], check=True)
