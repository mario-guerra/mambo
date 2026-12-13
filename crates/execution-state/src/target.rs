//! FR1.8 sole-target binding, shared between execution admission
//! (`orchestration`) and publication admission (`gh`). The parse rule is
//! the contract: exactly one `repository@pinned-ref`, split on the FINAL
//! `@`, 40-hex pinned ref. `orchestration::execution::admission` wraps
//! the string error into its typed `AdmissionError`.

/// The sole validated execution target (FR1.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetBinding {
    /// Repository key — the substring before the FINAL `@`. The exact-match
    /// key into the test-command registry.
    pub repository: String,
    /// Pinned base ref: a full 40-hex commit id, as the runner requires.
    pub pinned_ref: String,
}

/// FR1.8 sole-target binding: every entry must parse as
/// `repository@pinned-ref` (split on the FINAL `@`); zero targets, more
/// than one target, duplicate repository keys, or a non-40-hex pinned ref
/// all fail closed. Exactly one validated target emerges, and its
/// repository key is the authoritative test-command registry key.
///
/// # Errors
/// Returns the fail-closed refusal sentence when the binding is not
/// exactly one well-formed target.
pub fn parse_sole_target(target_refs: &[String]) -> Result<TargetBinding, String> {
    let mut parsed = Vec::with_capacity(target_refs.len());
    for entry in target_refs {
        let (repository, pinned_ref) = entry
            .rsplit_once('@')
            .ok_or_else(|| format!("malformed target {entry:?}"))?;
        if repository.is_empty() {
            return Err(format!("target {entry:?} has an empty repository key"));
        }
        if !is_full_commit_id(pinned_ref) {
            return Err(format!(
                "target {entry:?} pinned ref is not a full 40-hex commit id"
            ));
        }
        if parsed
            .iter()
            .any(|existing: &TargetBinding| existing.repository == repository)
        {
            return Err(format!("duplicate repository key {repository:?}"));
        }
        parsed.push(TargetBinding {
            repository: repository.to_owned(),
            pinned_ref: pinned_ref.to_owned(),
        });
    }
    match parsed.len() {
        0 => Err("no execution target".to_owned()),
        1 => Ok(parsed.remove(0)),
        count => Err(format!(
            "exactly one execution target is admitted, got {count}"
        )),
    }
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
