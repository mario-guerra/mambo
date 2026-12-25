//! Deterministic, tree-to-tree publication admission guards (SALSA-3-40).
//!
//! Single source of truth for the deletion/test-surface declaration rules.
//! `gh::admission` re-exports this module verbatim for publish admission;
//! the execution runner reuses the SAME `evaluate` for the test-stage
//! pre-check and `guarded_findings`/`stage_input_contract` to surface the
//! contract in code/fix stage inputs, so the rules cannot drift.

use std::collections::{BTreeMap, BTreeSet};

use crate::archive::{TreeFile, ValidatedTree};

/// Repository-relative path of the declarations file the guard reads.
pub const DECLARATIONS_PATH: &str = ".mambo/deletion-declarations.toml";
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
    let findings = guarded_findings(base, &result.files)?;
    let base_map = files_by_path(base)?;
    let result = files_by_path(&result.files)?;
    // If this candidate has zero guarded findings AND `.mambo/deletion-declarations.toml`
    // is byte-identical to `base` (inherited untouched from a prior merged publication),
    // do not fail the candidate on the prior merge's `base` SHA.
    if findings.is_empty()
        && let (Some(before), Some(after)) = (
            base_map.get(DECLARATIONS_PATH),
            result.get(DECLARATIONS_PATH),
        )
        && before.content == after.content
        && before.mode == after.mode
    {
        return Ok(());
    }
    let declarations = parse_declarations(&result, pinned_base)?;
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

/// The guard-policed changes between two trees: every path the guard will
/// require a declaration for, keyed by path with the exact category set the
/// declaration must carry. This is the single findings computation
/// `evaluate` enforces against — stage-input rendering reuses it so the
/// advertised contract can never diverge from the enforced one.
pub fn guarded_findings(
    base: &[TreeFile],
    result: &[TreeFile],
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let base = files_by_path(base)?;
    let result = files_by_path(result)?;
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
    Ok(findings)
}

/// Renders the declarations contract a stage input must carry for the given
/// findings, or `None` when the diff touches nothing the guard polices. The
/// text names the exact file, format, and per-path categories `evaluate`
/// will enforce at the test-stage pre-check and at publish admission.
#[must_use]
pub fn stage_input_contract(
    pinned_base: &str,
    findings: &BTreeMap<String, BTreeSet<String>>,
) -> Option<String> {
    if findings.is_empty() {
        return None;
    }
    let mut text = String::from(
        "## Publication declarations contract\n\
         Your change modifies or deletes guard-policed paths (tests or \
         deletions). Publication is refused — and the test stage fails \
         before running any tests — unless the committed tree contains \
         `",
    );
    text.push_str(DECLARATIONS_PATH);
    text.push_str("` declaring EXACTLY these paths with these categories:\n");
    for (path, categories) in findings {
        let categories: Vec<_> = categories.iter().cloned().collect();
        text.push_str(&format!("- `{path}` [{}]\n", categories.join(",")));
    }
    text.push_str(&format!(
        "\nRequired file format (TOML; parsed fail-closed):\n\
         ```toml\n\
         base = \"{pinned_base}\"\n\
         \n\
         [[declarations]]\n\
         path = \"<one policed path from the list above>\"\n\
         categories = [<its exact categories from the list above>]\n\
         justification = \"<non-empty reason for the change>\"\n\
         ```\n\
         One `[[declarations]]` entry per listed path, no extras. Valid \
         categories are \"{DELETION}\", \"{TEST_PATH}\", and \
         \"{TEST_FUNCTION}\".\n"
    ));
    Some(text)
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
/// function signature. A shared lexical view hides comments and literals
/// before both brace validation and attribute extraction.
fn annotated_functions(source: &str) -> Result<BTreeSet<String>, String> {
    let visible = visible_source(source)?;
    let mut depth = 0i32;
    for byte in visible.bytes() {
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

    let lines: Vec<_> = visible.lines().collect();
    let mut functions = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let attribute = line.trim();
        if test_attribute(attribute)? {
            let mut signature_index = index + 1;
            while let Some(candidate) = lines.get(signature_index) {
                let candidate = candidate.trim();
                if (candidate.starts_with("#[") && candidate.ends_with(']')) || candidate.is_empty()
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
        }
    }
    Ok(functions)
}

fn test_attribute(attribute: &str) -> Result<bool, String> {
    if attribute == "#[test]" || attribute == "#[tokio::test]" {
        return Ok(true);
    }
    if let Some(parameters) = attribute
        .strip_prefix("#[tokio::test(")
        .and_then(|rest| rest.strip_suffix(")]"))
    {
        return balanced_parameters(parameters)
            .then_some(true)
            .ok_or_else(|| "unsupported test attribute form".to_owned());
    }
    if attribute.starts_with("#[test")
        || (attribute.starts_with("#[") && attribute.contains("::test"))
    {
        return Err("unsupported test attribute form".to_owned());
    }
    Ok(false)
}

fn balanced_parameters(parameters: &str) -> bool {
    let mut delimiters = Vec::new();
    for byte in parameters.bytes() {
        match byte {
            b'(' | b'[' | 0x7b => delimiters.push(byte),
            b')' | b']' | 0x7d
                if !matches!(
                    (delimiters.pop(), byte),
                    (Some(b'('), b')') | (Some(b'['), b']') | (Some(0x7b), 0x7d)
                ) =>
            {
                return false;
            }
            _ => {}
        }
    }
    delimiters.is_empty()
}

fn visible_source(source: &str) -> Result<String, String> {
    let bytes = source.as_bytes();
    let mut visible = bytes.to_vec();
    let mut index = 0;
    while index < bytes.len() {
        let end = if bytes[index..].starts_with(b"//") {
            bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|length| index + length)
                .unwrap_or(bytes.len())
        } else if bytes[index..].starts_with(b"/*") {
            block_comment_end(bytes, index)?
        } else if let Some(end) = raw_literal_end(bytes, index)? {
            end
        } else if bytes[index..].starts_with(b"b\"") || bytes[index] == b'\"' {
            quoted_literal_end(bytes, index + usize::from(bytes[index] == b'b'))?
        } else if bytes[index..].starts_with(b"b'") {
            character_literal_end(bytes, index + 1, true).unwrap_or(index + 1)
        } else if bytes[index] == b'\'' {
            character_literal_end(bytes, index, false).unwrap_or(index + 1)
        } else {
            index + 1
        };
        if end > index + 1 {
            for byte in &mut visible[index..end] {
                if *byte != b'\n' && *byte != b'\r' {
                    *byte = b' ';
                }
            }
        }
        index = end;
    }
    String::from_utf8(visible).map_err(|_| "Rust source is not UTF-8".to_owned())
}

fn block_comment_end(bytes: &[u8], start: usize) -> Result<usize, String> {
    let mut depth = 1;
    let mut index = start + 2;
    while index + 1 < bytes.len() {
        match &bytes[index..index + 2] {
            b"/*" => {
                depth += 1;
                index += 2;
            }
            b"*/" => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return Ok(index);
                }
            }
            _ => index += 1,
        }
    }
    Err("Rust source has unterminated block comment".to_owned())
}

