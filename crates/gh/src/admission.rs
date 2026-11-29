//! Deterministic, tree-to-tree publication admission guards.

use std::collections::{BTreeMap, BTreeSet};

use crate::archive::{TreeFile, ValidatedTree};

const DECLARATIONS_PATH: &str = ".salsa/deletion-declarations.toml";
const DELETION: &str = "deletion";
const TEST_PATH: &str = "test-path";
const TEST_FUNCTION: &str = "test-function";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Declaration {
    categories: BTreeSet<String>,
}

/// Refuses every guarded change unless the reviewed result tree carries an
/// exact declaration authored for this base/result pair.
pub fn evaluate(
    pinned_base: &str,
    base: &[TreeFile],
    result: &ValidatedTree,
) -> Result<(), String> {
    let base = files_by_path(base)?;
    let result = files_by_path(&result.files)?;
    let declarations = parse_declarations(&result, pinned_base)?;
    let mut findings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for path in base.keys() {
        if !result.contains_key(path) {
            findings
                .entry(path.clone())
                .or_default()
                .insert(DELETION.to_owned());
            if is_test_path(path) {
                findings
                    .entry(path.clone())
                    .or_default()
                    .insert(TEST_PATH.to_owned());
            }
        }
    }
    for (path, after) in &result {
        let Some(before) = base.get(path) else {
            continue;
        };
        if before.content != after.content || before.mode != after.mode {
            if is_test_path(path) {
                findings
                    .entry(path.clone())
                    .or_default()
                    .insert(TEST_PATH.to_owned());
            }
            if path.ends_with(".rs") && removed_test_function(&before.content, &after.content)? {
                findings
                    .entry(path.clone())
                    .or_default()
                    .insert(TEST_FUNCTION.to_owned());
            }
        }
    }

    let declared = declarations_to_findings(&declarations);
    if findings == declared {
        Ok(())
    } else {
        let missing: Vec<_> = findings
            .iter()
            .filter(|(path, categories)| declared.get(*path) != Some(*categories))
            .map(|(path, categories)| {
                format!(
                    "{path} [{}]",
                    categories.iter().cloned().collect::<Vec<_>>().join(",")
                )
            })
            .collect();
        let surplus: Vec<_> = declared
            .iter()
            .filter(|(path, categories)| findings.get(*path) != Some(*categories))
            .map(|(path, categories)| {
                format!(
                    "{path} [{}]",
                    categories.iter().cloned().collect::<Vec<_>>().join(",")
                )
            })
            .collect();
        Err(format!(
            "guard declaration mismatch; missing or incorrect: {}; surplus or incorrect: {}",
            if missing.is_empty() {
                "none".to_owned()
            } else {
                missing.join("; ")
            },
            if surplus.is_empty() {
                "none".to_owned()
            } else {
                surplus.join("; ")
            },
        ))
    }
}

fn files_by_path(files: &[TreeFile]) -> Result<BTreeMap<String, &TreeFile>, String> {
    let mut out = BTreeMap::new();
    for file in files {
        if out.insert(file.path.clone(), file).is_some() {
            return Err(format!("duplicate tree path {:?}", file.path));
        }
    }
    Ok(out)
}

fn declarations_to_findings(
    input: &BTreeMap<String, Declaration>,
) -> BTreeMap<String, BTreeSet<String>> {
    input
        .iter()
        .map(|(path, declaration)| (path.clone(), declaration.categories.clone()))
        .collect()
}

fn parse_declarations(
    result: &BTreeMap<String, &TreeFile>,
    pinned_base: &str,
) -> Result<BTreeMap<String, Declaration>, String> {
    let Some(file) = result.get(DECLARATIONS_PATH) else {
        return Ok(BTreeMap::new());
    };
    let text = std::str::from_utf8(&file.content)
        .map_err(|_| "declarations file is not UTF-8".to_owned())?;
    let value: toml::Value =
        toml::from_str(text).map_err(|error| format!("malformed declarations file: {error}"))?;
    let table = value
        .as_table()
        .ok_or_else(|| "declarations file must be a table".to_owned())?;
    let base = table
        .get("base")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| "declarations file lacks string base".to_owned())?;
    if base != pinned_base {
        return Err("declarations base identity does not match publication".to_owned());
    }
    let entries = table
        .get("declarations")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| "declarations file lacks declarations array".to_owned())?;
    let mut out = BTreeMap::new();
    for entry in entries {
        let entry = entry
            .as_table()
            .ok_or_else(|| "declaration entry must be a table".to_owned())?;
        let path = entry
            .get("path")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| "declaration lacks string path".to_owned())?;
        canonical_path(path)?;
        let justification = entry
            .get("justification")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("declaration {path:?} lacks justification"))?;
        if justification.trim().is_empty() {
            return Err(format!("declaration {path:?} has empty justification"));
        }
        let categories = entry
            .get("categories")
            .and_then(toml::Value::as_array)
            .ok_or_else(|| format!("declaration {path:?} lacks categories"))?;
        let categories: BTreeSet<String> = categories
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("declaration {path:?} has non-string category"))
            })
            .collect::<Result<_, _>>()?;
        if categories.len()
            != entry
                .get("categories")
                .and_then(toml::Value::as_array)
                .expect("checked above")
                .len()
            || categories.is_empty()
            || categories
                .iter()
                .any(|category| !matches!(category.as_str(), DELETION | TEST_PATH | TEST_FUNCTION))
        {
            return Err(format!("declaration {path:?} has invalid categories"));
        }
        if out
            .insert(path.to_owned(), Declaration { categories })
            .is_some()
        {
            return Err(format!("duplicate declaration path {path:?}"));
        }
    }
    Ok(out)
}

