//! Deterministic `repomap.v2` and `source-context.v1` generation for pinned checkouts.
//!
//! Source context contains path-sorted sections for request target files, with
//! deterministic binary and head-truncation markers. `repomap.v2` is UTF-8 JSON
//! with a `schema_version` and two path-sorted tiers. The `skeleton` tier
//! normally lists every walked file with `path`, `size_bytes`, and `language`
//! (when an extractor supports it) — no symbol items — so the map stays O(file
//! count) for the whole repository. Explicit clean-room requests scope both
//! tiers to their declared paths so forbidden repository names and metadata
//! never enter model context. The scope-only `detail` tier carries full symbol
//! extraction, but only for files whose repo-relative path equals, or is under
//! a directory named by, one of the request's declared target paths (the same
//! path semantics `generate_source_context` applies). Empty declared paths mean
//! an empty detail tier, never repo-wide detail. Detail files contain a
//! language and line-sorted top-level items; every item has `name`, `kind`,
//! its trimmed `signature`, and one-based inclusive `start_line`/`end_line`
//! values. Binary/unreadable files land in path-sorted `skipped_files` with
//! `path` and `size_bytes`. `total_size_bytes` is the exact serialized
//! artifact length, and the artifact itself contains no timestamp.

use contracts::{RequestEnvelope, StageContract, StageKind, StageName, StageVerdict, VerdictKind};
use ignore::WalkBuilder;
use stage_runner::{
    AttemptWorkspace, FailureTaxonomy, RunReport, RunnerConfig, RunnerError, StageEmitter,
    sha256_artifact_ref,
};
use std::{
    collections::BTreeSet,
    error::Error,
    ffi::OsStr,
    fmt, fs,
    path::{Component, Path, PathBuf},
};
use tree_sitter::{Language, Node, Parser, Tree};

pub const SCHEMA_VERSION: &str = "repomap.v2";
pub const SOURCE_CONTEXT_SCHEMA_VERSION: &str = "source-context.v1";

const CLEAN_ROOM_HEADING: &str = "## Clean-room declaration";
const CLEAN_ROOM_PLANNING_RULE: &str = "Planning receives only this epic.";
pub const MAP_EXCEEDS_CONTEXT_BUDGET: &str = "map-exceeds-context-budget";
pub const SOURCE_FILE_LIMIT_BYTES: usize = 64 * 1024;
pub const SOURCE_CONTEXT_LIMIT_BYTES: usize = 256 * 1024;

const BINARY_PROBE_BYTES: usize = 8 * 1024;
const BINARY_MARKER: &[u8] = b"[binary file skipped]\n";
const FILE_TRUNCATION_MARKER: &[u8] = b"\n[file truncated at 65536 bytes]\n";
const TOTAL_TRUNCATION_MARKER: &[u8] = b"\n[source context truncated]\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapItem {
    pub name: String,
    pub kind: String,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedFile {
    pub path: String,
    pub language: String,
    pub items: Vec<MapItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    pub path: String,
    pub size_bytes: u64,
}

/// One repo-wide skeleton-tier entry: path and size for every walked file,
/// plus the language when an extractor supports it. Never carries items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkeletonFile {
    pub path: String,
    pub size_bytes: u64,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotArtifact {
    pub bytes: Vec<u8>,
    pub artifact_ref: String,
    pub total_size_bytes: usize,
}

/// The two content-addressed outputs of the context-snapshot stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSnapshotArtifacts {
    pub repomap: SnapshotArtifact,
    pub source_context: SnapshotArtifact,
    /// Backward-compatible alias for `repomap.artifact_ref`.
    pub artifact_ref: String,
}

#[derive(Debug)]
pub enum SnapshotError {
    /// A filesystem read that names the path it failed on, so a stale or
    /// missing checkout surfaces as an operator-readable defect instead of
    /// a bare OS error (gap #58, evidence seq 218).
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    Walk(ignore::Error),
    Parse(String),
    MapExceedsContextBudget {
        size_bytes: usize,
        budget_bytes: usize,
    },
    Runner(RunnerError),
    InvalidRequest(serde_json::Error),
    InvalidTargetPath(String),
    InvalidStageContract,
}

