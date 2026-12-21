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
