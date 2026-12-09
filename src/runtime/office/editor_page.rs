use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::runtime::failure::{Failure, Outcome};

const STALE: Duration = Duration::from_secs(3600);

fn absolute(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from).or_else(std::env::home_dir).unwrap_or_else(|| "/".into())
}

fn dir() -> PathBuf {
    let snap = home().join("snap").join("firefox").join("common");
    if snap.exists() {
        return snap.join("acde-office");
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let cache = || absolute("XDG_CACHE_HOME").unwrap_or_else(|| home().join(".cache"));
    runtime.unwrap_or_else(cache).join("acde").join("office")
}

fn escape(text: &str) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
        match c {
            '&' | '<' | '>' | '"' => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
        out
    })
}

fn text_of(value: Option<&Value>, fallback: &str) -> String {
    match value {
        None | Some(Value::Null) => fallback.to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn file_name(key: &str) -> String {
    let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '_' }).collect();
    format!("{safe}.html")
}

fn html(api: &str, mut config: Value, dark: bool) -> (String, String) {
    if let Some(customization) = config.pointer_mut("/editorConfig/customization").and_then(Value::as_object_mut) {
        customization.insert("uiTheme".into(), (if dark { "theme-night" } else { "theme-white" }).into());
    }
    let name = file_name(&text_of(config.pointer("/document/key"), "document"));
    let title = escape(&text_of(config.pointer("/document/title"), "文稿"));
    let json = config.to_string().replace('<', "\\u003c");
    let src = api.replace('"', "&quot;");
    let shown: String = api.chars().filter(|c| !matches!(c, '\'' | '\\' | '<')).collect();
    let page = format!(
        "<!doctype html>
<html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>{title}</title>
<style>html,body,#editor{{margin:0;height:100%;overflow:hidden}}</style>
<script src=\"{src}\"></script></head>
<body><div id=\"editor\"></div>
<script>
if (window.DocsAPI) new DocsAPI.DocEditor('editor', {json});
else document.body.textContent = 'Document Server 的编辑器脚本没有加载 ({shown})';
</script></body></html>
"
    );
    (name, page)
}

fn sweep(dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let stale = entry.metadata().ok().and_then(|meta| meta.modified().ok()).and_then(|mtime| now.duration_since(mtime).ok()).is_some_and(|age| age > STALE);
        if stale && entry.file_name().to_string_lossy().ends_with(".html") {
            _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write_in(dir: &Path, setup: Option<Value>, theme: &str) -> Outcome<String> {
    let Some(Value::Object(mut setup)) = setup else { return Err(Failure::invalid("editorPage: the setup is not an object")) };
    let Some(Value::String(api)) = setup.remove("api") else { return Err(Failure::invalid("editorPage: setup.api is not a string")) };
    let config = setup.remove("config").unwrap_or(Value::Null);
    let (name, page) = html(&api, config, theme == "dark");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(Failure::internal)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(Failure::internal)?;
    sweep(dir, SystemTime::now());
    let file = dir.join(name);
    let mut out = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file).map_err(Failure::internal)?;
    std::io::Write::write_all(&mut out, page.as_bytes()).map_err(Failure::internal)?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).map_err(Failure::internal)?;
    url::Url::from_file_path(&file).map(String::from).map_err(|()| Failure::internal(format!("editorPage: {} is not absolute", file.display())))
}

pub(super) fn write(setup: Option<Value>, theme: &str) -> Outcome<String> {
    write_in(&dir(), setup, theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_editor_page_is_written_under_its_key_and_quotes_what_it_was_given() {
        let dir = std::env::temp_dir().join(format!("acde-editor-page-{}", std::process::id()));
        let setup = json!({
            "api": "http://docs/api.js\"'<",
            "config": {"document": {"key": "../a b", "title": "<x>"}, "editorConfig": {"customization": {"x": 1}}, "html": "</script>"},
        });
        let url = write_in(&dir, Some(setup), "dark").expect("the page was written");
        assert_eq!(url, url::Url::from_file_path(dir.join(".._a_b.html")).unwrap().to_string());
        let page = std::fs::read_to_string(dir.join(".._a_b.html")).unwrap();
        assert!(page.contains("<title>&#60;x&#62;</title>"), "{page}");
        assert!(page.contains("<script src=\"http://docs/api.js&quot;'<\"></script>"), "{page}");
        assert!(page.contains("\"uiTheme\":\"theme-night\""), "{page}");
        assert!(page.contains("\\u003c/script>"), "{page}");
        assert!(!page.contains("\"html\":\"</script>\""), "{page}");
        assert!(page.contains("没有加载 (http://docs/api.js\")"), "{page}");
        let mode = std::fs::metadata(dir.join(".._a_b.html")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(write_in(&dir, Some(json!({"config": {}})), "light").is_err());
        assert!(std::fs::read_dir(&dir).unwrap().count() == 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
