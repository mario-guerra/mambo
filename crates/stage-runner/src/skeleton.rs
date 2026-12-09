//! The `skeleton.v1` planning artifact kind (MAMBO-3-58): the compiling
//! skeleton an architect ships BEFORE the builder runs.
//!
//! MAMBO-3-55's harness spec constrains observable BEHAVIOR; a skeleton
//! constrains SHAPE. The planning plane — or the operator, for lane
//! work — ships module layout, type definitions, function signatures with
//! `todo!()` bodies and stubbed trait impls as a first-class,
//! content-addressed artifact. The code stage receives it as a named
//! stage input, the runner materializes it verbatim into the take's
//! deliverable paths before the builder's first turn, and the verify
//! stage pins its PUBLIC SURFACE against the candidate. Architectural
//! drift — the model inventing a structure the plan never called for —
//! stops being a reviewer's job three stages later and becomes a
//! mechanical stage failure.
//!
//! The artifact shape, its fail-closed parser and its canonical
//! serialization are shared with every other file-shipping planning
//! artifact ([`crate::planning_artifact`]); only the payload and the
//! enforcement differ.
//!
//! [`public_surface`] is the whole of the enforcement's input and is a
//! deliberately LEXICAL pass: `pub` item names plus their declaration
//! lines, whitespace-normalized. No type analysis, no name resolution, no
//! parser — the guard must be reproducible from bytes alone by anyone
//! reading a finding. An unrecognized dialect under-reports (the item is
//! simply not part of the pinned surface) instead of inventing a
//! constraint the builder cannot satisfy.

use std::collections::BTreeSet;

use crate::planning_artifact;

/// Contract input name carrying the artifact (code and verify stages).
pub const INPUT_NAME: &str = "skeleton";

/// The artifact kind's schema version, carried in its bytes.
pub const SCHEMA_VERSION: &str = "skeleton.v1";

/// Directory beneath [`crate::adapters::INPUT_DIR`] the runner
/// materializes the shipped skeleton files under, mirroring their
/// repository paths. The SAME bytes are also written to their repository
/// paths in the workspace — the deliverable paths, not the test tree —
/// where the builder fills in the bodies.
pub const SKELETON_DIR: &str = "skeleton";

/// One shipped skeleton file: its normalized repository-relative path and
/// its exact UTF-8 content.
pub type SkeletonFile = planning_artifact::ShippedFile;

/// Item keywords the lexical pass recognizes as opening a declaration.
const ITEM_KEYWORDS: [&str; 9] = [
    "fn", "struct", "enum", "trait", "type", "const", "static", "mod", "union",
];

/// Upper bound on the lines one declaration may span before the pass
/// gives up looking for its terminator. Rustfmt-wrapped signatures are
/// far shorter; the cap only keeps a malformed file bounded.
const DECLARATION_LINE_CAP: usize = 40;

/// One pinned element of a skeleton's public surface.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PublicItem {
    /// The declared identifier (`widget`, `Widget`, `MAX_WIDTH`).
    pub name: String,
    /// The normalized declaration: every line of the item's signature up
    /// to its body or terminator, joined and whitespace-collapsed. The
    /// visibility token is part of it, so narrowing `pub` to
    /// `pub(crate)` is a signature change.
    pub signature: String,
}

/// Parse `skeleton.v1` fail-closed ([`planning_artifact::parse`]): a
/// skeleton the runner cannot reproduce byte-for-byte is never partially
/// honored, and an artifact of any other kind is refused outright.
pub fn parse(bytes: &[u8]) -> Result<Vec<SkeletonFile>, String> {
    planning_artifact::parse(bytes, SCHEMA_VERSION)
}

/// The canonical `skeleton.v1` bytes for `files` — one skeleton, one
/// content address ([`planning_artifact::to_artifact_bytes`]).
#[must_use]
pub fn to_artifact_bytes(files: &[SkeletonFile]) -> Vec<u8> {
    planning_artifact::to_artifact_bytes(files, SCHEMA_VERSION)
}

/// The public surface of one Rust source file: every item declared with a
/// `pub` visibility, as `(name, normalized signature)`.
///
/// The pass is lexical and deterministic by construction:
///
/// - A declaration starts at a line whose trimmed text opens with a `pub`
///   visibility (`pub`, `pub(crate)`, `pub(super)`, `pub(in …)`) followed
///   by an item keyword, allowing the modifiers that may sit between them
///   (`async`, `unsafe`, `const`, `extern "C"`, `default`).
/// - The signature spans from that line to the first `{` or `;` at
///   bracket depth zero; a top-level `=` also terminates it, so a
///   constant's VALUE is a body, not a shape.
/// - Whitespace runs collapse to single spaces, so reflowing a wrapped
///   signature changes nothing.
///
/// Private items are invisible here by design (MAMBO-3-58 scope item 3:
/// builders may add private items freely), and so is anything the pass
/// does not recognize — under-reporting is the safe direction.
#[must_use]
pub fn public_surface(source: &str) -> BTreeSet<PublicItem> {
    let lines: Vec<&str> = source.lines().collect();
    let mut items = BTreeSet::new();
    for index in 0..lines.len() {
        let Some(rest) = strip_visibility(lines[index].trim()) else {
            continue;
        };
        let Some(name) = item_name(rest) else {
            continue;
        };
        items.insert(PublicItem {
            name,
            signature: normalize_signature(&declaration_text(&lines, index)),
        });
    }
    items
}

