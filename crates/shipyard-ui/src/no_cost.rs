//! Guard: the UI shows no cost, budget or usage. Scans this crate's sources for the banned helpers.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn has_no_money_helpers_cost_fields_or_usage_client() {
    // Pieces are joined at runtime so this file does not match its own patterns.
    let banned: Vec<String> = [
        &["mon", "ey("][..],
        &["us", "d("],
        &["max", "Budget", "Usd"],
        &["budget", "Usd"],
        &["max_", "budget_", "usd"],
        &["fetch", "_usage"],
        &["cost", "_usd"],
        &["cost", "Usd"],
    ]
    .iter()
    .map(|p| p.concat())
    .collect();
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() > 10);
    let own = Path::new(file!()).file_name();
    let bad: Vec<_> = files
        .iter()
        .filter(|p| p.file_name() != own)
        .filter(|p| {
            let t = std::fs::read_to_string(p)
                .unwrap_or_default()
                .to_lowercase();
            banned.iter().any(|b| t.contains(&b.to_lowercase()))
        })
        .collect();
    assert!(bad.is_empty(), "cost/usage code found in {bad:?}");
}
