//! `tickets.v1` decomposition member selection (SALSA-2-11 N7a).
//!
//! The architect-ratified convention: the decomposition is `text/markdown`
//! whose member boundary is a line matching `^# <PARENT>-<SUFFIX>: ` where
//! `<PARENT>` is the parent ticket identifier carried in the planning
//! request and `<SUFFIX>` is `[A-Za-z0-9]+`. The document preamble heading
//! (`# <PARENT>: …`, no suffix) is not a member. Member canonical bytes run
//! from the first byte of its boundary line to the byte before the next
//! boundary line, or to EOF for the last member (trailing shared sections
//! are deterministically part of the last member). `ticket_index` is the
//! zero-based position in boundary-line order; `ticket_digest` is the
//! SHA-256 of the member's exact canonical bytes.
//!
//! Fail closed at admission on: zero members, duplicate member IDs,
//! out-of-range index, or a preamble heading that does not name `<PARENT>`.

/// One selected decomposition member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketMember {
    /// Full member identifier, e.g. `SALSA-2-11-A`.
    pub id: String,
    /// Zero-based position in boundary-line order.
    pub index: usize,
    /// Exact canonical member bytes.
    pub bytes: Vec<u8>,
    /// `sha256:<64 lowercase hex>` of the exact canonical member bytes.
    pub digest: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TicketsError {
    /// The decomposition is not valid UTF-8 (the tickets skill mandates
    /// Markdown text; anything else fails closed).
    NotUtf8,
    /// The preamble heading does not name the parent ticket.
    PreambleMismatch { expected: String },
    /// The decomposition declares no members.
    NoMembers,
    /// Two members carry the same identifier.
    DuplicateMemberId { id: String },
    /// The requested index is outside the member list.
    IndexOutOfRange { index: usize, members: usize },
}

impl std::fmt::Display for TicketsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotUtf8 => write!(formatter, "decomposition is not valid UTF-8"),
            Self::PreambleMismatch { expected } => write!(
                formatter,
                "decomposition preamble heading does not name parent ticket {expected}"
            ),
            Self::NoMembers => write!(formatter, "decomposition declares zero members"),
            Self::DuplicateMemberId { id } => {
                write!(formatter, "duplicate decomposition member id: {id}")
            }
            Self::IndexOutOfRange { index, members } => write!(
                formatter,
                "ticket_index {index} is out of range for {members} member(s)"
            ),
        }
    }
}

impl std::error::Error for TicketsError {}

/// Derives the parent ticket identifier from the decomposition preamble:
/// the first heading line of the form `# <PARENT>: …` names the parent
/// (SALSA-3-24; the preamble heading is the N7a authority for the parent
/// id). The derived id is validated by any subsequent [`select_member`] /
/// [`members`] call, which fails closed when boundaries do not extend it.
pub fn preamble_parent_id(decomposition: &[u8]) -> Result<String, TicketsError> {
    let text = std::str::from_utf8(decomposition).map_err(|_| TicketsError::NotUtf8)?;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("# ")
            && let Some((candidate, _)) = rest.split_once(": ")
            && !candidate.is_empty()
            && !candidate.chars().any(char::is_whitespace)
        {
            return Ok(candidate.to_owned());
        }
    }
    Err(TicketsError::PreambleMismatch {
        expected: "<any parent heading>".to_owned(),
    })
}

/// Parses every member of the decomposition in boundary-line order,
/// failing closed per N7a exactly as [`select_member`] does.
pub fn members(parent_id: &str, decomposition: &[u8]) -> Result<Vec<TicketMember>, TicketsError> {
    let mut parsed = Vec::new();
    let mut index = 0;
    loop {
        match select_member(parent_id, decomposition, index) {
            Ok(member) => parsed.push(member),
            Err(TicketsError::IndexOutOfRange { .. }) => return Ok(parsed),
            Err(error) => return Err(error),
        }
        index += 1;
    }
}

