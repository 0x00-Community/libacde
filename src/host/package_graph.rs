use serde::Deserialize;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Graph {
    dependencies: HashMap<String, String>,
    packages: HashMap<String, Package>,
}

thread_local! {
    static LAST_GRAPH: RefCell<Option<(PathBuf, Rc<Graph>)>> = const { RefCell::new(None) };
}

fn read_graph(generation: &Path) -> Result<Rc<Graph>, String> {
    LAST_GRAPH.with_borrow_mut(|cached| {
        if let Some((path, graph)) = cached
            && generation == path
        {
            return Ok(graph.clone());
        }
        let manifest = generation.join("graph.json");
        let file = std::fs::File::open(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
        let graph = Rc::new(serde_json::from_reader::<_, Graph>(std::io::BufReader::new(file)).map_err(|e| format!("{}: {e}", manifest.display()))?);
        *cached = Some((generation.to_owned(), graph.clone()));
        Ok(graph)
    })
}

fn resolve(generation: &Path, importer: Option<&str>, name: &str) -> Result<PathBuf, String> {
    let graph = read_graph(generation)?;
    let id = if let Some(id) = importer {
        let pkg = graph.packages.get(id).ok_or_else(|| format!("libacde: unknown package locator {id}"))?;
        if pkg.name == name { Some(id) } else { pkg.dependencies.get(name).map(String::as_str) }
    } else {
        graph.dependencies.get(name).map(String::as_str)
    };
    let id = id
        .filter(|id| graph.packages.contains_key(*id) && id.strip_prefix('p').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .ok_or_else(|| format!("libacde: {name} is not declared by {}", importer.unwrap_or("the project")))?;
    Ok(generation.join(id))
}

pub(super) fn scoped_package(base: &Path, from: &Path, name: &str) -> Result<PathBuf, String> {
    let graphs = base.join(".acde-pm/graphs");
    let source = from.strip_prefix(&graphs).ok();
    let (key, importer) = if let Some(source) = source {
        let mut parts = source.iter();
        let key = parts.next().and_then(|part| part.to_str()).ok_or("missing package graph generation")?;
        let id = parts.next().and_then(|part| part.to_str()).ok_or("missing package locator")?;
        (key.to_owned(), Some(id))
    } else {
        let current = super::app_backend::under(base, &base.join(".acde-pm/current"))?;
        (std::fs::read_to_string(current).map_err(|e| e.to_string())?, None)
    };
    if !valid_key(&key) { return Err("invalid backend package graph generation".into()); }
    let generation = super::app_backend::under(base, &graphs.join(key))?;
    super::app_backend::under(&generation, &generation.join("graph.json"))?;
    let package = resolve(&generation, importer, name)?;
    super::app_backend::under(&generation, &package)
}

pub(super) fn package(name: &str, from: &Path) -> Result<Option<PathBuf>, String> {
    for graph_dir in from.ancestors().filter(|p| p.ends_with(".acde-pm/graphs")) {
        let mut parts = from.strip_prefix(graph_dir).unwrap().iter();
        if let (Some(key), Some(id)) = (parts.next().and_then(|p| p.to_str()), parts.next().and_then(|p| p.to_str()))
            && valid_key(key)
        {
            return resolve(&graph_dir.join(key), Some(id), name).map(Some);
        }
    }
    for dir in from.ancestors() {
        let pointer = dir.join(".acde-pm/current");
        match std::fs::read_to_string(&pointer) {
            Ok(key) if valid_key(&key) => return resolve(&dir.join(".acde-pm/graphs").join(key), None, name).map(Some),
            Ok(_) => return Err(format!("libacde: invalid package graph in {}", pointer.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = dir.join(".acde/packages").join(name);
                if name.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':']))
                    && legacy.join(".acdev-integrity").is_file()
                {
                    return Ok(Some(legacy));
                }
            }
            Err(e) => return Err(format!("{}: {e}", pointer.display())),
        }
    }
    Ok(None)
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::modules::Loader;
    use crate::host::sys::FileLoader;
    use std::fs;

    struct Project(PathBuf);

    impl Project {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("acde-loader-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            Self(root.canonicalize().unwrap())
        }

        fn write(&self, name: &str, data: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }

        fn load(&self, specifier: &str, importer: &str) -> Result<String, String> {
            let url = url::Url::from_file_path(self.0.join(importer)).unwrap();
            FileLoader.load(&FileLoader.resolve(specifier, url.as_str())?)
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn imports_keep_their_generation_after_a_switch() {
        let project = Project::new();
        let old = "a".repeat(64);
        let new = "b".repeat(64);
        for (key, body) in [(&old, "old"), (&new, "new")] {
            let graph = format!(".acde-pm/graphs/{key}");
            project.write(
                &format!("{graph}/graph.json"),
                r#"{"dependencies":{"alias":"p0"},"packages":{"p0":{"name":"entry","dependencies":{"child":"p1"}},"p1":{"name":"child","dependencies":{}}}}"#,
            );
            for id in ["p0", "p1"] {
                project.write(&format!("{graph}/{id}/package.json"), r#"{"exports":{".":{"acde":"./entry.mjs"}}}"#);
                project.write(&format!("{graph}/{id}/entry.mjs"), body);
            }
        }
        project.write(".acde-pm/current", &old);
        assert_eq!(project.load("alias", "main.mjs").unwrap(), "old");
        project.write(".acde-pm/current", &new);
        assert_eq!(project.load("alias", "main.mjs").unwrap(), "new");
        let importer = format!(".acde-pm/graphs/{old}/p0/entry.mjs");
        assert_eq!(project.load("child", &importer).unwrap(), "old");
        assert_eq!(project.load("entry", &importer).unwrap(), "old");
        assert!(project.load("alias", &importer).is_err());
    }

    #[test]
    fn scoped_v1_tools_require_an_install_marker_and_yield_to_a_v2_graph() {
        let project = Project::new();
        let name = "@esbuild/darwin-arm64";
        let root = format!(".acde/packages/{name}");
        project.write(&format!("{root}/package.json"), r#"{"version":"0.28.2"}"#);
        let manifest = format!("{name}/package.json");
        assert!(project.load(&manifest, "main.mjs").is_err());
        project.write(&format!("{root}/.acdev-integrity"), "installed");
        assert_eq!(project.load(&manifest, "main.mjs").unwrap(), r#"{"version":"0.28.2"}"#);
        let key = "c".repeat(64);
        project.write(&format!(".acde-pm/graphs/{key}/graph.json"), r#"{"dependencies":{},"packages":{}}"#);
        project.write(".acde-pm/current", &key);
        assert!(project.load(&manifest, "main.mjs").unwrap_err().contains("not declared"));
    }
}
