use base64::Engine;

pub(super) fn map_for(url: &str, source: &[u8], lines: impl FnOnce() -> usize) -> Option<String> {
    map_url(url, source, lines).map(|map| format!("\n//# sourceMappingURL={map}"))
}

fn map_url(url: &str, source: &[u8], lines: impl FnOnce() -> usize) -> Option<String> {
    if !crate::host::bundle::is_bundle(url) {
        return None;
    }
    let last = source.trim_ascii_end().rsplit(|b| *b == b'\n').next().unwrap_or_default();
    if last.starts_with(b"//# sourceMappingURL=") {
        return None;
    }
    Some(inline(lines()))
}

fn inline(lines: usize) -> String {
    let mappings = format!("AAAA{}", ";AACA".repeat(lines.saturating_sub(1)));
    let map = serde_json::json!({
        "version": 3,
        "sources": ["acde-runtime"],
        "names": [],
        "mappings": mappings,
        "ignoreList": [0],
        "x_google_ignoreList": [0],
    });
    let encoded = base64::engine::general_purpose::STANDARD.encode(map.to_string());
    format!("data:application/json;base64,{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inline_map_ignore_lists_one_source_covering_every_line() {
        let url = inline(3);
        let encoded = url.strip_prefix("data:application/json;base64,").expect("a data URL");
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).expect("base64");
        let map: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(map["mappings"], "AAAA;AACA;AACA");
        assert_eq!(
            (&map["sources"], &map["x_google_ignoreList"], &map["ignoreList"]),
            (&serde_json::json!(["acde-runtime"]), &serde_json::json!([0]), &serde_json::json!([0]))
        );
    }

    #[test]
    fn only_runtime_bundles_without_their_own_map_get_one() {
        let bundle = crate::host::bundle::PAGE_URL;
        assert!(map_for(bundle, b"a()\nb()", || 3).is_some());
        assert!(map_for(bundle, b"a()\n//# sourceMappingURL=page.js.map\n", || 3).is_none(), "a dev build's own map wins");
        assert!(
            map_for("file:///elsewhere/app.js", b"a()", || unreachable!("lines are counted only for a runtime bundle")).is_none(),
            "page scripts are left alone"
        );
    }
}
