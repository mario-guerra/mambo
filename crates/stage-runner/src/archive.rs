//! Strict validation of the CAS result-tree archive (a `git archive`
//! pax-format tar) and the canonical tree-content digest used for
//! idempotent adoption equality (SALSA-2-13 N8.4/N9, plan §6).
//!
//! Only the entry kinds `git archive` produces for a committed source tree
//! are accepted: pax global headers, pax extended headers (long paths),
//! directories, and regular files with canonical git modes. Everything
//! else — symlinks, hardlinks, devices, FIFOs, absolute or traversing
//! paths, duplicates, non-UTF-8 names — refuses the whole archive.
//!
//! This module lives in `stage-runner` (SALSA-3-14) so the result-tree
//! capture seam canonicalizes and validates with the SAME code the
//! publication admission path (`gh::archive`, a verbatim re-export) runs:
//! an unpublishable tree fails the run at capture, before the request can
//! converge, while publish keeps its independent fail-closed backstop.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

/// Domain-separation tag of the canonical tree-content digest. Changing
/// the serialization is a breaking change and requires a new tag.
pub const TREE_DIGEST_DOMAIN_TAG: &str = "salsa-publication-tree-v1";

/// The two canonical git file modes a published tree may contain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileMode {
    Regular,
    Executable,
}

impl FileMode {
    /// The six-octal-digit git mode literal.
    pub fn as_git_mode(self) -> &'static str {
        match self {
            Self::Regular => "100644",
            Self::Executable => "100755",
        }
    }

    /// Parses a git mode literal (`git ls-tree` output).
    pub fn from_git_mode(mode: &str) -> Option<Self> {
        match mode {
            "100644" => Some(Self::Regular),
            "100755" => Some(Self::Executable),
            _ => None,
        }
    }
}

/// One validated regular file of the result tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    /// Normalized repository-relative path (UTF-8, `/`-separated, no
    /// leading `./`, no trailing `/`).
    pub path: String,
    pub mode: FileMode,
    pub content: Vec<u8>,
}

/// The validated result tree: regular files plus (possibly implicit)
/// directories.
#[derive(Debug, Default)]
pub struct ValidatedTree {
    pub files: Vec<TreeFile>,
}

/// Why an archive was refused. The message names the offending entry.
#[derive(Debug, PartialEq, Eq)]
pub struct ArchiveError(pub String);

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "result-tree archive refused: {}", self.0)
    }
}

impl std::error::Error for ArchiveError {}

const BLOCK: usize = 512;