impl SnapshotError {
    /// Wraps a filesystem error with the path the read targeted.
    fn io(path: &Path, error: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            error,
        }
    }

    #[must_use]
    pub const fn defect(&self) -> Option<&'static str> {
        match self {
            Self::MapExceedsContextBudget { .. } => Some(MAP_EXCEEDS_CONTEXT_BUDGET),
            _ => None,
        }
    }
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, error } => {
                write!(f, "could not read {}: {error}", path.display())
            }
            Self::Walk(error) => error.fmt(f),
            Self::Parse(detail) => write!(f, "tree-sitter parse failed: {detail}"),
            Self::MapExceedsContextBudget {
                size_bytes,
                budget_bytes,
            } => write!(
                f,
                "{MAP_EXCEEDS_CONTEXT_BUDGET}: map is {size_bytes} bytes, budget is {budget_bytes} bytes"
            ),
            Self::Runner(error) => error.fmt(f),
            Self::InvalidRequest(error) => write!(f, "invalid request envelope: {error}"),
            Self::InvalidTargetPath(path) => write!(f, "invalid target path: {path}"),
            Self::InvalidStageContract => {
                f.write_str("contract does not match the frozen context-snapshot contract")
            }
        }
    }
}

impl Error for SnapshotError {}
impl From<RunnerError> for SnapshotError {
    fn from(value: RunnerError) -> Self {
        Self::Runner(value)
    }
}
impl From<serde_json::Error> for SnapshotError {
    fn from(value: serde_json::Error) -> Self {
        Self::InvalidRequest(value)
    }
}

/// A tree-sitter extractor supplies its grammar through this interface.
pub trait LanguageExtractor {
    fn language_name(&self) -> &'static str;
    fn extensions(&self) -> &'static [&'static str];
    fn grammar(&self) -> Language;
    fn items(&self, tree: &Tree, source: &str) -> Vec<MapItem>;

    fn supports(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| self.extensions().contains(&extension))
    }

    fn extract(&self, source: &str) -> Result<Vec<MapItem>, SnapshotError> {
        let mut parser = Parser::new();
        parser
            .set_language(&self.grammar())
            .map_err(|error| SnapshotError::Parse(error.to_string()))?;
        let tree = parser
            .parse(source, None)
            .ok_or_else(|| SnapshotError::Parse("parser returned no tree".to_owned()))?;
        let mut items = self.items(&tree, source);
        items.sort_by(|left, right| {
            (left.start_line, left.end_line, &left.name, &left.kind).cmp(&(
                right.start_line,
                right.end_line,
                &right.name,
                &right.kind,
            ))
        });
        Ok(items)
    }
}

pub struct RustExtractor;
impl LanguageExtractor for RustExtractor {
    fn language_name(&self) -> &'static str {
        "rust"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }
    fn grammar(&self) -> Language {
        tree_sitter_rust::LANGUAGE.into()
    }
    fn items(&self, tree: &Tree, source: &str) -> Vec<MapItem> {
        rust_items(tree.root_node(), source)
    }
}

pub struct MarkdownExtractor;
impl LanguageExtractor for MarkdownExtractor {
    fn language_name(&self) -> &'static str {
        "markdown"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["md", "markdown"]
    }
    fn grammar(&self) -> Language {
        tree_sitter_md::LANGUAGE.into()
    }
    fn items(&self, tree: &Tree, source: &str) -> Vec<MapItem> {
        let mut items = Vec::new();
        collect_markdown_headings(tree.root_node(), source, &mut items);
        items
    }
}

/// Generates a deterministic two-tier map and enforces the downstream context
/// budget. The skeleton tier covers every walked file; the detail tier carries
/// symbol items only for files under the request's declared `target_paths`.
/// Empty declared paths produce an empty detail tier (skeleton only).
pub fn generate_repomap<I, P>(
    checkout: &Path,
    target_paths: I,
    context_budget_bytes: usize,
) -> Result<SnapshotArtifact, SnapshotError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    generate_repomap_with_visibility(checkout, target_paths, context_budget_bytes, false)
}