fn canonical_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | ".."))
    {
        return Err(format!(
            "declaration path {path:?} is not canonical repository-relative"
        ));
    }
    Ok(())
}

fn is_test_path(path: &str) -> bool {
    path == "contracts/tests"
        || path.starts_with("contracts/tests/")
        || (path.starts_with("crates/") && path.split('/').skip(1).any(|part| part == "tests"))
}

fn removed_test_function(before: &[u8], after: &[u8]) -> Result<bool, String> {
    let before =
        std::str::from_utf8(before).map_err(|_| "modified Rust source is not UTF-8".to_owned())?;
    let after =
        std::str::from_utf8(after).map_err(|_| "modified Rust source is not UTF-8".to_owned())?;
    let old = annotated_functions(before)?;
    let new = annotated_functions(after)?;
    Ok(!old.is_subset(&new))
}

/// Bounded grammar: standalone `#[test]`/`#[tokio::test]` followed by a
/// function signature. Braces must balance; other annotation forms refuse.
fn annotated_functions(source: &str) -> Result<BTreeSet<String>, String> {
    let mut depth = 0i32;
    for byte in source.bytes() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth < 0 {
                    return Err("Rust source has unbalanced braces".to_owned());
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err("Rust source has unbalanced braces".to_owned());
    }
    let lines: Vec<_> = source.lines().collect();
    let mut functions = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let attribute = line.trim();
        if attribute == "#[test]" || attribute == "#[tokio::test]" {
            let mut signature_index = index + 1;
            while let Some(candidate) = lines.get(signature_index) {
                let candidate = candidate.trim();
                if (candidate.starts_with("#[") && candidate.ends_with(']'))
                    || candidate.starts_with("//")
                {
                    signature_index += 1;
                } else {
                    break;
                }
            }
            let signature = lines
                .get(signature_index)
                .ok_or_else(|| "test attribute lacks function".to_owned())?
                .trim();
            let fn_at = signature.find("fn ").ok_or_else(|| {
                "test attribute is not followed by a supported function signature".to_owned()
            })?;
            let tail = &signature[fn_at + 3..];
            let name: String = tail
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            if name.is_empty() || !tail[name.len()..].trim_start().starts_with('(') {
                return Err("annotated test function has unsupported signature".to_owned());
            }
            functions.insert(name);
        } else if attribute.starts_with("#[test") || attribute.starts_with("#[tokio::test") {
            return Err("unsupported test attribute form".to_owned());
        }
    }
    Ok(functions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileMode;

    fn file(path: &str, content: &str) -> TreeFile {
        TreeFile {
            path: path.to_owned(),
            mode: FileMode::Regular,
            content: content.as_bytes().to_vec(),
        }
    }
    fn tree(files: Vec<TreeFile>) -> ValidatedTree {
        ValidatedTree { files }
    }
    fn declaration(entries: &str) -> TreeFile {
        file(DECLARATIONS_PATH, &format!("base = \"base\"\n{entries}"))
    }

    #[test]
    fn rejects_undeclared_deletions_in_lexical_order() {
        let error = evaluate(
            "base",
            &[file("z.txt", "z"), file("a.txt", "a")],
            &tree(vec![]),
        )
        .unwrap_err();
        assert!(
            error.contains("a.txt [deletion]; z.txt [deletion]"),
            "{error}"
        );
    }
    #[test]
    fn exact_declaration_allows_guarded_changes_and_rejects_surplus() {
        let base = [file("crates/a/tests/x.rs", "x")];
        let allowed = tree(vec![declaration(
            "[[declarations]]\npath = \"crates/a/tests/x.rs\"\ncategories = [\"deletion\", \"test-path\"]\njustification = \"remove obsolete test\"\n",
        )]);
        assert!(evaluate("base", &base, &allowed).is_ok());
        let surplus = tree(vec![declaration(
            "[[declarations]]\npath = \"other\"\ncategories = [\"deletion\"]\njustification = \"no\"\n",
        )]);
        assert!(evaluate("base", &[], &surplus).is_err());
    }
    #[test]
    fn test_function_removal_requires_exact_declaration() {
        let base = [file(
            "crates/a/src/lib.rs",
            "#[test]\nfn removed() {}\nfn keep() {}\n",
        )];
        let result = tree(vec![file("crates/a/src/lib.rs", "fn keep() {}\n")]);
        let error = evaluate("base", &base, &result).unwrap_err();
        assert!(error.contains("test-function"), "{error}");
    }
    #[test]
    fn stacked_test_attributes_are_recognized_and_removal_is_detected() {
        let before = "#[test]\n#[ignore = \"requires fixture\"]\nfn skipped() {}\n";
        assert_eq!(
            annotated_functions(before).unwrap(),
            BTreeSet::from(["skipped".to_owned()])
        );
        assert!(removed_test_function(before.as_bytes(), b"").unwrap());
    }

    #[test]
    fn stacked_test_attributes_parse_when_retained() {
        let source =
            "#[test]\n// fixture setup\n#[ignore = \"requires fixture\"]\nfn skipped() {}\n";
        assert!(!removed_test_function(source.as_bytes(), source.as_bytes()).unwrap());
    }

    #[test]
    fn rejects_malformed_paths_and_identity_mismatch() {
        let bad_path = tree(vec![declaration(
            "[[declarations]]\npath = \"../x\"\ncategories = [\"deletion\"]\njustification = \"x\"\n",
        )]);
        assert!(evaluate("base", &[], &bad_path).is_err());
        let wrong_identity = tree(vec![file(
            DECLARATIONS_PATH,
            "base = \"wrong\"\ndeclarations = []\n",
        )]);
        assert!(evaluate("base", &[], &wrong_identity).is_err());
    }
}