/// Parses and validates a `git archive` tar byte stream. Returns the
/// normalized regular files sorted by path bytes.
pub fn validate_archive(bytes: &[u8]) -> Result<ValidatedTree, ArchiveError> {
    if !bytes.len().is_multiple_of(BLOCK) {
        return Err(ArchiveError(format!(
            "length {} is not a multiple of {BLOCK}",
            bytes.len()
        )));
    }
    let mut files: BTreeMap<String, TreeFile> = BTreeMap::new();
    let mut directories: BTreeSet<String> = BTreeSet::new();
    let mut offset = 0usize;
    // A pax extended header's `path` override applies to the next entry.
    let mut pending_path: Option<String> = None;
    loop {
        if offset + BLOCK > bytes.len() {
            return Err(ArchiveError(
                "truncated: missing end-of-archive blocks".to_owned(),
            ));
        }
        let header = &bytes[offset..offset + BLOCK];
        if header.iter().all(|&byte| byte == 0) {
            // End of archive: a second zero block and only zero padding after.
            let rest = &bytes[offset + BLOCK..];
            if rest.len() < BLOCK || rest.iter().any(|&byte| byte != 0) {
                return Err(ArchiveError("malformed end-of-archive marker".to_owned()));
            }
            break;
        }
        verify_checksum(header)?;
        let type_flag = header[156];
        let size = octal_field(&header[124..136], "size")?;
        let data_start = offset + BLOCK;
        let data_end = data_start
            .checked_add(size)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| ArchiveError("entry data exceeds archive length".to_owned()))?;
        let data = &bytes[data_start..data_end];
        let padded = size.div_ceil(BLOCK) * BLOCK;
        match type_flag {
            // pax global header: `git archive` records the commit here.
            b'g' => {
                if pending_path.is_some() {
                    return Err(ArchiveError(
                        "extended header followed by a global header".to_owned(),
                    ));
                }
            }
            // pax extended header for the next entry (long paths).
            b'x' => {
                if pending_path.is_some() {
                    return Err(ArchiveError("consecutive extended headers".to_owned()));
                }
                pending_path = parse_pax_records(data)?;
            }
            // Directory.
            b'5' => {
                let name = entry_name(header, pending_path.take())?;
                let name = name.strip_suffix('/').unwrap_or(&name).to_owned();
                let path = normalize_path(&name)?;
                if !directories.insert(path.clone()) {
                    return Err(ArchiveError(format!("duplicate directory {path:?}")));
                }
                if files.contains_key(&path) {
                    return Err(ArchiveError(format!(
                        "{path:?} is both a file and a directory"
                    )));
                }
            }
            // Regular file.
            b'0' | 0 => {
                let name = entry_name(header, pending_path.take())?;
                let path = normalize_path(&name)?;
                let mode_bits = octal_field(&header[100..108], "mode")? & 0o7777;
                let mode = match mode_bits {
                    0o644 => FileMode::Regular,
                    0o755 => FileMode::Executable,
                    other => {
                        return Err(ArchiveError(format!(
                            "{path:?} has non-canonical mode {other:o}; only 644 and 755 are publishable"
                        )));
                    }
                };
                if directories.contains(&path) {
                    return Err(ArchiveError(format!(
                        "{path:?} is both a file and a directory"
                    )));
                }
                let file = TreeFile {
                    path: path.clone(),
                    mode,
                    content: data.to_vec(),
                };
                if files.insert(path.clone(), file).is_some() {
                    return Err(ArchiveError(format!("duplicate file {path:?}")));
                }
            }
            // Everything else is refused by kind. The diagnostic names the
            // offending path and its numeric mode (SALSA-3-14) so a
            // capture-time refusal is actionable without the archive bytes.
            other => {
                let kind = match other {
                    b'1' => "hardlink",
                    b'2' => "symlink",
                    b'3' | b'4' => "device node",
                    b'6' => "fifo",
                    b'7' => "high-performance file",
                    _ => "unknown entry type",
                };
                let name = entry_name(header, pending_path.take())
                    .unwrap_or_else(|_| "<non-UTF-8 name>".to_owned());
                let mode_bits = octal_field(&header[100..108], "mode").unwrap_or(0) & 0o7777;
                return Err(ArchiveError(format!(
                    "unsupported {kind} entry {name:?} (type flag {:?}, mode {mode_bits:o})",
                    other as char
                )));
            }
        }
        offset = data_start + padded;
    }
    if pending_path.is_some() {
        return Err(ArchiveError(
            "dangling extended header at end of archive".to_owned(),
        ));
    }
    // Every file path must be consistent with the directory set: no file
    // path may pass through another file.
    for path in files.keys() {
        let mut prefix = String::new();
        for segment in path
            .split('/')
            .rev()
            .skip(1)
            .collect::<Vec<_>>()
            .iter()
            .rev()
        {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(segment);
            if files.contains_key(&prefix) {
                return Err(ArchiveError(format!(
                    "{path:?} passes through regular file {prefix:?}"
                )));
            }
        }
    }
    Ok(ValidatedTree {
        files: files.into_values().collect(),
    })
}