/// A fail-closed gate declaration violation (SALSA-3-24 §6 grammar).
#[derive(Debug, PartialEq, Eq)]
pub enum GateError {
    /// The member bytes are not valid UTF-8.
    NotUtf8,
    /// More than one gate declaration appears in one member section.
    Duplicate { first: String, second: String },
    /// A line declares a gate but violates the exact grammar (empty or
    /// whitespace-bearing identifier, trailing content, malformed
    /// delimiter, wrong case, or leading whitespace).
    Malformed { line: String },
}

impl std::fmt::Display for GateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotUtf8 => write!(formatter, "member bytes are not valid UTF-8"),
            Self::Duplicate { first, second } => write!(
                formatter,
                "duplicate gate declarations in one member: {first:?} then {second:?}"
            ),
            Self::Malformed { line } => write!(
                formatter,
                "malformed gate declaration {line:?}: the grammar is exactly \
                 `Gate: <non-empty gate identifier>` on a dedicated line"
            ),
        }
    }
}

impl std::error::Error for GateError {}

/// The exact recognized gate declaration prefix (ticket §6 Amendment:
/// single dedicated line, fail-closed).
const GATE_PREFIX: &str = "Gate: ";

/// Parses the optional gate declaration from one member's exact canonical
/// bytes (the digest-bound section selected by [`select_member`]) — the
/// normative SALSA-3-24 gate grammar seam.
///
/// Grammar: exactly one line `Gate: <identifier>` at column 0, where the
/// identifier is one or more non-whitespace characters and nothing
/// follows it. Fail-closed rules: absent → `Ok(None)`; duplicate
/// declarations, empty/whitespace identifiers, trailing content, and any
/// line whose first token case-insensitively equals `gate:` but does not
/// match the exact grammar are explicit syntax errors — never silently
/// ungated.
pub fn member_gate(member_bytes: &[u8]) -> Result<Option<String>, GateError> {
    let text = std::str::from_utf8(member_bytes).map_err(|_| GateError::NotUtf8)?;
    let mut declared: Option<String> = None;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(identifier) = line.strip_prefix(GATE_PREFIX) {
            if identifier.is_empty() || identifier.chars().any(char::is_whitespace) {
                return Err(GateError::Malformed {
                    line: line.to_owned(),
                });
            }
            if let Some(first) = declared {
                return Err(GateError::Duplicate {
                    first,
                    second: identifier.to_owned(),
                });
            }
            declared = Some(identifier.to_owned());
        } else if line
            .trim_start()
            .get(..5)
            .is_some_and(|token| token.eq_ignore_ascii_case("gate:"))
        {
            // A near-miss declaration (wrong case, missing/extra space,
            // leading whitespace) is a syntax error, not ungated content.
            return Err(GateError::Malformed {
                line: line.to_owned(),
            });
        }
    }
    Ok(declared)
}

/// Parses the decomposition and selects exactly one member by zero-based
/// `ticket_index`, failing closed per N7a.
pub fn select_member(
    parent_id: &str,
    decomposition: &[u8],
    ticket_index: usize,
) -> Result<TicketMember, TicketsError> {
    let text = std::str::from_utf8(decomposition).map_err(|_| TicketsError::NotUtf8)?;

    // Byte offsets of every line start, preserving exact bytes.
    let mut boundaries: Vec<(usize, String)> = Vec::new();
    let mut preamble_names_parent = false;
    let preamble_prefix = format!("# {parent_id}: ");
    let member_prefix = format!("# {parent_id}-");
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.strip_suffix('\n').unwrap_or(line);
        let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
        if trimmed.starts_with(&preamble_prefix) {
            preamble_names_parent = true;
        }
        if let Some(rest) = trimmed.strip_prefix(&member_prefix) {
            // `<SUFFIX>: ` — suffix is one or more ASCII alphanumerics
            // followed immediately by `: `.
            if let Some(colon) = rest.find(": ") {
                let suffix = &rest[..colon];
                if !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                    boundaries.push((offset, format!("{parent_id}-{suffix}")));
                }
            }
        }
        offset += line.len();
    }

    if !preamble_names_parent {
        return Err(TicketsError::PreambleMismatch {
            expected: parent_id.to_owned(),
        });
    }
    if boundaries.is_empty() {
        return Err(TicketsError::NoMembers);
    }
    let mut seen = std::collections::HashSet::new();
    for (_, id) in &boundaries {
        if !seen.insert(id.clone()) {
            return Err(TicketsError::DuplicateMemberId { id: id.clone() });
        }
    }
    if ticket_index >= boundaries.len() {
        return Err(TicketsError::IndexOutOfRange {
            index: ticket_index,
            members: boundaries.len(),
        });
    }

    let start = boundaries[ticket_index].0;
    let end = boundaries
        .get(ticket_index + 1)
        .map_or(decomposition.len(), |(next, _)| *next);
    let bytes = decomposition[start..end].to_vec();
    let digest = artifact_store::digest(&bytes);
    Ok(TicketMember {
        id: boundaries[ticket_index].1.clone(),
        index: ticket_index,
        bytes,
        digest,
    })
}

