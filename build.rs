use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use sha2::{Digest, Sha256};

const HEADER: &str = "include/acde.h";
const FFI: &str = "src/ffi.rs";
const PREFIX: &str = "acde_";

enum Linker {
    Gnu,
    Apple,
    Msvc,
}

impl Linker {
    fn current() -> Self {
        match (std::env::var("CARGO_CFG_TARGET_OS").as_deref(), std::env::var("CARGO_CFG_TARGET_ENV").as_deref()) {
            (Ok("macos" | "ios"), _) => Self::Apple,
            (_, Ok("msvc")) => Self::Msvc,
            _ => Self::Gnu,
        }
    }

    fn exports(&self, names: &[String], out: &Path) {
        let (file, text, arg) = match self {
            Self::Gnu => {
                println!("cargo:rustc-cdylib-link-arg=-Wl,--exclude-libs,ALL");
                return;
            }
            Self::Apple => ("acde.exports", format!("_{PREFIX}*\n"), "-Wl,-exported_symbols_list,"),
            Self::Msvc => ("acde.def", format!("EXPORTS\n{}\n", names.iter().map(|n| format!("  {n}")).collect::<Vec<_>>().join("\n")), "/DEF:"),
        };
        let path = out.join(file);
        std::fs::write(&path, text).expect("export list");
        println!("cargo:rustc-cdylib-link-arg={arg}{}", path.display());
    }
}

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    for watched in ["src/lib.rs", FFI, "cbindgen.toml"] {
        println!("cargo:rerun-if-changed={watched}");
    }
    let config = cbindgen::Config::from_file(dir.join("cbindgen.toml")).expect("cbindgen.toml");
    cbindgen::Builder::new().with_config(config).with_src(dir.join(FFI)).generate().expect("cbindgen: src/ffi.rs").write_to_file(dir.join(HEADER));
    let source = std::fs::read_to_string(dir.join(FFI)).expect("src/ffi.rs");
    let names: Vec<String> = source
        .lines()
        .filter_map(|line| line.split_once("extern \"C\" fn ").map(|(_, rest)| rest))
        .filter(|rest| rest.starts_with(PREFIX))
        .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect())
        .collect();
    Linker::current().exports(&names, &out);
    if matches!(Linker::current(), Linker::Msvc) {
        napi_exports(&dir, &out);
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-undefined,dynamic_lookup");
    }
    bundle_js(&dir, &out);
}

fn bundle_js(dir: &Path, out: &Path) {
    let watched = [
        "js/bundle.ts",
        "js/page/src",
        "js/dom/src",
        "js/launcher/src",
        "js/tsconfig.json",
        "manifest",
        "acde-api/api-level",
        "acde-api/min-api-level",
        "acde-api/legacy-icons.json",
        "acde-api/vendor/plugin-api/src",
    ];
    for watched in watched {
        println!("cargo:rerun-if-changed={watched}");
    }
    println!("cargo:rerun-if-env-changed=ACDEV_BUN");
    println!("cargo:rerun-if-env-changed=ACDEV_ESBUILD");
    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let packed = dir.join("js/packed");
    if packed.exists() {
        println!("cargo:rerun-if-changed=js/packed");
        copy_bundle(&packed, out, &version);
        return;
    }
    for manifest in ["js/package.json", "js/bun.lock", "js/bunfig.toml", "js/acde.lock"] {
        if dir.join(manifest).is_file() {
            println!("cargo:rerun-if-changed={manifest}");
        }
    }
    if let Some(tool) = std::env::var_os("ACDEV_ESBUILD").map(PathBuf::from).or_else(|| esbuild(dir)) {
        println!("cargo:rerun-if-changed={}", tool.display());
        bundle_esbuild(dir, out, &version, &tool);
    } else {
        let bun = std::env::var_os("ACDEV_BUN").unwrap_or_else(|| "bun".into());
        let status = Command::new(&bun)
            .current_dir(dir.join("js"))
            .arg("bundle.ts")
            .arg(out)
            .arg(&version)
            .status()
            .unwrap_or_else(|error| panic!("bundling checked-out JS needs esbuild (ACDEV_ESBUILD) or Bun (ACDEV_BUN): {error}"));
        assert!(status.success(), "bun js/bundle.ts failed ({status})");
    }
}

fn copy_bundle(packed: &Path, out: &Path, version: &str) {
    let manifest = std::fs::read_to_string(packed.join("SHA256SUMS")).expect("packaged JS checksums");
    let mut lines = manifest.lines();
    assert_eq!(lines.next(), Some(version), "packaged JS version must match libacde");
    for (_, name) in BUNDLE_ENTRIES {
        let bytes = std::fs::read(packed.join(name)).unwrap_or_else(|error| panic!("packaged JS {name}: {error}"));
        assert!(!bytes.is_empty(), "packaged JS {name} is empty");
        let digest = hex::encode(Sha256::digest(&bytes));
        let expected = format!("{digest}  {name}");
        assert_eq!(lines.next(), Some(expected.as_str()), "packaged JS checksum mismatch for {name}");
        std::fs::write(out.join(name), bytes).unwrap_or_else(|error| panic!("copying JS {name}: {error}"));
    }
    assert!(lines.next().is_none(), "unexpected packaged JS checksums");
}

fn esbuild(dir: &Path) -> Option<PathBuf> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    let (os, exe) = match std::env::consts::OS {
        "linux" => ("linux", "bin/esbuild"),
        "macos" => ("darwin", "bin/esbuild"),
        "windows" => ("win32", "esbuild.exe"),
        _ => return None,
    };
    let package = format!("@esbuild/{os}-{arch}/{exe}");
    ["js/.acde/packages", "js/node_modules"].into_iter().map(|root| dir.join(root).join(&package)).find(|path| path.is_file())
}