/// Canonicalizes regular-file modes in a tar byte stream at result-tree
/// capture (SALSA-3-14): every regular entry becomes exactly `0644`, or
/// `0755` when any executable bit is set — the only modes
/// [`validate_archive`] accepts. Directories, pax headers, and every
/// other entry kind are left byte-identical for the strict validator to
/// judge; this function never widens what is publishable, it only
/// normalizes the regular-file permission variants (`664`, `775`,
/// setuid/setgid/sticky, …) that a builder workspace can introduce.
pub fn canonicalize_modes(bytes: &[u8]) -> Result<Vec<u8>, ArchiveError> {
    if !bytes.len().is_multiple_of(BLOCK) {
        return Err(ArchiveError(format!(
            "length {} is not a multiple of {BLOCK}",
            bytes.len()
        )));
    }
    let mut out = bytes.to_vec();
    let mut offset = 0usize;
    loop {
        if offset + BLOCK > out.len() {
            return Err(ArchiveError(
                "truncated: missing end-of-archive blocks".to_owned(),
            ));
        }
        if out[offset..offset + BLOCK].iter().all(|&byte| byte == 0) {
            // End-of-archive marker; trailer shape is the validator's job.
            break;
        }
        verify_checksum(&out[offset..offset + BLOCK])?;
        let type_flag = out[offset + 156];
        let size = octal_field(&out[offset + 124..offset + 136], "size")?;
        let padded = size.div_ceil(BLOCK) * BLOCK;
        if matches!(type_flag, b'0' | 0) {
            let mode_bits = octal_field(&out[offset + 100..offset + 108], "mode")? & 0o7777;
            let canonical = if mode_bits & 0o111 != 0 { 0o755 } else { 0o644 };
            if mode_bits != canonical {
                let header = &mut out[offset..offset + BLOCK];
                let mode_text = format!("{canonical:07o}\0");
                header[100..108].copy_from_slice(mode_text.as_bytes());
                rewrite_checksum(header);
            }
        }
        offset = offset
            .checked_add(BLOCK + padded)
            .filter(|&next| next <= out.len())
            .ok_or_else(|| ArchiveError("entry data exceeds archive length".to_owned()))?;
    }
    Ok(out)
}

/// Recomputes the ustar header checksum after a header edit.
fn rewrite_checksum(header: &mut [u8]) {
    header[148..156].fill(b' ');
    let sum: usize = header.iter().map(|&byte| byte as usize).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
}

/// The canonical tree-content digest: a domain-tagged, length-framed
/// serialization of the sorted `(path, git mode, SHA-256(content))`
/// entries. This — never raw archive bytes and never commit SHAs — is the
/// adoption-equality notion between the CAS result tree and a fetched
/// remote branch tree.
pub fn canonical_tree_digest(files: &[TreeFile]) -> String {
    let mut sorted: Vec<&TreeFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut hasher = Sha256::new();
    hasher.update(TREE_DIGEST_DOMAIN_TAG.as_bytes());
    hasher.update([0u8]);
    hasher.update((sorted.len() as u64).to_le_bytes());
    for file in sorted {
        let path = file.path.as_bytes();
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path);
        hasher.update(file.mode.as_git_mode().as_bytes());
        let content_hash: [u8; 32] = Sha256::digest(&file.content).into();
        hasher.update(content_hash);
    }
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

/// Materializes the validated tree under `root` (an empty work tree).
pub fn materialize(tree: &ValidatedTree, root: &std::path::Path) -> std::io::Result<()> {
    for file in &tree.files {
        let path = root.join(&file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &file.content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = match file.mode {
                FileMode::Regular => 0o644,
                FileMode::Executable => 0o755,
            };
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

/// The ustar header checksum must verify; otherwise the stream is not a
/// tar archive at all.
fn verify_checksum(header: &[u8]) -> Result<(), ArchiveError> {
    let stored = octal_field(&header[148..156], "checksum")?;
    let computed: usize = header
        .iter()
        .enumerate()
        .map(|(index, &byte)| {
            if (148..156).contains(&index) {
                b' ' as usize
            } else {
                byte as usize
            }
        })
        .sum();
    if stored != computed {
        return Err(ArchiveError("header checksum mismatch".to_owned()));
    }
    Ok(())
}

/// Parses a NUL/space-padded octal header field.
fn octal_field(raw: &[u8], what: &str) -> Result<usize, ArchiveError> {
    let text: String = raw
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte as char)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    usize::from_str_radix(text, 8)
        .map_err(|_| ArchiveError(format!("malformed octal `{what}` field")))
}

/// The entry name: the pax `path` override when present, else
/// ustar `prefix` + `name`.
fn entry_name(header: &[u8], pax_path: Option<String>) -> Result<String, ArchiveError> {
    if let Some(path) = pax_path {
        return Ok(path);
    }
    let name = string_field(&header[0..100])?;
    let prefix = string_field(&header[345..500])?;
    Ok(if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    })
}

fn string_field(raw: &[u8]) -> Result<String, ArchiveError> {
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    String::from_utf8(raw[..end].to_vec())
        .map_err(|_| ArchiveError("non-UTF-8 entry name".to_owned()))
}

/// Parses pax extended-header records (`<len> <key>=<value>\n`). Returns
/// the `path` override if present. Record keys that could change entry
/// semantics other than `path` are refused; timestamp/comment metadata is
/// ignored.
fn parse_pax_records(data: &[u8]) -> Result<Option<String>, ArchiveError> {
    let mut rest = data;
    let mut path: Option<String> = None;
    while !rest.is_empty() {
        let space = rest
            .iter()
            .position(|&byte| byte == b' ')
            .ok_or_else(|| ArchiveError("malformed pax record: no length".to_owned()))?;
        let length: usize = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|text| text.parse().ok())
            .filter(|&length| length > space && length <= rest.len())
            .ok_or_else(|| ArchiveError("malformed pax record length".to_owned()))?;
        let record = &rest[space + 1..length];
        let record = std::str::from_utf8(record)
            .map_err(|_| ArchiveError("non-UTF-8 pax record".to_owned()))?;
        let record = record
            .strip_suffix('\n')
            .ok_or_else(|| ArchiveError("pax record missing newline".to_owned()))?;
        let (key, value) = record
            .split_once('=')
            .ok_or_else(|| ArchiveError("pax record missing `=`".to_owned()))?;
        match key {
            "path" => path = Some(value.to_owned()),
            // Harmless metadata git/pax emit for committed trees.
            "mtime" | "atime" | "ctime" | "comment" => {}
            other => {
                return Err(ArchiveError(format!(
                    "unsupported pax record key `{other}`"
                )));
            }
        }
        rest = &rest[length..];
    }
    Ok(path)
}

