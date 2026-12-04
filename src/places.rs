//! The places Laurel's text sends people to ("Settings → Runtime", "Status → Get one") are real:
//! each is read against ui/app.slint, so renaming a tab or a button breaks this test, not the help.
#![cfg(test)]

use std::path::Path;

/// The sheet (or the Status panel) a pointer starts from, and the names inside it: tab labels,
/// row labels, section titles and button texts, lower-cased.
fn places() -> Vec<(String, Vec<String>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ui = std::fs::read_to_string(root.join("ui/app.slint")).unwrap();
    let lines: Vec<&str> = ui.lines().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        if let Some(rest) = lines[i].trim_start().strip_prefix("if sheet == \"") {
            if lines[i].contains(": Sheet {") {
                let indent = lines[i].len() - lines[i].trim_start().len();
                let end = (i + 1..lines.len())
                    .find(|&j| {
                        let t = lines[j];
                        let ind = t.len() - t.trim_start().len();
                        !t.trim().is_empty() && ind == indent && t.trim_start() == "}"
                    })
                    .unwrap_or(lines.len());
                let block = lines[i..end].join("\n");
                let title = quoted_after(&block, "title: ").into_iter().next().unwrap_or_else(|| rest.split('"').next().unwrap().to_string());
                out.push((title, names(&block)));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    // Status: the panel on the main page; its buttons come from backend::checks
    let backend = std::fs::read_to_string(root.join("src/backend.rs")).unwrap();
    let mut status = names(&ui);
    let status_lit: Vec<String> = backend.split('"').skip(1).step_by(2).map(|s| s.to_lowercase()).filter(|s| s.len() >= 3).collect();
    status.extend(status_lit);
    assert!(ui.contains("text: \"STATUS\""), "the Status panel is gone from app.slint: update the text that sends people there");
    out.push(("Status".into(), status));
    out
}

fn quoted_after(text: &str, key: &str) -> Vec<String> {
    let mut v = vec![];
    for (pos, _) in text.match_indices(key) {
        let rest = &text[pos + key.len()..];
        if let Some(r) = rest.strip_prefix('"') {
            if let Some(end) = r.find('"') {
                v.push(r[..end].to_string());
            }
        }
    }
    v
}

fn names(block: &str) -> Vec<String> {
    let mut v = vec![];
    for key in ["label: ", "text: ", "title: ", "placeholder: "] {
        v.extend(quoted_after(block, key).into_iter().map(|s| s.to_lowercase()).filter(|s| s.len() >= 3));
    }
    v
}

/// Every "Sheet → Name" in Laurel's text names a sheet, and a tab, row, section or button in it.
#[test]
fn pointers_name_real_places() {
    let places = places();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut bad = vec![];
    let mut seen = 0;
    for entry in std::fs::read_dir(root.join("src")).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "places.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            for (pos, _) in line.match_indices(" → ") {
                let from = line[..pos].rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
                let Some((_, inside)) = places.iter().find(|(t, _)| t == from) else { continue };
                seen += 1;
                let to: String = line[pos + " → ".len()..].chars().take_while(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').collect::<String>().to_lowercase();
                let ok = inside.iter().any(|name| to.starts_with(name.as_str()) && to[name.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric()));
                if !ok {
                    bad.push(format!("{}:{}: \"{from} → {}\"", path.file_name().unwrap().to_string_lossy(), n + 1, to.trim()));
                }
            }
        }
    }
    assert!(seen > 10, "found only {seen} pointers: the scan is broken");
    assert!(bad.is_empty(), "text pointing at places that are not in ui/app.slint:\n{}", bad.join("\n"));
}

/// The scan itself: a pointer to a tab that is not there is caught.
#[test]
fn a_wrong_pointer_is_caught() {
    let places = places();
    let settings = &places.iter().find(|(t, _)| t == "Settings").expect("no Settings sheet").1;
    assert!(settings.iter().any(|n| n == "runtime"));
    assert!(!settings.iter().any(|n| n == "nowhere"));
}