fn raw_literal_end(bytes: &[u8], start: usize) -> Result<Option<usize>, String> {
    let prefix = if bytes[start..].starts_with(b"br") {
        2
    } else if bytes[start] == b'r' {
        1
    } else {
        return Ok(None);
    };
    let mut quote = start + prefix;
    while quote < bytes.len() && bytes[quote] == b'#' {
        quote += 1;
    }
    if quote >= bytes.len() || bytes[quote] != b'\"' {
        return Ok(None);
    }
    let hashes = quote - start - prefix;
    let mut index = quote + 1;
    while index < bytes.len() {
        if bytes[index] == b'\"' && bytes[index + 1..].starts_with(&vec![b'#'; hashes]) {
            return Ok(Some(index + 1 + hashes));
        }
        index += 1;
    }
    Err("Rust source has unterminated raw string literal".to_owned())
}

fn quoted_literal_end(bytes: &[u8], quote: usize) -> Result<usize, String> {
    let mut index = quote + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index == bytes.len() {
                    break;
                }
                if bytes[index] == b'\r' {
                    index += 1;
                    if index < bytes.len() && bytes[index] == b'\n' {
                        index += 1;
                    }
                } else {
                    index += 1;
                }
            }
            b'\"' => return Ok(index + 1),
            _ => index += 1,
        }
    }
    Err("Rust source has unterminated string literal".to_owned())
}

