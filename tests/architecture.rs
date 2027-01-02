use std::path::Path;

#[test]
fn architecture_references_existing_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();
    for (index, line) in include_str!("../docs/ARCHITECTURE.md").lines().enumerate() {
        let mut check = |path: &Path| {
            if !path.exists() {
                missing.push(format!("line {}: {}", index + 1, path.display()));
            }
        };
        for code in line.split('`').skip(1).step_by(2) {
            if code.ends_with(".rs") {
                let base = if code.starts_with("tests/") || code.starts_with("src/") {
                    root.to_owned()
                } else {
                    root.join("src")
                };
                check(&base.join(code));
            }
        }
        for link in line.split("](").skip(1) {
            let Some((target, _)) = link.split_once(')') else {
                continue;
            };
            let path = target.split('#').next().unwrap();
            if !path.is_empty() && !path.contains("://") {
                check(&root.join("docs").join(path));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn hidden_rust_i18n_helpers_stay_in_i18n_module() {
    fn walk(dir: &Path, offenders: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, offenders);
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs")
                || path.ends_with("src/i18n.rs")
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if text.contains("_rust_i18n_") {
                offenders.push(path.display().to_string());
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut offenders = Vec::new();
    walk(&root.join("src"), &mut offenders);
    assert!(
        offenders.is_empty(),
        "direct rust-i18n internals outside src/i18n.rs: {}",
        offenders.join(", ")
    );
}

#[test]
fn history_module_boundaries_are_enforced() {
    fn scan(dir: &Path, forbidden: &[&str], out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, forbidden, out);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for pat in forbidden {
                if text.contains(pat) {
                    out.push(format!("{}: {pat}", path.display()));
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut violations = Vec::new();
    scan(
        &root.join("src/collect"),
        &["crate::history", "rusqlite"],
        &mut violations,
    );
    scan(
        &root.join("src/ui"),
        &[
            "rusqlite",
            "history::storage",
            "history::writer",
            "history::retention",
        ],
        &mut violations,
    );
    assert!(
        violations.is_empty(),
        "module boundary violations:\n{}",
        violations.join("\n")
    );
}
