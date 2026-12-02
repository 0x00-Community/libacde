#!/usr/bin/env python3
"""libacde and the crates it is built from, on crates.io.

  crates.py plan              the crates, their versions and whether crates.io has them
  crates.py stage DIR         writes the crates' sources into DIR (empty or missing): libacde at HEAD, the blitz fork
                               from the vendored source tree, and acss at the commit the fork pins, with
                               manifests rewritten and JS prebuilt for crates.io (below)
  crates.py check DIR         cargo check of the staged libacde, then again without [patch.crates-io] (what a
                               dependent builds unless it repeats the patch)
  crates.py publish DIR       cargo publish of each staged crate crates.io does not have yet, in dependency order

What stage rewrites (only in DIR; the repositories stay as they are):
- a git dependency becomes a path dependency on its staged copy with an exact version; a crate pinned at a commit is
  published as <version>-git.<commit> (<version>.git.<commit> when the version is already a prerelease). The bundled
  scene and Blitz use their vendored tree hashes, and Blitz versions also record the scene tree hash;
- the blitz fork's crates are published as acde-blitz-* (blitz-* on crates.io is upstream's); dependents keep the
  names blitz-* through `package =`, so the code does not change. acss_taffy and debug_timer keep their names;
- an acss release whose crate records the exact pin is reused from crates.io;
- taffy (upstream DioxusLabs/taffy at a commit) is not staged: it must already be on crates.io as acde-taffy at
  <version>-git.<commit> (published by hand, its lib named taffy);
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
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPOSITORY = "https://github.com/0x00-Community/libacde"
DESCRIPTION = (
    "The acde runtime library: web-compatible pages on V8 and a Blitz fork, with acde: system modules, WebGPU, WebGL"
    " and a GPU compositor"
)
BLITZ_CRATES = ["blitz-traits", "blitz-fonts", "blitz-dom", "blitz-paint"]
TAFFY_URL = "https://github.com/DioxusLabs/taffy"
ACSS_REGISTRY_RELEASES = {"f260e145846cad07930614b7099dd45d1fe3658e": "0.0.24"}


def fail(message: str) -> None:
    print(f"crates.py: {message}", file=sys.stderr)
    sys.exit(1)


def run(*args: str, cwd: Path | None = None, capture: bool = False) -> str:
    result = subprocess.run(args, cwd=cwd, check=True, text=True, stdout=subprocess.PIPE if capture else None)
    return result.stdout if capture else ""


def git_version(version: str, rev: str) -> str:
    short = rev[:7]
    if short.isdigit():  # a numeric prerelease identifier may not have a leading zero, and sorts as a number
        short = "g" + short
    return f"{version}{'.' if '-' in version else '-'}git.{short}"


def sub(text: str, pattern: str, repl: str, count: int = 1, flags: int = re.M) -> str:
    """re.sub that fails unless the pattern matched exactly count times."""
    new, n = re.subn(pattern, repl, text, flags=flags)
    if n != count:
        fail(f"expected {count} match(es) of {pattern!r}, found {n}")
    return new


def field(text: str, name: str) -> str:
    match = re.search(rf'^{name} = "([^"]+)"', text, re.M)
    if not match:
        fail(f"no {name} in a manifest")
    return match[1]


def git_dep(text: str, key: str) -> tuple[str, str]:
    match = re.search(rf'^{re.escape(key)} = \{{ git = "([^"]+)", rev = "([0-9a-f]{{40}})"', text, re.M)
    if not match:
        fail(f"no git dependency {key} pinned at a full commit")
    return match[1], match[2]


def pins() -> dict:
    """Every pinned commit and the version each crate gets, from libacde's and the blitz fork's manifests."""
    root = run("git", "show", "HEAD:Cargo.toml", cwd=ROOT, capture=True)
    blitz_tree = run("git", "rev-parse", "HEAD:vendor/blitz", cwd=ROOT, capture=True).strip()
    blitz = run("git", "show", "HEAD:vendor/blitz/Cargo.toml", cwd=ROOT, capture=True)
    scene_tree = run("git", "rev-parse", "HEAD:scene", cwd=ROOT, capture=True).strip()
    scene = run("git", "show", "HEAD:scene/Cargo.toml", cwd=ROOT, capture=True)
    scene_version = git_version(field(scene, "version"), scene_tree)
    if not re.search(r'^acde-scene = \{ path = "\.\./\.\./scene" \}$', blitz, re.M):
        fail("the blitz fork must use the enclosing libacde checkout's scene crate")
    acss_url, acss_rev = git_dep(blitz, "acss")
    published_acss = ACSS_REGISTRY_RELEASES.get(acss_rev)
    acss_version = published_acss or git_version(field(show(acss_url, acss_rev, "Cargo.toml"), "version"), acss_rev)
    taffy_url, taffy_rev = git_dep(blitz, "taffy")
    if taffy_url != TAFFY_URL:
        fail(f"taffy comes from {taffy_url}, not {TAFFY_URL}")
    taffy_version = field(show(TAFFY_URL, taffy_rev, "Cargo.toml"), "version")
    blitz_version = re.search(r'^\[workspace\.package\]\nversion = "([^"]+)"', blitz, re.M)
    if not blitz_version:
        fail("no [workspace.package] version in the blitz fork")
    version = re.search(r'^\[workspace\.package\]\nversion = "([^"]+)"', root, re.M)[1]
    return {
        "version": version,
        "blitz": (blitz_tree, f"{git_version(blitz_version[1], blitz_tree)}.scene.s{scene_tree[:7]}"),
        "acde-scene": scene_version,
        "acss": (acss_url, acss_rev, acss_version),
        "reuse_acss": published_acss is not None,
        "taffy": git_version(taffy_version, taffy_rev),
        "debug_timer": field(run("git", "show", "HEAD:vendor/blitz/packages/debug_timer/Cargo.toml", cwd=ROOT, capture=True), "version"),
    }


CACHE = ROOT / "target/crates-git"


def fetch(url: str, rev: str) -> Path:
    """A bare repository holding rev, under target/ (fetched once)."""
    repo = CACHE / re.sub(r"[^A-Za-z0-9]+", "-", url).strip("-")
    if not repo.exists():
        run("git", "init", "-q", "--bare", str(repo))
    if subprocess.run(["git", "cat-file", "-e", f"{rev}^{{commit}}"], cwd=repo, stderr=subprocess.DEVNULL).returncode:
        run("git", "fetch", "-q", "--depth", "1", url, rev, cwd=repo)
    return repo


def show(url: str, rev: str, path: str) -> str:
    return run("git", "show", f"{rev}:{path}", cwd=fetch(url, rev), capture=True)


def archive(repo: Path, rev: str, into: Path) -> None:
    into.mkdir(parents=True)
    tar = into.parent / f".{into.name}.tar"
    run("git", "archive", "--format=tar", "-o", str(tar), rev, cwd=repo)
    with tarfile.open(tar) as stream:
        stream.extractall(into)
    tar.unlink()


def path_dep(text: str, key: str, url: str, rev: str, version: str, path: str | None, package: str | None = None) -> str:
    rename = f'package = "{package}", ' if package else ""
    path_field = f', path = "{path}"' if path is not None else ""
    return sub(
        text,
        rf'^({re.escape(key)} = \{{ )git = "{re.escape(url)}", rev = "{rev}"',
        rf'\g<1>{rename}version = "={version}"{path_field}',
    )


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
    for name in ("page.js", "webworker.js", "world.js", "launcher.js", "j8.js", "j8worker.js", "j8launcher.js"):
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
    if not on_crates_io("acde-taffy", p["taffy"]):
        fail(f"acde-taffy {p['taffy']} is not on crates.io: publish taffy at that commit by hand first")
    if not on_crates_io("debug_timer", p["debug_timer"]):
        fail(f"debug_timer {p['debug_timer']} is not on crates.io")
    directory.mkdir(parents=True, exist_ok=True)

    acss_url, acss_rev, acss_version = p["acss"]
    if p["reuse_acss"]:
        if not on_crates_io("acss", acss_version):
            fail(f"acss {acss_version} must be available on crates.io")
    else:
        archive(fetch(acss_url, acss_rev), acss_rev, directory / "acss")
        manifest = directory / "acss/Cargo.toml"
        text = manifest.read_text(encoding="utf-8")
        text = sub(text, r'^version = "[^"]+"$', f'version = "{acss_version}"')
        manifest.write_text(drop_publish_false(text), encoding="utf-8")

    blitz_tree, blitz_version = p["blitz"]
    archive(ROOT, blitz_tree, directory / "blitz")
    manifest = directory / "blitz/Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    text = sub(text, r'^(\[workspace\.package\]\nversion = )"[^"]+"', rf'\g<1>"{blitz_version}"')
    text = sub(text, r'^repository = "[^"]+"$', f'repository = "{REPOSITORY}"')
    for crate in BLITZ_CRATES + ["acss_taffy"]:
        package = f'package = "acde-{crate}", ' if crate.startswith("blitz-") else ""
        text = sub(
            text,
            rf'^({re.escape(crate)} = \{{ )version = "=[^"]+", path',
            rf'\g<1>{package}version = "={blitz_version}", path',
        )
    text = path_dep(text, "acss", acss_url, acss_rev, acss_version, None if p["reuse_acss"] else "../acss")
    scene_version = p["acde-scene"]
    text = sub(
        text, r'^acde-scene = \{ path = "\.\./\.\./scene" \}$',
        f'acde-scene = {{ version = "={scene_version}", path = "../libacde/scene" }}',
    )
    text = sub(
        text,
        rf'^(taffy = \{{ )git = "{re.escape(TAFFY_URL)}", rev = "[0-9a-f]{{40}}"',
        rf'\g<1>package = "acde-taffy", version = "={p["taffy"]}"',
    )
    manifest.write_text(text, encoding="utf-8")
    for crate in BLITZ_CRATES:
        member = directory / "blitz/packages" / crate / "Cargo.toml"
        member.write_text(
            sub(member.read_text(encoding="utf-8"), rf'^name = "{crate}"$', f'name = "acde-{crate}"'), encoding="utf-8"
        )

    for crate in BLITZ_CRATES + ["acss_taffy"]:
        for license_file in ("LICENSE-MIT", "LICENSE-APACHE"):
            shutil.copyfile(directory / "blitz" / license_file, directory / "blitz/packages" / crate / license_file)

    archive(ROOT, "HEAD", directory / "libacde")
    lib = directory / "libacde"
    shutil.rmtree(lib / "vendor/blitz")
    manifest = lib / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    text = sub(
        text, r'^acde-scene = \{ path = "scene" \}$',
        f'acde-scene = {{ version = "={scene_version}", path = "scene" }}',
    )
    for crate in ("acde-dirs", "acde-wire"):
        text = sub(text, rf'^({crate} = \{{ )path', rf'\g<1>version = "={p["version"]}", path')
    for crate in ("blitz-dom", "blitz-paint", "blitz-traits"):
        text = sub(
            text,
            rf'^({crate} = \{{ )path = "vendor/blitz/packages/{crate}"',
            rf'\g<1>package = "acde-{crate}", version = "={blitz_version}", path = "../blitz/packages/{crate}"',
        )
    text = sub(text, r'^(name = "libacde"\n)', rf'\g<1>description = "{DESCRIPTION}"\n')
    manifest.write_text(drop_publish_false(text), encoding="utf-8")
    manifest = lib / "scene/Cargo.toml"
    text = sub(manifest.read_text(encoding="utf-8"), r'^version = "[^"]+"$', f'version = "{scene_version}"')
    manifest.write_text(drop_publish_false(text), encoding="utf-8")
    for crate in ("dirs", "wire"):
        member = lib / crate / "Cargo.toml"
        member.write_text(drop_publish_false(member.read_text(encoding="utf-8")), encoding="utf-8")
    for crate in ("scene", "dirs", "wire"):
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
    blitz = p["blitz"][1]
    return [
        ("acss", p["acss"][2], "acss"),
        ("acde-scene", p["acde-scene"], "libacde"),
        ("debug_timer", p["debug_timer"], "blitz"),
        ("acde-blitz-traits", blitz, "blitz"),
        ("acde-blitz-fonts", blitz, "blitz"),
        ("acss_taffy", blitz, "blitz"),
        ("acde-blitz-dom", blitz, "blitz"),
        ("acde-blitz-paint", blitz, "blitz"),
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
    print(f"acde-taffy {p['taffy']} (reused: {'on' if on_crates_io('acde-taffy', p['taffy']) else 'NOT on'} crates.io)")
    for crate, version, _ in order(p):
        print(f"{crate} {version} ({'on crates.io' if on_crates_io(crate, version) else 'to publish'})")


def check(directory: Path) -> None:
    lib = directory / "libacde"
    target = ["--target-dir", str(directory / "target")]
    run("cargo", "check", "--all-targets", *target, cwd=lib)
    print("crates.py: the staged libacde builds")
    manifest = lib / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    try:
        manifest.write_text(sub(text, r"^\[patch\.crates-io\]\n(?:.+\n)*", ""), encoding="utf-8")
        run("cargo", "check", *target, cwd=lib)
        print("crates.py: and without [patch.crates-io]")
    finally:
        manifest.write_text(text, encoding="utf-8")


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