fn generate_repomap_with_visibility<I, P>(
    checkout: &Path,
    target_paths: I,
    context_budget_bytes: usize,
    scope_skeleton: bool,
) -> Result<SnapshotArtifact, SnapshotError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let scope = target_paths
        .into_iter()
        .map(|target| {
            clean_target_path(target.as_ref()).map(|clean| relative_path(Path::new(""), &clean))
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let extractors: [&dyn LanguageExtractor; 2] = [&RustExtractor, &MarkdownExtractor];
    let mut paths = WalkBuilder::new(checkout)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != OsStr::new(".git"))
        .build()
        .filter_map(|entry| match entry {
            Ok(entry)
                if entry.path() != checkout && !entry.file_type().is_some_and(|t| t.is_dir()) =>
            {
                Some(Ok(entry.into_path()))
            }
            Ok(_) => None,
            Err(error) => Some(Err(SnapshotError::Walk(error))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort_by_key(|path| relative_path(checkout, path));

    let mut skeleton = Vec::new();
    let mut detail = Vec::new();
    let mut skipped_files = Vec::new();
    for path in paths {
        let relative = relative_path(checkout, &path);
        if scope_skeleton && !in_scope(&relative, &scope) {
            continue;
        }
        if let Some(extractor) = extractors
            .iter()
            .find(|extractor| extractor.supports(&path))
        {
            match fs::read_to_string(&path) {
                Ok(source) => {
                    skeleton.push(SkeletonFile {
                        path: relative.clone(),
                        size_bytes: source.len() as u64,
                        language: Some(extractor.language_name().to_owned()),
                    });
                    if in_scope(&relative, &scope) {
                        detail.push(MappedFile {
                            path: relative,
                            language: extractor.language_name().to_owned(),
                            items: extractor.extract(&source)?,
                        });
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                    skipped_files.push(SkippedFile {
                        path: relative,
                        size_bytes: fs::metadata(&path)
                            .map_err(|error| SnapshotError::io(&path, error))?
                            .len(),
                    });
                }
                Err(error) => return Err(SnapshotError::io(&path, error)),
            }
        } else {
            skeleton.push(SkeletonFile {
                path: relative,
                size_bytes: fs::metadata(&path)
                    .map_err(|error| SnapshotError::io(&path, error))?
                    .len(),
                language: None,
            });
        }
    }

    let bytes = serialize_map(&skeleton, &detail, &skipped_files);
    let total_size_bytes = bytes.len();
    if total_size_bytes > context_budget_bytes {
        return Err(SnapshotError::MapExceedsContextBudget {
            size_bytes: total_size_bytes,
            budget_bytes: context_budget_bytes,
        });
    }
    Ok(SnapshotArtifact {
        artifact_ref: sha256_artifact_ref(&bytes),
        bytes,
        total_size_bytes,
    })
}

/// Generates deterministic source context for the request's declared target paths.
pub fn generate_source_context<I, P>(
    checkout: &Path,
    target_paths: I,
    context_budget_bytes: usize,
) -> Result<SnapshotArtifact, SnapshotError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let mut files = BTreeSet::new();
    for target in target_paths {
        let relative = clean_target_path(target.as_ref())?;
        collect_target_files(checkout, &relative, &mut files)?;
    }

    let mut bytes = Vec::new();
    for relative in files {
        let absolute = checkout.join(&relative);
        let content = fs::read(&absolute).map_err(|error| SnapshotError::io(&absolute, error))?;
        bytes.extend_from_slice(b"===== ");
        bytes.extend_from_slice(relative_path(Path::new(""), &relative).as_bytes());
        bytes.extend_from_slice(b" =====\n");
        if content[..content.len().min(BINARY_PROBE_BYTES)].contains(&0) {
            bytes.extend_from_slice(BINARY_MARKER);
            continue;
        }

        let body_len = content.len().min(SOURCE_FILE_LIMIT_BYTES);
        bytes.extend_from_slice(&content[..body_len]);
        if content.len() > SOURCE_FILE_LIMIT_BYTES {
            bytes.extend_from_slice(FILE_TRUNCATION_MARKER);
        } else if !content.ends_with(b"\n") {
            bytes.push(b'\n');
        }
    }

    let total_limit = context_budget_bytes.min(SOURCE_CONTEXT_LIMIT_BYTES);
    if bytes.len() > total_limit {
        bytes = truncate_with_marker(bytes, total_limit, TOTAL_TRUNCATION_MARKER);
    }
    Ok(source_artifact(bytes))
}

/// A file is in scope iff its repo-relative path equals, or is under a
/// directory named by, one of the declared target paths. The empty cleaned
/// target (a declared `.`) names the checkout root, so everything is in scope.
fn in_scope(relative: &str, scope: &BTreeSet<String>) -> bool {
    scope.iter().any(|target| {
        target.is_empty()
            || relative == target
            || relative
                .strip_prefix(target.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn clean_target_path(path: &Path) -> Result<PathBuf, SnapshotError> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err(SnapshotError::InvalidTargetPath(
            path.to_string_lossy().into_owned(),
        ));
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(component) => clean.push(component),
            Component::CurDir => {}
            _ => {
                return Err(SnapshotError::InvalidTargetPath(
                    path.to_string_lossy().into_owned(),
                ));
            }
        }
    }
    Ok(clean)
}

fn collect_target_files(
    checkout: &Path,
    relative: &Path,
    files: &mut BTreeSet<PathBuf>,
) -> Result<(), SnapshotError> {
    let target = checkout.join(relative);
    let metadata =
        fs::symlink_metadata(&target).map_err(|error| SnapshotError::io(&target, error))?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if metadata.is_file() {
        files.insert(relative.to_path_buf());
        return Ok(());
    }
    if !metadata.is_dir() {
        return Ok(());
    }

    let mut children = fs::read_dir(&target)
        .map_err(|error| SnapshotError::io(&target, error))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| SnapshotError::io(&target, error))?;
    children.sort();
    for child in children {
        if child == OsStr::new(".git") {
            continue;
        }
        collect_target_files(checkout, &relative.join(child), files)?;
    }
    Ok(())
}

fn truncate_with_marker(mut bytes: Vec<u8>, limit: usize, marker: &[u8]) -> Vec<u8> {
    if limit >= marker.len() {
        bytes.truncate(limit - marker.len());
        bytes.extend_from_slice(marker);
    } else {
        bytes.clear();
        bytes.extend_from_slice(&marker[..limit]);
    }
    bytes
}

fn source_artifact(bytes: Vec<u8>) -> SnapshotArtifact {
    SnapshotArtifact {
        artifact_ref: sha256_artifact_ref(&bytes),
        total_size_bytes: bytes.len(),
        bytes,
    }
}

/// Runs the deterministic stage using the runner's workspace and terminal emitter.
pub fn run_context_snapshot_stage<E: StageEmitter>(
    config: &RunnerConfig,
    contract: &StageContract,
    pinned_checkout: &Path,
    context_budget_bytes: usize,
    emitter: &mut E,
) -> Result<ContextSnapshotArtifacts, SnapshotError> {
    if contract.name != StageName::ContextSnapshot
        || contract.kind != StageKind::Deterministic
        || contract.verdict_spec.kind != VerdictKind::PassFail
        || contract.retry.max_format_repairs != 0
        || contract.expected_outputs.as_slice() != [SCHEMA_VERSION, SOURCE_CONTEXT_SCHEMA_VERSION]
    {
        return Err(SnapshotError::InvalidStageContract);
    }
    let workspace = AttemptWorkspace::materialize(config, contract)?;
    let result = (|| {
        let request_path = workspace.path().join("inputs/request");
        let request: RequestEnvelope = serde_json::from_slice(
            &fs::read(&request_path).map_err(|error| SnapshotError::io(&request_path, error))?,
        )?;
        let declared_paths = request
            .targets
            .iter()
            .filter_map(|target| target.paths.as_ref())
            .flatten()
            .cloned()
            .collect::<Vec<_>>();
        let clean_room = declares_clean_room(pinned_checkout, &declared_paths)?;
        let mut context_paths = declared_paths.clone();
        if !clean_room {
            context_paths.extend(baseline_context_paths(pinned_checkout)?);
        }
        let repomap = generate_repomap_with_visibility(
            pinned_checkout,
            &context_paths,
            context_budget_bytes,
            clean_room,
        )?;
        let source_context =
            generate_source_context(pinned_checkout, context_paths, context_budget_bytes)?;
        Ok::<_, SnapshotError>((repomap, source_context))
    })();
    match result {
        Ok((repomap, source_context)) => {
            // Persistence is the caller's responsibility: the returned
            // artifacts carry their bytes and content addresses, and the
            // orchestration layer writes them to the durable artifact store.
            emitter.emit_stage_end(&RunReport {
                verdict: StageVerdict::Pass,
                attempts: 1,
                format_repairs: 0,
                pre_invocation_budget_refusal: false,
                taxonomy: None,
                output: None,
            });
            Ok(ContextSnapshotArtifacts {
                artifact_ref: repomap.artifact_ref.clone(),
                repomap,
                source_context,
            })
        }
        Err(error) => {
            emitter.emit_stage_end(&RunReport {
                verdict: StageVerdict::Fail,
                attempts: 1,
                format_repairs: 0,
                pre_invocation_budget_refusal: false,
                taxonomy: Some(if error.defect().is_some() {
                    FailureTaxonomy::Substantive
                } else {
                    FailureTaxonomy::Tooling
                }),
                output: None,
            });
            Err(error)
        }
    }
}

fn declares_clean_room(checkout: &Path, target_paths: &[String]) -> Result<bool, SnapshotError> {
    let mut files = BTreeSet::new();
    for target in target_paths {
        let relative = clean_target_path(Path::new(target))?;
        collect_target_files(checkout, &relative, &mut files)?;
    }
    for relative in files {
        let is_markdown = relative
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| matches!(extension, "md" | "markdown"));
        if !is_markdown {
            continue;
        }
        let path = checkout.join(relative);
        match fs::read_to_string(&path) {
            Ok(content)
                if content.contains(CLEAN_ROOM_HEADING)
                    && content.contains(CLEAN_ROOM_PLANNING_RULE) =>
            {
                return Ok(true);
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {}
            Err(error) => return Err(SnapshotError::io(&path, error)),
        }
    }
    Ok(false)
}

/// Paths every ordinary planning snapshot includes regardless of declared
/// targets. Clean-room requests deliberately omit this baseline because their
/// declaration makes the target document the sole planning input.
fn baseline_context_paths(checkout: &Path) -> Result<Vec<String>, SnapshotError> {
    let mut paths = Vec::new();
    if checkout.join(".lockedfiles").is_file() {
        paths.push(".lockedfiles".to_owned());
    }
    collect_manifest_paths(checkout, checkout, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_manifest_paths(
    root: &Path,
    dir: &Path,
    paths: &mut Vec<String>,
) -> Result<(), SnapshotError> {
    for entry in fs::read_dir(dir).map_err(|error| SnapshotError::io(dir, error))? {
        let entry = entry.map_err(|error| SnapshotError::io(dir, error))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), ".git" | "target" | "node_modules" | ".tmp") {
                collect_manifest_paths(root, &path, paths)?;
            }
        } else if name == "Cargo.toml" {
            paths.push(relative_path(root, &path));
        }
    }
    Ok(())
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn rust_items(root: Node<'_>, source: &str) -> Vec<MapItem> {
    let mut items = Vec::new();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        match node.kind() {
            "function_item" => push_named_item(&mut items, node, source, "function"),
            "struct_item" => push_named_item(&mut items, node, source, "struct"),
            "enum_item" => push_named_item(&mut items, node, source, "enum"),
            "union_item" => push_named_item(&mut items, node, source, "union"),
            "trait_item" => push_named_item(&mut items, node, source, "trait"),
            "type_item" => push_named_item(&mut items, node, source, "type"),
            "mod_item" => push_named_item(&mut items, node, source, "module"),
            "const_item" => push_named_item(&mut items, node, source, "const"),
            "static_item" => push_named_item(&mut items, node, source, "static"),
            "impl_item" => collect_impl_items(node, source, &mut items),
            "macro_invocation" => push_macro_item(&mut items, node, source),
            "expression_statement"
            | "let_declaration"
            | "use_declaration"
            | "extern_crate_declaration" => push_statement_item(&mut items, node, source),
            _ => {}
        }
    }
    items
}

fn collect_impl_items(node: Node<'_>, source: &str, items: &mut Vec<MapItem>) {
    if let Some(body) = node.child_by_field_name("body") {
        let mut cursor = body.walk();
        for child in body.named_children(&mut cursor) {
            match child.kind() {
                "function_item" => push_named_item(items, child, source, "method"),
                "const_item" => push_named_item(items, child, source, "const"),
                "type_item" => push_named_item(items, child, source, "type"),
                _ => {}
            }
        }
    }
}

fn push_named_item(items: &mut Vec<MapItem>, node: Node<'_>, source: &str, kind: &str) {
    let name = node
        .child_by_field_name("name")
        .and_then(|name| name.utf8_text(source.as_bytes()).ok())
        .unwrap_or("<anonymous>");
    items.push(map_item(node, source, name, kind));
}

fn push_macro_item(items: &mut Vec<MapItem>, node: Node<'_>, source: &str) {
    let name = node
        .child_by_field_name("macro")
        .and_then(|name| name.utf8_text(source.as_bytes()).ok())
        .unwrap_or("<macro>");
    items.push(map_item(node, source, name, "statement"));
}

fn push_statement_item(items: &mut Vec<MapItem>, node: Node<'_>, source: &str) {
    let signature = source[node.start_byte()..node.end_byte()]
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    let name = signature
        .split(|character: char| character.is_whitespace() || character == '(' || character == ';')
        .find(|part| !part.is_empty())
        .unwrap_or("<statement>");
    items.push(map_item(node, source, name, "statement"));
}

fn map_item(node: Node<'_>, source: &str, name: &str, kind: &str) -> MapItem {
    let signature = source[node.start_byte()..node.end_byte()]
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    MapItem {
        name: name.to_owned(),
        kind: kind.to_owned(),
        signature,
        start_line: node.start_position().row + 1,
        end_line: inclusive_end_line(node),
    }
}

fn inclusive_end_line(node: Node<'_>) -> usize {
    let end = node.end_position();
    if end.column == 0 && end.row > node.start_position().row {
        end.row
    } else {
        end.row + 1
    }
}

fn collect_markdown_headings(node: Node<'_>, source: &str, items: &mut Vec<MapItem>) {
    if matches!(node.kind(), "atx_heading" | "setext_heading") {
        let signature = source[node.start_byte()..node.end_byte()]
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let name = signature.trim_matches('#').trim();
        items.push(MapItem {
            name: name.to_owned(),
            kind: "heading".to_owned(),
            signature,
            start_line: node.start_position().row + 1,
            end_line: inclusive_end_line(node),
        });
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_markdown_headings(child, source, items);
    }
}

fn serialize_map(
    skeleton: &[SkeletonFile],
    detail: &[MappedFile],
    skipped_files: &[SkippedFile],
) -> Vec<u8> {
    let mut total = 0;
    loop {
        let json = render_map(skeleton, detail, skipped_files, total);
        let next = json.len();
        if next == total {
            return json.into_bytes();
        }
        total = next;
    }
}

fn render_map(
    skeleton: &[SkeletonFile],
    detail: &[MappedFile],
    skipped_files: &[SkippedFile],
    total: usize,
) -> String {
    let skeleton = skeleton
        .iter()
        .map(render_skeleton_file)
        .collect::<Vec<_>>()
        .join(",");
    let detail = detail.iter().map(render_file).collect::<Vec<_>>().join(",");
    let skipped = skipped_files
        .iter()
        .map(|file| {
            format!(
                "{{\"path\":{},\"size_bytes\":{}}}",
                json_string(&file.path),
                file.size_bytes
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema_version\":\"{SCHEMA_VERSION}\",\"skeleton\":[{skeleton}],\"detail\":[{detail}],\"skipped_files\":[{skipped}],\"total_size_bytes\":{total}}}\n"
    )
}

fn render_skeleton_file(file: &SkeletonFile) -> String {
    match &file.language {
        Some(language) => format!(
            "{{\"path\":{},\"size_bytes\":{},\"language\":{}}}",
            json_string(&file.path),
            file.size_bytes,
            json_string(language)
        ),
        None => format!(
            "{{\"path\":{},\"size_bytes\":{}}}",
            json_string(&file.path),
            file.size_bytes
        ),
    }
}

fn render_file(file: &MappedFile) -> String {
    let items = file
        .items
        .iter()
        .map(render_item)
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"path\":{},\"language\":{},\"items\":[{items}]}}",
        json_string(&file.path),
        json_string(&file.language)
    )
}

fn render_item(item: &MapItem) -> String {
    format!(
        "{{\"name\":{},\"kind\":{},\"signature\":{},\"start_line\":{},\"end_line\":{}}}",
        json_string(&item.name),
        json_string(&item.kind),
        json_string(&item.signature),
        item.start_line,
        item.end_line
    )
}

fn json_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character <= '\u{1f}' => {
                escaped.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => escaped.push(character),
        }
    }
    escaped.push('"');
    escaped
}