/// The text after a leading `pub` visibility, if `text` opens with one.
fn strip_visibility(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("pub")?;
    if let Some(restricted) = rest.strip_prefix('(') {
        let (_, tail) = restricted.split_once(')')?;
        let tail = tail.trim_start();
        return (!tail.is_empty()).then_some(tail);
    }
    // A separator is required: `pub_api` is an identifier, not a
    // visibility.
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
        .filter(|tail| !tail.is_empty())
}

/// The declared identifier of the item `rest` opens, if the pass
/// recognizes one.
fn item_name(rest: &str) -> Option<String> {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if !ITEM_KEYWORDS.contains(token) {
            continue;
        }
        // `const fn` is a modifier pair, not a constant.
        if *token == "const" && tokens.get(index + 1) == Some(&"fn") {
            continue;
        }
        let mut cursor = index + 1;
        if tokens.get(cursor) == Some(&"mut") {
            cursor += 1;
        }
        return identifier(tokens.get(cursor)?);
    }
    None
}

/// The leading identifier of `token` (`foo<T>(` → `foo`, `T:` → `T`).
fn identifier(token: &str) -> Option<String> {
    let name: String = token
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The raw declaration text starting at `start`: lines joined until the
/// one carrying the declaration's terminator.
fn declaration_text(lines: &[&str], start: usize) -> String {
    let mut text = String::new();
    for line in lines.iter().skip(start).take(DECLARATION_LINE_CAP) {
        let trimmed = line.trim();
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(trimmed);
        if terminator(&text).is_some() {
            break;
        }
    }
    text
}

/// Byte offset of the declaration terminator in `text`: the first `{`,
/// `;` or `=` outside any bracket pair. The bracket depth keeps `=`
/// inside generics (`pub struct S<T = u8>`) and `>` in a return arrow
/// from ending a signature early.
fn terminator(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text.char_indices() {
        match character {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            '{' | ';' | '=' if depth == 0 => return Some(offset),
            _ => {}
        }
    }
    None
}

/// The pinned signature: the declaration up to its terminator,
/// whitespace-normalized.
///
/// Whitespace survives only where it separates two words (and after a
/// closing `)`, so `pub(crate) fn` stays readable); everywhere else it is
/// dropped, and a trailing comma before a closing bracket goes with it.
/// That makes the pinned text invariant under reflow — rewrapping a long
/// signature, or adding the trailing comma rustfmt wants, is not an
/// architectural change — while staying a pure text transform.
fn normalize_signature(text: &str) -> String {
    let head = terminator(text).map_or(text, |offset| &text[..offset]);
    let mut normalized = String::with_capacity(head.len());
    let mut pending_space = false;
    for character in head.chars() {
        if character.is_whitespace() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space
            && normalized
                .chars()
                .next_back()
                .is_some_and(|previous| is_word_char(previous) || previous == ')')
            && is_word_char(character)
        {
            normalized.push(' ');
        }
        pending_space = false;
        if matches!(character, ')' | '>' | ']') && normalized.ends_with(',') {
            normalized.pop();
        }
        normalized.push(character);
    }
    while normalized.ends_with(',') {
        normalized.pop();
    }
    normalized
}

/// A character that binds to its neighbours as part of a word (so a space
/// beside it carries meaning).
fn is_word_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '"' || character == '\''
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(source: &str) -> Vec<(String, String)> {
        public_surface(source)
            .into_iter()
            .map(|item| (item.name, item.signature))
            .collect()
    }

    /// The kind id travels in the bytes, so a skeleton is parsed only as
    /// a skeleton (the shape rules themselves are covered in
    /// [`crate::planning_artifact`]).
    #[test]
    fn skeletons_round_trip_under_their_own_kind_id() {
        let files = vec![SkeletonFile {
            path: "crates/demo/src/widget.rs".to_owned(),
            content: "pub fn widget() -> u8 {\n    todo!()\n}\n".to_owned(),
        }];
        let bytes = to_artifact_bytes(&files);
        assert_eq!(parse(&bytes).expect("canonical bytes parse"), files);
        assert!(
            parse(
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "a.rs", "content": "x"}]}"#
            )
            .is_err(),
            "a harness spec is never honored as a skeleton"
        );
    }

    /// MAMBO-3-58 scope item 2: the extraction is a deterministic text
    /// pass over `pub` items — every visibility form, the modifier
    /// permutations, and rustfmt-wrapped signatures included.
    #[test]
    fn public_surface_extracts_pub_items_with_normalized_signatures() {
        let source = "\
//! A shipped skeleton.\n\
\n\
use std::fmt;\n\
\n\
/// Doc comments never declare: pub fn not_an_item();\n\
pub struct Widget {\n\
    size: u8,\n\
}\n\
\n\
pub enum Shape<T = u8> {\n\
    Round(T),\n\
}\n\
\n\
pub trait Render: fmt::Debug {\n\
    fn render(&self) -> String;\n\
}\n\
\n\
pub type Registry = Vec<Widget>;\n\
\n\
pub const MAX_WIDTH: u8 = 32;\n\
\n\
pub static mut COUNTER: u8 = 0;\n\
\n\
pub mod routing;\n\
\n\
impl Widget {\n\
    pub const fn size(&self) -> u8 {\n\
        todo!()\n\
    }\n\
\n\
    pub async unsafe fn load(\n\
        path: &str,\n\
        limit: usize,\n\
    ) -> Result<Self, fmt::Error> {\n\
        todo!()\n\
    }\n\
\n\
    fn private_helper(&self) -> u8 {\n\
        todo!()\n\
    }\n\
}\n\
\n\
pub(crate) fn wire(widget: &Widget) -> bool {\n\
    todo!()\n\
}\n\
\n\
fn free_private() {}\n";

        assert_eq!(
            surface(source),
            vec![
                ("COUNTER".to_owned(), "pub static mut COUNTER:u8".to_owned()),
                ("MAX_WIDTH".to_owned(), "pub const MAX_WIDTH:u8".to_owned()),
                ("Registry".to_owned(), "pub type Registry".to_owned()),
                (
                    "Render".to_owned(),
                    "pub trait Render:fmt::Debug".to_owned()
                ),
                ("Shape".to_owned(), "pub enum Shape<T=u8>".to_owned()),
                ("Widget".to_owned(), "pub struct Widget".to_owned()),
                (
                    "load".to_owned(),
                    "pub async unsafe fn load(path:&str,limit:usize)->Result<Self,fmt::Error>"
                        .to_owned()
                ),
                ("routing".to_owned(), "pub mod routing".to_owned()),
                ("size".to_owned(), "pub const fn size(&self)->u8".to_owned()),
                (
                    "wire".to_owned(),
                    "pub(crate) fn wire(widget:&Widget)->bool".to_owned()
                ),
            ],
            "private items and prose never enter the pinned surface"
        );
    }

    /// MAMBO-3-58 AC2 (the passing half, at the unit): filling bodies,
    /// adding private items, and reflowing a signature leave the pinned
    /// surface bit-identical — the constraint binds shape, not work.
    #[test]
    fn bodies_private_items_and_reflow_leave_the_surface_unchanged() {
        let skeleton = "\
pub struct Widget {\n\
    size: u8,\n\
}\n\
\n\
pub fn build(size: u8, label: &str) -> Widget {\n\
    todo!()\n\
}\n";
        let filled = "\
use std::fmt;\n\
\n\
pub struct Widget {\n\
    size: u8,\n\
    label: String,\n\
}\n\
\n\
struct Internal;\n\
\n\
fn normalize(label: &str) -> String {\n\
    label.trim().to_owned()\n\
}\n\
\n\
pub fn build(\n\
    size: u8,\n\
    label: &str,\n\
) -> Widget {\n\
    let _ = normalize(label);\n\
    Widget { size, label: label.to_owned() }\n\
}\n\
\n\
impl fmt::Debug for Widget {\n\
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n\
        write!(f, \"widget\")\n\
    }\n\
}\n";
        assert_eq!(public_surface(skeleton), public_surface(filled));
    }

    /// Removing an item, renaming it, narrowing its visibility, or
    /// changing its parameters all move the surface — the three drift
    /// shapes the verify guard names.
    #[test]
    fn removals_renames_and_signature_edits_move_the_surface() {
        let skeleton = "pub fn build(size: u8) -> Widget {\n    todo!()\n}\n";
        let base = public_surface(skeleton);

        let removed = public_surface("fn build(size: u8) -> Widget {\n    todo!()\n}\n");
        assert!(removed.is_empty(), "a de-published item leaves the surface");

        let renamed = public_surface("pub fn make(size: u8) -> Widget {\n    todo!()\n}\n");
        assert!(renamed.iter().all(|item| item.name != "build"));

        let narrowed =
            public_surface("pub(crate) fn build(size: u8) -> Widget {\n    todo!()\n}\n");
        assert_ne!(narrowed, base, "narrowing `pub` is a signature change");

        let retyped = public_surface("pub fn build(size: u16) -> Widget {\n    todo!()\n}\n");
        assert_ne!(retyped, base, "a parameter type is part of the signature");
        assert_eq!(
            retyped.iter().next().map(|item| item.name.as_str()),
            Some("build"),
            "the item is still named, so the guard reports a change, not a removal"
        );
    }
}
