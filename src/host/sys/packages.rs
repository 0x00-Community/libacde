use std::path::Path;

use serde_json::{Value, json};

use crate::host::binding;

crate::host::binding::natives! { pub(crate) PACKAGES:
    "packageResources" => fn package_resources(args) {
        let dir = args.string(0);
        Ok(binding::Value::Json(table(Path::new(&dir), args.json(1).as_ref())))
    }
}

fn table(dir: &Path, assets: Option<&Value>) -> Value {
    let slashed = |path: &Path| format!("{}/", path.display().to_string().replace('\\', "/").trim_end_matches('/'));
    Value::Array(
        acde_wire::assets::resources(dir, assets)
            .into_iter()
            .map(|r| json!({ "prefix": r.prefix, "dirs": r.dirs.iter().map(|d| slashed(d)).collect::<Vec<_>>() }))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_gets_the_wire_rules_with_a_slash_after_each_folder() {
        let dir = std::env::temp_dir().join(format!("acde-package-resources-{}", std::process::id()));
        let got = table(&dir, Some(&json!({ "/media/": ["dist", "../out"] })));
        let slashed = |path: &Path| format!("{}/", path.display().to_string().replace('\\', "/"));
        assert_eq!(got, json!([{ "prefix": "/media/", "dirs": [slashed(&dir.join("dist"))] }, { "prefix": "/", "dirs": [slashed(&dir)] }]));
    }
}