/// Normalizes and validates one entry path: UTF-8 (already guaranteed),
/// relative, no `.`/`..` segments, no empty segments, no backslashes or
/// control characters.
fn normalize_path(name: &str) -> Result<String, ArchiveError> {
    if name.is_empty() {
        return Err(ArchiveError("empty entry path".to_owned()));
    }
    if name.starts_with('/') {
        return Err(ArchiveError(format!("absolute path {name:?}")));
    }
    if name.contains('\\') || name.chars().any(|c| c.is_control()) {
        return Err(ArchiveError(format!(
            "path {name:?} contains forbidden characters"
        )));
    }
    let mut segments = Vec::new();
    for segment in name.split('/') {
        match segment {
            "" => return Err(ArchiveError(format!("empty segment in {name:?}"))),
            "." | ".." => {
                return Err(ArchiveError(format!("traversal segment in {name:?}")));
            }
            _ => segments.push(segment),
        }
    }
    Ok(segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds one tar entry (header + padded data).
    fn entry(name: &str, type_flag: u8, mode: u32, data: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; BLOCK];
        header[..name.len().min(100)].copy_from_slice(&name.as_bytes()[..name.len().min(100)]);
        let mode_text = format!("{mode:07o}\0");
        header[100..108].copy_from_slice(mode_text.as_bytes());
        let size_text = format!("{:011o}\0", data.len());
        header[124..136].copy_from_slice(size_text.as_bytes());
        header[156] = type_flag;
        // ustar magic/version, as git writes them.
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: usize = header
            .iter()
            .enumerate()
            .map(|(index, &byte)| {
                if (148..156).contains(&index) {
                    b' ' as usize
                } else {
                    byte as usize
                }
            })
            .sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        let mut out = header;
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
        out
    }

    fn archive(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out: Vec<u8> = entries.concat();
        out.extend_from_slice(&vec![0u8; 2 * BLOCK]);
        out
    }

    #[test]
    fn accepts_the_git_archive_shape_and_normalizes_files() {
        let pax_comment = b"52 comment=0123456789012345678901234567890123456789\n";
        let bytes = archive(&[
            entry("pax_global_header", b'g', 0o644, pax_comment),
            entry("dir/", b'5', 0o755, b""),
            entry("dir/a.txt", b'0', 0o644, b"alpha"),
            entry("run.sh", b'0', 0o755, b"#!/bin/sh\n"),
        ]);
        let tree = validate_archive(&bytes).unwrap();
        assert_eq!(tree.files.len(), 2);
        assert_eq!(tree.files[0].path, "dir/a.txt");
        assert_eq!(tree.files[0].mode, FileMode::Regular);
        assert_eq!(tree.files[0].content, b"alpha");
        assert_eq!(tree.files[1].path, "run.sh");
        assert_eq!(tree.files[1].mode, FileMode::Executable);
    }

    #[test]
    fn pax_extended_path_override_applies_to_the_next_entry() {
        let long_path = format!("deep/{}/file.txt", "x".repeat(120));
        let record = format!("path={long_path}\n");
        // pax record framing: "<len> <record>" where len counts the whole record.
        let mut length = record.len() + 3;
        loop {
            let framed = format!("{length} {record}");
            if framed.len() == length {
                break;
            }
            length = framed.len();
        }
        let framed = format!("{length} {record}");
        let bytes = archive(&[
            entry("deep/xxx-truncated", b'x', 0o644, framed.as_bytes()),
            entry("ignored-short-name", b'0', 0o644, b"deep content"),
        ]);
        let tree = validate_archive(&bytes).unwrap();
        assert_eq!(tree.files.len(), 1);
        assert_eq!(tree.files[0].path, long_path);
    }

    #[test]
    fn refuses_symlinks_hardlinks_devices_and_unknown_kinds() {
        for (flag, needle) in [
            (b'2', "symlink"),
            (b'1', "hardlink"),
            (b'3', "device"),
            (b'6', "fifo"),
            (b'z', "unknown"),
        ] {
            let bytes = archive(&[entry("weird", flag, 0o644, b"")]);
            let error = validate_archive(&bytes).unwrap_err();
            assert!(error.0.contains(needle), "{flag}: {error}");
        }
    }

    #[test]
    fn refuses_traversal_absolute_duplicate_and_conflicting_paths() {
        for name in ["../escape", "a/../b", "/etc/passwd", "a//b", "./x", "a/./b"] {
            let bytes = archive(&[entry(name, b'0', 0o644, b"")]);
            assert!(validate_archive(&bytes).is_err(), "{name} must refuse");
        }
        let duplicate = archive(&[
            entry("same.txt", b'0', 0o644, b"one"),
            entry("same.txt", b'0', 0o644, b"two"),
        ]);
        assert!(
            validate_archive(&duplicate)
                .unwrap_err()
                .0
                .contains("duplicate")
        );
        let conflict = archive(&[
            entry("node", b'0', 0o644, b"file"),
            entry("node/child.txt", b'0', 0o644, b"under a file"),
        ]);
        assert!(
            validate_archive(&conflict)
                .unwrap_err()
                .0
                .contains("passes through")
        );
    }

    #[test]
    fn refuses_non_canonical_modes_and_truncation() {
        let setuid = archive(&[entry("tool", b'0', 0o4755, b"")]);
        assert!(
            validate_archive(&setuid)
                .unwrap_err()
                .0
                .contains("non-canonical mode")
        );
        let group_writable = archive(&[entry("notes", b'0', 0o664, b"")]);
        assert!(validate_archive(&group_writable).is_err());
        let mut truncated = archive(&[entry("ok.txt", b'0', 0o644, b"fine")]);
        truncated.truncate(BLOCK);
        assert!(validate_archive(&truncated).is_err());
        assert!(validate_archive(&[0u8; 7]).is_err());
    }

    #[test]
    fn canonicalize_normalizes_regular_modes_to_the_publishable_set() {
        // The SALSA-3-06 defect shape: git's default tar.umask=002 emitted
        // 664/775 entries that strict validation refuses. Capture-time
        // canonicalization maps every regular-file variant onto 644/755.
        let bytes = archive(&[
            entry("pax_global_header", b'g', 0o644, b"52 comment=x\n"),
            entry("dir/", b'5', 0o755, b""),
            entry(".agent/workflows/api.md", b'0', 0o664, b"group writable"),
            entry("run.sh", b'0', 0o775, b"#!/bin/sh\n"),
            entry("tool", b'0', 0o4755, b"setuid"),
            entry("plain.txt", b'0', 0o644, b"already canonical"),
        ]);
        assert!(
            validate_archive(&bytes).is_err(),
            "fixture must reproduce the refused defect shape"
        );
        let canonical = canonicalize_modes(&bytes).unwrap();
        let tree = validate_archive(&canonical).expect("canonicalized archive is publishable");
        let modes: Vec<(&str, FileMode)> = tree
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.mode))
            .collect();
        assert_eq!(
            modes,
            vec![
                (".agent/workflows/api.md", FileMode::Regular),
                ("plain.txt", FileMode::Regular),
                ("run.sh", FileMode::Executable),
                ("tool", FileMode::Executable),
            ]
        );
        assert_eq!(tree.files[0].content, b"group writable");
    }

    #[test]
    fn canonicalize_is_identity_on_already_canonical_archives() {
        let bytes = archive(&[
            entry("dir/", b'5', 0o755, b""),
            entry("dir/a.txt", b'0', 0o644, b"alpha"),
            entry("run.sh", b'0', 0o755, b"#!/bin/sh\n"),
        ]);
        assert_eq!(canonicalize_modes(&bytes).unwrap(), bytes);
    }

    #[test]
    fn canonicalize_leaves_special_entries_for_the_validator_to_refuse() {
        // Canonicalization never widens publishability: a symlink entry is
        // passed through untouched and the strict validator refuses it,
        // naming the offending path and numeric mode.
        let bytes = archive(&[
            entry("src/lib.rs", b'0', 0o664, b"pub fn x() {}"),
            entry("loop-link", b'2', 0o777, b""),
        ]);
        let canonical = canonicalize_modes(&bytes).unwrap();
        let error = validate_archive(&canonical).unwrap_err();
        assert!(error.0.contains("symlink"), "{error}");
        assert!(error.0.contains("\"loop-link\""), "names the path: {error}");
        assert!(error.0.contains("mode 777"), "names the mode: {error}");
    }

    #[test]
    fn canonicalize_refuses_malformed_streams() {
        assert!(canonicalize_modes(&[0u8; 7]).is_err());
        let mut truncated = archive(&[entry("ok.txt", b'0', 0o664, b"fine")]);
        truncated.truncate(BLOCK);
        assert!(canonicalize_modes(&truncated).is_err());
        let mut corrupt = archive(&[entry("ok.txt", b'0', 0o664, b"fine")]);
        corrupt[0] ^= 0xff; // breaks the header checksum
        assert!(canonicalize_modes(&corrupt).is_err());
    }

    #[test]
    fn canonical_digest_is_order_insensitive_and_content_sensitive() {
        let a = TreeFile {
            path: "a.txt".to_owned(),
            mode: FileMode::Regular,
            content: b"alpha".to_vec(),
        };
        let b = TreeFile {
            path: "b/run.sh".to_owned(),
            mode: FileMode::Executable,
            content: b"#!/bin/sh\n".to_vec(),
        };
        let forward = canonical_tree_digest(&[a.clone(), b.clone()]);
        let reversed = canonical_tree_digest(&[b.clone(), a.clone()]);
        assert_eq!(forward, reversed);
        assert!(forward.starts_with("sha256:"));

        let mut changed_content = a.clone();
        changed_content.content = b"ALPHA".to_vec();
        assert_ne!(
            forward,
            canonical_tree_digest(&[changed_content, b.clone()])
        );

        let mut changed_mode = a.clone();
        changed_mode.mode = FileMode::Executable;
        assert_ne!(forward, canonical_tree_digest(&[changed_mode, b.clone()]));

        let mut renamed = a;
        renamed.path = "a2.txt".to_owned();
        assert_ne!(forward, canonical_tree_digest(&[renamed, b]));
    }

    /// Length framing prevents concatenation ambiguity: moving a byte
    /// between a path and its neighbor's content changes the digest.
    #[test]
    fn canonical_digest_is_framing_unambiguous() {
        let one = vec![TreeFile {
            path: "ab".to_owned(),
            mode: FileMode::Regular,
            content: b"c".to_vec(),
        }];
        let other = vec![TreeFile {
            path: "a".to_owned(),
            mode: FileMode::Regular,
            content: b"bc".to_vec(),
        }];
        assert_ne!(canonical_tree_digest(&one), canonical_tree_digest(&other));
    }

    #[test]
    fn materialize_writes_files_with_modes() {
        let dir = tempfile::tempdir().unwrap();
        let tree = ValidatedTree {
            files: vec![
                TreeFile {
                    path: "src/lib.rs".to_owned(),
                    mode: FileMode::Regular,
                    content: b"pub fn x() {}".to_vec(),
                },
                TreeFile {
                    path: "run.sh".to_owned(),
                    mode: FileMode::Executable,
                    content: b"#!/bin/sh\n".to_vec(),
                },
            ],
        };
        materialize(&tree, dir.path()).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("src/lib.rs")).unwrap(),
            b"pub fn x() {}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("run.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }
}