fn character_literal_end(bytes: &[u8], quote: usize, byte_literal: bool) -> Option<usize> {
    let mut index = quote + 1;
    let character_start = *bytes.get(index)?;
    if matches!(character_start, b'\n' | b'\r' | b'\'') {
        return None;
    }

    if character_start == b'\\' {
        index += 1;
        match *bytes.get(index)? {
            b'\\' | b'\'' | b'"' | b'n' | b'r' | b't' | b'0' => index += 1,
            b'x' => {
                index += 1;
                for _ in 0..2 {
                    if !bytes.get(index).is_some_and(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    index += 1;
                }
            }
            b'u' if !byte_literal => index = unicode_escape_end(bytes, index + 1)?,
            _ => return None,
        }
    } else {
        let character = std::str::from_utf8(&bytes[index..]).ok()?.chars().next()?;
        if byte_literal && !character.is_ascii() {
            return None;
        }
        index += character.len_utf8();
    }

    (bytes.get(index) == Some(&b'\'')).then_some(index + 1)
}

fn unicode_escape_end(bytes: &[u8], mut index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&0x7b) {
        return None;
    }
    index += 1;

    let mut digits = 0;
    let value_start = index;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            0x7d if digits > 0 => break,
            b'_' if digits > 0 => {}
            byte if byte.is_ascii_hexdigit() && digits < 6 => {
                digits += 1;
            }
            _ => return None,
        }
        index += 1;
    }
    if bytes.get(index) != Some(&0x7d) {
        return None;
    }

    let hex: String = bytes[value_start..index]
        .iter()
        .filter(|byte| **byte != b'_')
        .map(|byte| char::from(*byte))
        .collect();
    let value = u32::from_str_radix(&hex, 16).ok()?;
    char::from_u32(value)?;
    Some(index + 1)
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
    fn lexical_forms_hide_braces_and_test_attributes() {
        let source = r####"
// #[test] fn line() { }
/* outer { /* #[test] */ } */
let ordinary = "#[test] { }";
let byte = b"#[test] { }";
let raw = r"#[test] { }";
let raw_hash = r##"#[test] { }"##;
let raw_byte = br"#[test] { }";
let raw_byte_hash = br##"#[test] { }"##;
let character = '{';
let byte_character = b'}';
#[test]
fn actual() {}
"####;
        assert_eq!(
            annotated_functions(source).unwrap(),
            BTreeSet::from(["actual".to_owned()])
        );
    }

    #[test]
    fn recognizes_tokio_parameterized_test_and_rejects_bad_forms() {
        assert_eq!(
            annotated_functions(
                r###"#[tokio::test(flavor = "current_thread")]
async fn named() {}
"###
            )
            .unwrap(),
            BTreeSet::from(["named".to_owned()])
        );
        for source in [
            "#[tokio::test(]\nfn bad() {}",
            "#[tokio::test(flavor = \"x\"]\nfn bad() {}",
            "#[tokio::test(])]\nfn bad() {}",
            "#[tokio::test([)]\nfn bad() {}",
            "#[other::test]\nfn bad() {}",
            "#[test(foo)]\nfn bad() {}",
        ] {
            assert!(annotated_functions(source).is_err(), "{source}");
        }
    }

    #[test]
    fn malformed_lexical_forms_and_code_braces_refuse() {
        for source in [
            "let x = \"unterminated",
            "let x = b\"unterminated",
            "let x = r#\"unterminated",
            "let x = br#\"unterminated",
            "/* unterminated",
            "fn x() \u{7b}",
        ] {
            assert!(annotated_functions(source).is_err(), "{source}");
        }
    }

    #[test]
    fn invalid_character_escapes_remain_visible() {
        for source in [r"let bad = '\q';", r"let bad = '\u{xyz}';"] {
            let visible = visible_source(source).unwrap();
            assert_eq!(visible, source, "{source}");
        }
    }

    #[test]
    fn unicode_character_escapes_with_consecutive_or_trailing_underscores_are_hidden() {
        for source in [
            r"let character = '\u{10__FFFF}';",
            r"let character = '\u{10FFFF_}';",
        ] {
            let visible = visible_source(source).unwrap();
            assert!(!visible.contains("u\u{7b}"), "{source}");
            assert_eq!(visible.lines().count(), source.lines().count(), "{source}");
        }
    }

    #[test]
    fn unrecognized_apostrophes_remain_visible() {
        let visible = visible_source("let lifetime = 'label: loop {}; let bad = ';").unwrap();
        assert!(visible.contains("'label"));
        assert!(visible.contains("= ' ;") || visible.contains("= ';"));
    }

    #[test]
    fn repository_rust_source_corpus_is_accepted() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let output = std::process::Command::new("git")
            .current_dir(&root)
            .args(["ls-files", "*.rs"])
            .output()
            .unwrap();
        assert!(output.status.success());
        for path in String::from_utf8(output.stdout).unwrap().lines() {
            let source = std::fs::read_to_string(root.join(path)).unwrap();
            annotated_functions(&source).unwrap_or_else(|error| panic!("{path}: {error}"));
        }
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

    #[test]
    fn stage_input_contract_names_each_policed_path_and_the_exact_format() {
        let base = [file("crates/a/tests/x.rs", "x"), file("doc.md", "d")];
        let result = [file("crates/a/tests/x.rs", "y"), file("doc.md", "d")];
        let findings = guarded_findings(&base, &result).unwrap();
        let contract = stage_input_contract("pinned", &findings).unwrap();
        assert!(contract.contains(DECLARATIONS_PATH));
        assert!(contract.contains("`crates/a/tests/x.rs` [test-path]"));
        assert!(contract.contains("base = \"pinned\""));
        assert!(contract.contains("[[declarations]]"));
        assert!(!contract.contains("doc.md"));

        let clean = guarded_findings(&[file("doc.md", "d")], &[file("doc.md", "e")]).unwrap();
        assert!(clean.is_empty());
        assert!(stage_input_contract("pinned", &clean).is_none());
    }

    #[test]
    fn inherited_untouched_declarations_from_prior_merge_do_not_fail_clean_candidate() {
        let prior = file(
            DECLARATIONS_PATH,
            "base = \"prior-commit-sha\"\ndeclarations = []\n",
        );
        let base = [
            prior.clone(),
            file("products/v4/a.ts", "export const a = 1;"),
        ];
        let result = tree(vec![prior, file("products/v4/a.ts", "export const a = 2;")]);
        assert!(evaluate("new-base-sha", &base, &result).is_ok());
    }
}
