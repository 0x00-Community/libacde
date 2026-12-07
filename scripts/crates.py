#!/usr/bin/env python3
"""libacde and the crates it is built from, on crates.io.

  crates.py plan              the crates, their versions and whether crates.io has them
  crates.py stage DIR         stages libacde at HEAD in DIR (empty or missing), with manifests rewritten
                               and JS prebuilt for crates.io (below)
  crates.py check DIR         cargo check of the staged libacde, then again without [patch.crates-io] (what a
                               dependent builds unless it repeats the patch). Set ACDE_CHECK_TARGET to run both
                               checks for an installed Rust target with its system dependencies configured
  crates.py publish DIR       cargo publish of each staged crate crates.io does not have yet, in dependency order

What stage rewrites (only in DIR; the repositories stay as they are):
- acdom, acrender and acde-scene keep their exact crates.io dependencies;
- `publish = false` goes, the repository is this one, libacde gets a description;
- [patch.crates-io] (vendor/wgpu-hal, vendor/fontique) stays in the staged root but is not part of what crates.io
  serves: a dependent that wants the patched wgpu-hal and fontique writes the same patch in its own root.

stage needs the pinned native esbuild on PATH or in ACDEV_ESBUILD. Published crates ship the resulting modules and
require no JavaScript toolchain. publish needs `cargo login` done beforehand (the token stays in cargo's credentials). Versions on crates.io cannot be
replaced, only yanked: check before publish.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tomllib
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPOSITORY = "https://github.com/0x00-Community/libacde"
DESCRIPTION = (
    "The acde runtime library: web-compatible pages on j8 with acdom and acrender, with acde: system modules, WebGPU, WebGL"
    " and a GPU compositor"
)
RENDER_CRATES = ("acdom", "acrender", "acde-scene")


def fail(message: str) -> None:
    print(f"crates.py: {message}", file=sys.stderr)
    sys.exit(1)


def run(*args: str, cwd: Path | None = None, capture: bool = False) -> str:
    result = subprocess.run(args, cwd=cwd, check=True, text=True, stdout=subprocess.PIPE if capture else None)
    return result.stdout if capture else ""


def sub(text: str, pattern: str, repl: str, count: int = 1, flags: int = re.M) -> str:
    """re.sub that fails unless the pattern matched exactly count times."""
    new, n = re.subn(pattern, repl, text, flags=flags)
    if n != count:
        fail(f"expected {count} match(es) of {pattern!r}, found {n}")
    return new


def pins() -> dict:
    manifest = tomllib.loads(run("git", "show", "HEAD:Cargo.toml", cwd=ROOT, capture=True))
    workspace = manifest["workspace"]
    renderer = {}
    for crate in RENDER_CRATES:
        dependency = workspace["dependencies"][crate]
        if isinstance(dependency, dict):
            if {"path", "git", "registry", "package"} & dependency.keys():
                fail(f"{crate} must use its crates.io package")
            dependency = dependency["version"]
        if not dependency.startswith("="):
            fail(f"{crate} must use an exact registry version")
        renderer[crate] = dependency.removeprefix("=")
    return {"version": workspace["package"]["version"], "renderer": renderer}


def archive(repo: Path, rev: str, into: Path) -> None:
    into.mkdir(parents=True)
    tar = into.parent / f".{into.name}.tar"
    run("git", "archive", "--format=tar", "-o", str(tar), rev, cwd=repo)
    with tarfile.open(tar) as stream:
        stream.extractall(into)
    tar.unlink()


def drop_publish_false(text: str) -> str:
    return sub(text, r"^publish = false\n", "")


def pack_bundle(workspace: Path, target: Path, version: str) -> None:
    tool = shutil.which(os.environ.get("ACDEV_ESBUILD", "esbuild"))
    lock = json.loads((workspace / "js/acde.lock").read_text(encoding="utf-8"))
    pinned = {package["version"] for package in lock["packages"].values()}
    if not tool or run(tool, "--version", capture=True).strip() not in pinned:
        fail(f"staging needs pinned esbuild ({', '.join(sorted(pinned))}) on PATH or in ACDEV_ESBUILD")
    metadata = json.loads(run("cargo", "metadata", "--no-deps", "--format-version", "1", cwd=workspace, capture=True))
    package_id = next(p["id"] for p in metadata["packages"] if p["name"] == "libacde")
    result = subprocess.run(
        ["cargo", "check", "-p", "libacde", "--target-dir", str(target), "--message-format=json"],
        cwd=workspace, env=os.environ | {"ACDEV_ESBUILD": str(Path(tool).resolve())},
        text=True, stdout=subprocess.PIPE,
    )
    events = [json.loads(line) for line in result.stdout.splitlines()]
    if result.returncode:
        for event in events:
            if event["reason"] == "compiler-message" and event["message"]["level"] == "error":
                print(event["message"]["rendered"], file=sys.stderr)
        fail("bundling Cargo package failed")
    out = next((Path(e["out_dir"]) for e in events if e["reason"] == "build-script-executed" and e["package_id"] == package_id), None)
    if out is None:
        fail("cargo did not report the libacde build script output directory")
    packed = workspace / "js/packed"
    packed.mkdir()
    hashes = [version]
    for name in ("j8.js", "j8worker.js", "j8backend.js", "j8launcher.js"):
        data = (out / name).read_bytes()
        if not data:
            fail(f"empty embedded module: {name}")
        (packed / name).write_bytes(data)
        hashes.append(f"{hashlib.sha256(data).hexdigest()}  {name}")
    (packed / "SHA256SUMS").write_text("\n".join(hashes) + "\n", encoding="utf-8")


def stage(directory: Path) -> None:
    if directory.exists() and any(directory.iterdir()):
        fail(f"{directory} is not empty")
    p = pins()
    for crate, version in p["renderer"].items():
        if not on_crates_io(crate, version):
            fail(f"{crate} {version} must be available on crates.io")
    directory.mkdir(parents=True, exist_ok=True)
    lib = directory / "libacde"
    archive(ROOT, "HEAD", lib)
    manifest = lib / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    for crate in ("acde-dirs", "acde-wire"):
        text = sub(text, rf'^({crate} = \{{ )path', rf'\g<1>version = "={p["version"]}", path')
    text = sub(text, r'^(name = "libacde"\n)', rf'\g<1>description = "{DESCRIPTION}"\n')
    manifest.write_text(drop_publish_false(text), encoding="utf-8")
    for crate in ("dirs", "wire"):
        member = lib / crate / "Cargo.toml"
        member.write_text(drop_publish_false(member.read_text(encoding="utf-8")), encoding="utf-8")
    for crate in ("dirs", "wire"):
        shutil.copyfile(lib / "LICENSE", lib / crate / "LICENSE")
    wire = lib / "wire"
    (wire / "acde-api").mkdir()
    for file in ("api-level", "min-api-level"):
        shutil.copyfile(lib / "acde-api" / file, wire / "acde-api" / file)
    shutil.copytree(lib / "protocol/acompositor", wire / "protocol/acompositor")
    channel = wire / "src/channel.rs"
    channel.write_text(sub(channel.read_text(encoding="utf-8"), r'\.\./\.\./acde-api/', '../acde-api/', count=2), encoding="utf-8")
    compositor = wire / "src/acompositor.rs"
    compositor.write_text(sub(compositor.read_text(encoding="utf-8"), r'\.\./protocol/acompositor/', 'protocol/acompositor/', count=6), encoding="utf-8")
    pack_bundle(lib, directory / "target", p["version"])
    (directory / "source-commit").write_text(run("git", "rev-parse", "HEAD", cwd=ROOT, capture=True), encoding="utf-8")
    print(f"crates.py: staged in {directory}")
    plan(p)


def order(p: dict) -> list[tuple[str, str, str]]:
    """(crate, version, the staged workspace it is published from), dependencies first."""
    return [
        ("acde-dirs", p["version"], "libacde"),
        ("acde-wire", p["version"], "libacde"),
        ("libacde", p["version"], "libacde"),
    ]


def on_crates_io(crate: str, version: str) -> bool:
    request = urllib.request.Request(
        f"https://crates.io/api/v1/crates/{crate}/{version}", headers={"User-Agent": "libacde scripts/crates.py"}
    )
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            record = json.load(response)["version"]
            if record.get("yanked"):
                fail(f"{crate} {version} is yanked and cannot be reused")
            return record["num"] == version
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return False
        raise


def plan(p: dict | None = None) -> None:
    p = p or pins()
    for crate, version in p["renderer"].items():
        source = "on crates.io" if on_crates_io(crate, version) else "missing on crates.io"
        print(f"{crate} {version} ({source}, reused)")
    for crate, version, _ in order(p):
        print(f"{crate} {version} ({'on crates.io' if on_crates_io(crate, version) else 'to publish'})")


def check(directory: Path) -> None:
    lib = directory / "libacde"
    target = ["--target-dir", str(directory / "target")]
    if check_target := os.environ.get("ACDE_CHECK_TARGET"):
        target.extend(["--target", check_target])
    run("cargo", "check", "--locked", "--all-targets", *target, cwd=lib)
    print("crates.py: the staged libacde builds")
    manifest = lib / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    lock = lib / "Cargo.lock"
    locked = lock.read_bytes()
    try:
        manifest.write_text(sub(text, r"^\[patch\.crates-io\]\n(?:.+\n)*", ""), encoding="utf-8")
        run("cargo", "check", *target, cwd=lib)
        print("crates.py: and without [patch.crates-io]")
    finally:
        manifest.write_text(text, encoding="utf-8")
        lock.write_bytes(locked)


def publish(directory: Path) -> None:
    head = run("git", "rev-parse", "HEAD", cwd=ROOT, capture=True)
    marker = directory / "source-commit"
    if not marker.is_file() or marker.read_text(encoding="utf-8") != head:
        fail("staged sources do not match HEAD; stage the release again")
    p = pins()
    wire_target = os.environ.get("ACDE_WIRE_TARGET")
    if sys.platform != "linux" and not wire_target and not on_crates_io("acde-wire", p["version"]):
        fail("set ACDE_WIRE_TARGET to an installed Linux Rust target to verify acde-wire")
    for crate, version, workspace in order(p):
        if on_crates_io(crate, version):
            print(f"crates.py: {crate} {version} is on crates.io")
            continue
        print(f"crates.py: publishing {crate} {version}", flush=True)
        target = ["--target", wire_target] if crate == "acde-wire" and wire_target else []
        run("cargo", "publish", "--allow-dirty", "-p", crate, "--target-dir", str(directory / "target"), *target,
            cwd=directory / workspace)
        print(f"crates.py: published {crate} {version}")


def main(args: list[str]) -> None:
    if args in ([], ["-h"], ["--help"]):
        print(__doc__.strip())
    elif args == ["plan"]:
        plan()
    elif len(args) == 2 and args[0] in ("stage", "check", "publish"):
        {"stage": stage, "check": check, "publish": publish}[args[0]](Path(args[1]).resolve())
    else:
        print(__doc__.strip(), file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main(sys.argv[1:])