#[cfg(test)]
mod tests {
    use super::{TicketsError, select_member};

    const DOC: &str = "# SALSA-2-11: Execution workflow\n\npreamble text\n\n\
                       # SALSA-2-11-A: Persistence\nbody A\n\
                       # SALSA-2-11-B: Admission\nbody B\n\n## Shared appendix\ntail\n";

    #[test]
    fn selects_members_by_zero_based_boundary_order() {
        let first = select_member("SALSA-2-11", DOC.as_bytes(), 0).unwrap();
        assert_eq!(first.id, "SALSA-2-11-A");
        assert_eq!(
            String::from_utf8(first.bytes).unwrap(),
            "# SALSA-2-11-A: Persistence\nbody A\n"
        );
        let last = select_member("SALSA-2-11", DOC.as_bytes(), 1).unwrap();
        assert_eq!(last.id, "SALSA-2-11-B");
        // Trailing shared sections are part of the last member.
        assert!(
            String::from_utf8(last.bytes.clone())
                .unwrap()
                .ends_with("## Shared appendix\ntail\n")
        );
        assert!(last.digest.starts_with("sha256:"));
        assert_eq!(last.digest.len(), 7 + 64);
    }

    #[test]
    fn digest_is_sha256_of_exact_member_bytes() {
        let member = select_member("SALSA-2-11", DOC.as_bytes(), 0).unwrap();
        assert_eq!(member.digest, artifact_store::digest(&member.bytes));
    }

    #[test]
    fn preamble_heading_is_not_a_member_and_must_name_parent() {
        let err = select_member("SALSA-2-99", DOC.as_bytes(), 0).unwrap_err();
        assert_eq!(
            err,
            TicketsError::PreambleMismatch {
                expected: "SALSA-2-99".to_owned()
            }
        );
    }

    #[test]
    fn fails_closed_on_zero_members() {
        let doc = "# SALSA-2-11: only a preamble\nno members here\n";
        assert_eq!(
            select_member("SALSA-2-11", doc.as_bytes(), 0),
            Err(TicketsError::NoMembers)
        );
    }

    #[test]
    fn fails_closed_on_duplicate_member_ids() {
        let doc = "# SALSA-2-11: parent\n# SALSA-2-11-A: one\n# SALSA-2-11-A: twice\n";
        assert_eq!(
            select_member("SALSA-2-11", doc.as_bytes(), 0),
            Err(TicketsError::DuplicateMemberId {
                id: "SALSA-2-11-A".to_owned()
            })
        );
    }

    #[test]
    fn fails_closed_on_out_of_range_index() {
        assert_eq!(
            select_member("SALSA-2-11", DOC.as_bytes(), 2),
            Err(TicketsError::IndexOutOfRange {
                index: 2,
                members: 2
            })
        );
    }

