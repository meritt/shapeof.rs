import hashlib
import json
import sys
import tomllib
from pathlib import Path


def require(condition, message):
    if not condition:
        raise SystemExit(message)


directory, tag, commit = sys.argv[1:]
directory = Path(directory)
workspace = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]
package = json.loads(Path("packages/npm/package.json").read_text())
manifest = json.loads((directory / "release-manifest.json").read_text())
version = workspace["version"]
require(tag == f"v{version}" and package["version"] == version, "Tag and package versions differ")
require(
    manifest["name"] == "shapeof" and manifest["version"] == version
    and manifest["commit"] == commit and manifest["dirty"] is False,
    "Release manifest does not describe the clean tagged commit",
)
npm = f"shapeof-{tag}-npm.tgz"
swift = f"shapeof-{tag}-xcframework.zip"
expected = {npm, swift, "SHA256SUMS", "release-manifest.json"}
require({p.name for p in directory.iterdir()} == expected, "Unexpected release contents")
require(all(p.is_file() and not p.is_symlink() for p in directory.iterdir()), "Expected regular files")
files = manifest["files"]
require(len(files) == 2 and {f["name"] for f in files} == {npm, swift}, "Unexpected manifest entries")
checksums = {}
for entry in files:
    path = directory / entry["name"]
    with path.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    require(entry["sha256"] == digest and entry["size"] == path.stat().st_size, f"Incorrect digest or size: {path.name}")
    checksums[path.name] = digest
    if path.name == npm:
        require(entry["product"] == "npm" and entry["package"] == package["name"], "Incorrect npm identity")
    else:
        require(entry["product"] == "xcframework" and entry["swiftpm_checksum"] == digest, "Incorrect Swift identity")

sums = (directory / "SHA256SUMS").read_text().splitlines()
require(sorted(sums) == sorted(f"{digest}  {name}" for name, digest in checksums.items()), "Incorrect SHA256SUMS")
url = f'{workspace["repository"]}/releases/download/{tag}/{swift}'
pin = f'let release: (url: String, checksum: String)? = (url: "{url}", checksum: "{checksums[swift]}")'
require([s for s in Path("Package.swift").read_text().splitlines() if s.startswith("let release:")] == [pin],
        "Package.swift does not pin the verified ZIP")
tools = manifest["tools"]
rust = tomllib.loads(Path("rust-toolchain.toml").read_text())["toolchain"]["channel"]
require(
    tools["rustc"].startswith(f"rustc {rust} ") and tools["node"] == f'v{Path(".nvmrc").read_text().strip()}'
    and tools["pnpm"] == package["devEngines"]["packageManager"]["version"]
    and tools["binaryen"] == "133" and tools["xcode"] == f'Xcode {Path(".xcode-version").read_text().strip()}',
    "Release tool versions differ from the pinned build",
)
