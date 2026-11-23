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
}