    #[test]
    fn non_alphanumeric_suffixes_are_not_boundaries() {
        let doc = "# SALSA-2-11: parent\n# SALSA-2-11-A.1: bad suffix\n# SALSA-2-11-B: good\n";
        let member = select_member("SALSA-2-11", doc.as_bytes(), 0).unwrap();
        assert_eq!(member.id, "SALSA-2-11-B");
    }

    // ----- SALSA-3-24: preamble parent derivation, member enumeration -----

    #[test]
    fn preamble_parent_id_derives_from_first_heading() {
        assert_eq!(
            super::preamble_parent_id(DOC.as_bytes()).unwrap(),
            "SALSA-2-11"
        );
    }

    #[test]
    fn preamble_parent_id_fails_closed_without_a_heading() {
        assert!(super::preamble_parent_id(b"no heading here\n").is_err());
        assert!(super::preamble_parent_id(&[0xFF, 0xFE]).is_err());
    }

    #[test]
    fn members_enumerates_every_member_in_boundary_order() {
        let members = super::members("SALSA-2-11", DOC.as_bytes()).unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].id, "SALSA-2-11-A");
        assert_eq!(members[1].id, "SALSA-2-11-B");
        assert_eq!(
            members[1],
            select_member("SALSA-2-11", DOC.as_bytes(), 1).unwrap()
        );
    }

    #[test]
    fn members_fails_closed_exactly_like_select_member() {
        assert_eq!(
            super::members("SALSA-2-99", DOC.as_bytes()),
            Err(TicketsError::PreambleMismatch {
                expected: "SALSA-2-99".to_owned()
            })
        );
    }

    // ----- SALSA-3-24 §6: fail-closed gate declaration grammar -----

    use super::{GateError, member_gate};

    #[test]
    fn absent_gate_declaration_is_ungated() {
        assert_eq!(member_gate(b"# SALSA-X-A: t\nbody\n"), Ok(None));
    }

    #[test]
    fn declared_gate_is_parsed_verbatim() {
        assert_eq!(
            member_gate(b"# SALSA-X-A: t\nGate: quality-gate\nbody\n"),
            Ok(Some("quality-gate".to_owned()))
        );
    }

    #[test]
    fn crlf_lines_parse_identically() {
        assert_eq!(
            member_gate(b"# SALSA-X-A: t\r\nGate: g1\r\n"),
            Ok(Some("g1".to_owned()))
        );
    }

    #[test]
    fn duplicate_gate_declarations_fail_closed() {
        assert_eq!(
            member_gate(b"Gate: one\nbody\nGate: two\n"),
            Err(GateError::Duplicate {
                first: "one".to_owned(),
                second: "two".to_owned()
            })
        );
    }

    #[test]
    fn empty_and_whitespace_identifiers_fail_closed() {
        for line in ["Gate: \n", "Gate:  padded\n", "Gate: two words\n"] {
            assert!(
                matches!(
                    member_gate(line.as_bytes()),
                    Err(GateError::Malformed { .. })
                ),
                "expected malformed: {line:?}"
            );
        }
    }

    #[test]
    fn malformed_delimiters_fail_closed_rather_than_ungated() {
        for line in [
            "gate: x\n",
            "Gate:x\n",
            "  Gate: x\n",
            "GATE: x\n",
            "Gate:\n",
        ] {
            assert!(
                matches!(
                    member_gate(line.as_bytes()),
                    Err(GateError::Malformed { .. })
                ),
                "expected malformed: {line:?}"
            );
        }
    }

    #[test]
    fn unrelated_colon_words_are_not_declarations() {
        assert_eq!(
            member_gate(b"delegate: everything\nNavigate: ok\n"),
            Ok(None)
        );
        assert_eq!(member_gate(b"the Gate: midline mention\n"), Ok(None));
    }

    #[test]
    fn gate_errors_are_not_utf8_tolerant() {
        assert_eq!(member_gate(&[0xFF, 0xFE]), Err(GateError::NotUtf8));
    }
}