const BUNDLE_ENTRIES: [(&str, &str); 4] = [
    ("page/src/worker.ts", "page.js"),
    ("page/src/webworker.ts", "webworker.js"),
    ("page/src/world/index.ts", "world.js"),
    ("launcher/src/main.ts", "launcher.js"),
];

fn source_names(dir: &Path, declarations: &Regex, names: &mut HashSet<String>) {
    for entry in std::fs::read_dir(dir).expect("list declarations") {
        let entry = entry.expect("read declaration entry");
        let path = entry.path();
        if entry.file_type().expect("declaration file type").is_dir() {
            source_names(&path, declarations, names);
        } else if matches!(path.extension().and_then(|ext| ext.to_str()), Some("js" | "ts" | "jsx" | "tsx" | "mjs" | "mts" | "cjs" | "cts")) {
            let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            names.extend(declarations.captures_iter(&text).map(|capture| capture[1].to_owned()));
        }
    }
}

fn bundle_esbuild(dir: &Path, out: &Path, version: &str, tool: &Path) {
    let js = dir.join("js");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    let level = read("acde-api/api-level");
    let lowest = read("acde-api/min-api-level");
    let defines = [
        format!("--define:ACDEV_API_LEVEL={}", level.trim()),
        format!("--define:ACDEV_MIN_API_LEVEL={}", lowest.trim()),
        format!("--define:ACDEV_RUNTIME_VERSION={version:?}"),
    ];
    let declarations = Regex::new(r"\b(?:class|function)\s*\*?\s*([A-Za-z_$][A-Za-z0-9_$]*)").unwrap();
    let renames = Regex::new(r"\b(class|function)\s+([A-Za-z_$][A-Za-z0-9_$]*?)([0-9]+)\b").unwrap();
    let mut names = HashSet::new();
    for root in ["js/dom/src", "js/page/src", "js/launcher/src", "manifest"] {
        source_names(&dir.join(root), &declarations, &mut names);
    }
    for (entry, name) in BUNDLE_ENTRIES {
        let path = out.join(name);
        let status = Command::new(tool)
            .current_dir(&js)
            .env_remove("NODE_PATH")
            .args(["--bundle", "--format=esm", "--platform=browser", "--minify-whitespace", "--minify-syntax", "--keep-names", "--conditions=source"])
            .args(&defines)
            .arg(format!("--outfile={}", path.display()))
            .arg(entry)
            .status()
            .unwrap_or_else(|error| panic!("ACDEV_ESBUILD: {error}"));
        assert!(status.success(), "ACDEV_ESBUILD: {entry} failed ({status})");
        let code = std::fs::read_to_string(path).expect("bundled JavaScript");
        for capture in renames.captures_iter(&code) {
            let (kind, stem, suffix) = (&capture[1], &capture[2], &capture[3]);
            let bundled = format!("{stem}{suffix}");
            if !names.contains(stem) || names.contains(&bundled) {
                continue;
            }
            let exposed = ["{", ","].iter().any(|start| [",", "}"].iter().any(|end| code.contains(&format!("{start}{stem}:{bundled}{end}"))));
            assert!(kind != "class" && !exposed, "{name}: {kind} {stem} was bundled as {bundled}");
        }
    }
}

fn napi_exports(dir: &Path, out: &Path) {
    let sources = dir.join("src/napi");
    println!("cargo:rerun-if-changed={}", sources.display());
    let texts: Vec<String> = std::fs::read_dir(&sources)
        .expect("src/napi")
        .map(|entry| entry.expect("src/napi entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .map(|path| std::fs::read_to_string(&path).expect("src/napi source"))
        .collect();
    let mut names: Vec<String> = texts.iter().flat_map(|text| napi_names(text, &napi_makers(&texts))).collect();
    names.sort();
    names.dedup();
    let def = out.join("napi.def");
    std::fs::write(&def, format!("EXPORTS\n{}\n", names.iter().map(|n| format!("  {n}")).collect::<Vec<_>>().join("\n"))).expect("napi.def");
    println!("cargo::metadata=napi_def={}", def.display());
}

fn ident(text: &str) -> String {
    text.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
}

fn napi_makers(texts: &[String]) -> Vec<String> {
    let mut makers = Vec::new();
    for text in texts {
        let mut maker: Option<String> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("macro_rules! ") {
                maker = Some(ident(rest));
            } else if line.trim() == "#[napi_sym]" {
                makers.extend(maker.take());
            } else if line == "}" {
                maker = None;
            }
        }
    }
    makers
}

fn napi_names(text: &str, makers: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    let (mut exported, mut block) = (false, false);
    for line in text.lines() {
        if block {
            if line == "}" {
                block = false;
            } else if let Some(entry) = line.strip_prefix("    ").filter(|e| !e.starts_with(' ')) {
                let name = ident(entry);
                if name.starts_with("napi_") || name.starts_with("node_api_") {
                    names.push(name);
                }
            }
            continue;
        }
        if line.strip_suffix("! {").is_some_and(|called| makers.iter().any(|m| m == called)) {
            block = true;
            continue;
        }
        let line = line.trim();
        if line == "#[napi_sym]" || line == "#[unsafe(no_mangle)]" {
            exported = true;
            continue;
        }
        if !exported || line.starts_with("#[") {
            continue;
        }
        exported = false;
        let Some((_, rest)) = line.split_once("fn ") else { continue };
        let name = ident(rest);
        if !name.is_empty() && !name.starts_with('$') {
            names.push(name);
        }
    }
    names
}
