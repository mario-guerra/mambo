//! The pure `credentials` consistency section (SALSA-2-13 FR/N10/N10a):
//! classifies every credential audit row into exactly one of four states,
//! verifies publication records against their execution facts, and treats
//! structural surprises as integrity findings. All IO lives in the caller
//! (`salsa-cli`); this module sees plain data only.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::credentials::TOKEN_EXPIRY_GRACE_SECONDS;
use crate::persistence::{
    CredentialAuditRow, CredentialDispositionRow, PublicationRecord, REVOCATION_EXCEPTION_PREFIX,
};

/// The execution-side facts gathered for one publication record.
#[derive(Debug)]
pub struct PublicationObservation {
    pub record: PublicationRecord,
    /// The request's `request:result-tree:v1` claim digest, if present.
    pub claimed_digest: Option<String>,
    /// Whether a terminal declared-v2 `execute` envelope exists for the
    /// request.
    pub terminal_envelope_present: bool,
}

/// The `credentials` section of `salsa check consistency`.
#[derive(Debug, Serialize)]
pub struct CredentialsReport {
    pub mints_checked: usize,
    pub publications_checked: usize,
    /// Findings that fail the check (unresolved defects, integrity
    /// violations, publication/claim divergence).
    pub issues: Vec<String>,
    /// Non-failing observations: in-flight mints, dispositioned defects,
    /// and the empty-ledger config note.
    pub informational: Vec<String>,
}

impl CredentialsReport {
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

/// Builds the credentials section. `config_error` carries the loader
/// failure when `config/github-app.v1.toml` is unusable: that is clean
/// exactly while the credential ledger has zero mints (nothing was ever
/// published) and an issue the moment audited credential history exists.
pub fn credentials_report(
    now: DateTime<Utc>,
    config_error: Option<&str>,
    audits: &[CredentialAuditRow],
    dispositions: &[CredentialDispositionRow],
    publications: &[PublicationObservation],
) -> CredentialsReport {
    let mut issues = Vec::new();
    let mut informational = Vec::new();

    match config_error {
        Some(error) if audits.is_empty() => informational.push(format!(
            "github-app config is not loadable and no credentials were ever minted: {error}"
        )),
        Some(error) => issues.push(format!(
            "github-app config is not loadable but {} credential mint(s) are on record: {error}",
            audits.len()
        )),
        None => {}
    }

    // Disposition integrity: at most one per mint, each referencing a
    // known mint. (The schema enforces both; a violation observed here is
    // an integrity finding, not a crash.)
    let mut disposition_by_mint: BTreeMap<Uuid, &CredentialDispositionRow> = BTreeMap::new();
    let known_mints: BTreeSet<Uuid> = audits.iter().map(|row| row.mint_id).collect();
    for disposition in dispositions {
        if disposition_by_mint
            .insert(disposition.mint_id, disposition)
            .is_some()
        {
            issues.push(format!(
                "integrity: multiple dispositions recorded for mint {}",
                disposition.mint_id
            ));
        }
        if !known_mints.contains(&disposition.mint_id) {
            issues.push(format!(
                "integrity: disposition references unknown mint {}",
                disposition.mint_id
            ));
        }
    }

    // Every mint row lands in exactly one of four states.
    let mut seen = BTreeSet::new();
    let grace = Duration::seconds(TOKEN_EXPIRY_GRACE_SECONDS);
    for row in audits {
        if !seen.insert(row.mint_id) {
            issues.push(format!(
                "integrity: duplicate audit row for mint {}",
                row.mint_id
            ));
            continue;
        }
        let disposition = disposition_by_mint.get(&row.mint_id);
        match (&row.revoked_at, &row.revocation_exception) {
            (Some(_), Some(_)) => issues.push(format!(
                "integrity: mint {} records both a revocation and an exception",
                row.mint_id
            )),
            // State 1: cleanly revoked.
            (Some(_), None) => {
                if let Some(disposition) = disposition {
                    informational.push(format!(
                        "mint {} is cleanly revoked yet carries a disposition by {}",
                        row.mint_id, disposition.resolved_by
                    ));
                }
            }
            // State 2: revocation-failure exception.
            (None, Some(exception)) => {
                if !exception.starts_with(REVOCATION_EXCEPTION_PREFIX) {
                    issues.push(format!(
                        "integrity: mint {} exception lacks the typed prefix",
                        row.mint_id
                    ));
                } else if let Some(disposition) = disposition {
                    informational.push(format!(
                        "mint {} revocation failure dispositioned by {}: {}",
                        row.mint_id,
                        disposition.resolved_by,
                        disposition.note.trim()
                    ));
                } else {
                    issues.push(format!(
                        "credential defect: mint {} (request {}) recorded {exception:?} and awaits \
                         an operator disposition (`salsa gh resolve-credential`)",
                        row.mint_id, row.request_id
                    ));
                }
            }
            // States 3 and 4: no outcome row yet.
            (None, None) => {
                if now <= row.expires_at + grace {
                    informational.push(format!(
                        "mint {} is in flight (token expires {})",
                        row.mint_id,
                        row.expires_at.to_rfc3339()
                    ));
                } else if let Some(disposition) = disposition {
                    informational.push(format!(
                        "mint {} expired without a recorded revocation; dispositioned by {}: {}",
                        row.mint_id,
                        disposition.resolved_by,
                        disposition.note.trim()
                    ));
                } else {
                    issues.push(format!(
                        "credential defect: mint {} (request {}) expired {} with no recorded \
                         revocation outcome and awaits an operator disposition",
                        row.mint_id,
                        row.request_id,
                        row.expires_at.to_rfc3339()
                    ));
                }
            }
        }
    }

    // Publication records must agree with the execution facts they claim
    // to publish.
    for observation in publications {
        let record = &observation.record;
        match &observation.claimed_digest {
            None => issues.push(format!(
                "publication {} has no request:result-tree:v1 claim for request {}",
                record.request_id, record.request_id
            )),
            Some(claimed) if *claimed != record.result_tree_digest => issues.push(format!(
                "publication {} digest {} diverges from the execution claim {}",
                record.request_id, record.result_tree_digest, claimed
            )),
            Some(_) => {}
        }
        if !observation.terminal_envelope_present {
            issues.push(format!(
                "publication {} has no terminal execute evidence envelope",
                record.request_id
            ));
        }
    }

    CredentialsReport {
        mints_checked: audits.len(),
        publications_checked: publications.len(),
        issues,
        informational,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mint(id: u128, minted_offset: i64, expires_offset: i64) -> CredentialAuditRow {
        CredentialAuditRow {
            mint_id: Uuid::from_u128(id),
            request_id: Uuid::from_u128(id + 1000),
            installation_id: 42,
            repository: "mario-guerra/salsa".to_owned(),
            permissions: crate::credentials::MINT_PERMISSIONS_JSON.to_owned(),
            minted_at: Utc::now() + Duration::seconds(minted_offset),
            expires_at: Utc::now() + Duration::seconds(expires_offset),
            revoked_at: None,
            revocation_exception: None,
        }
    }

    fn disposition(id: u128) -> CredentialDispositionRow {
        CredentialDispositionRow {
            mint_id: Uuid::from_u128(id),
            resolved_by: "operator/mario-guerra".to_owned(),
            note: "rotated the installation; token confirmed dead".to_owned(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn classifies_each_mint_into_exactly_one_state() {
        let now = Utc::now();
        let mut revoked = mint(1, -600, 3000);
        revoked.revoked_at = Some(now);
        let mut failed = mint(2, -600, 3000);
        failed.revocation_exception = Some(format!("{REVOCATION_EXCEPTION_PREFIX}transport: x"));
        let in_flight = mint(3, -60, 3540);
        let expired = mint(4, -7200, -3600);
        let report =
            credentials_report(now, None, &[revoked, failed, in_flight, expired], &[], &[]);
        assert_eq!(report.mints_checked, 4);
        assert_eq!(report.issues.len(), 2, "{:?}", report.issues);
        assert!(report.issues[0].contains("awaits an operator disposition"));
        assert!(report.issues[1].contains("expired"));
        assert!(
            report
                .informational
                .iter()
                .any(|note| note.contains("in flight"))
        );
        assert!(!report.is_clean());
    }

    #[test]
    fn expiry_grace_bounds_the_in_flight_state() {
        let now = Utc::now();
        let just_inside = mint(5, -600, -TOKEN_EXPIRY_GRACE_SECONDS + 30);
        let just_outside = mint(6, -600, -TOKEN_EXPIRY_GRACE_SECONDS - 30);
        let report = credentials_report(now, None, &[just_inside, just_outside], &[], &[]);
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains(&Uuid::from_u128(6).to_string()));
    }

    #[test]
    fn dispositioned_defects_inform_but_do_not_fail() {
        let mut failed = mint(7, -600, 3000);
        failed.revocation_exception = Some(format!(
            "{REVOCATION_EXCEPTION_PREFIX}platform-rejection: HTTP 502"
        ));
        let expired = mint(8, -7200, -3600);
        let report = credentials_report(
            Utc::now(),
            None,
            &[failed, expired],
            &[disposition(7), disposition(8)],
            &[],
        );
        assert!(report.is_clean(), "{:?}", report.issues);
        assert_eq!(report.informational.len(), 2);
    }

    #[test]
    fn integrity_findings_for_duplicates_bad_prefix_and_unknown_mints() {
        let mut bad_prefix = mint(9, -600, 3000);
        bad_prefix.revocation_exception = Some("untyped failure".to_owned());
        let duplicate = mint(9, -600, 3000);
        let report = credentials_report(
            Utc::now(),
            None,
            &[bad_prefix, duplicate],
            &[disposition(777)],
            &[],
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("typed prefix"))
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("duplicate audit row"))
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("unknown mint"))
        );
    }

    #[test]
    fn unloadable_config_is_clean_only_with_an_empty_ledger() {
        let clean = credentials_report(Utc::now(), Some("missing file"), &[], &[], &[]);
        assert!(clean.is_clean());
        assert!(clean.informational[0].contains("no credentials were ever minted"));

        let mut revoked = mint(10, -600, 3000);
        revoked.revoked_at = Some(Utc::now());
        let dirty = credentials_report(Utc::now(), Some("missing file"), &[revoked], &[], &[]);
        assert!(!dirty.is_clean());
    }

    #[test]
    fn publication_records_must_match_the_execution_claim_and_envelope() {
        fn record(id: u128, digest: &str) -> PublicationRecord {
            PublicationRecord {
                request_id: Uuid::from_u128(id),
                result_tree_digest: digest.to_owned(),
                branch: format!("salsa/{}", Uuid::from_u128(id)),
                head_sha: "a".repeat(40),
                target: crate::persistence::PublicationTarget::Github,
                pr_number: Some(7),
                pr_url: Some("https://github.com/mario-guerra/salsa/pull/7".to_owned()),
                comment_id: Some(9),
                created_at: Utc::now(),
            }
        }
        let digest = format!("sha256:{}", "1".repeat(64));
        let other = format!("sha256:{}", "2".repeat(64));
        let observations = vec![
            PublicationObservation {
                record: record(20, &digest),
                claimed_digest: Some(digest.clone()),
                terminal_envelope_present: true,
            },
            PublicationObservation {
                record: record(21, &digest),
                claimed_digest: Some(other),
                terminal_envelope_present: true,
            },
            PublicationObservation {
                record: record(22, &digest),
                claimed_digest: None,
                terminal_envelope_present: false,
            },
        ];
        let report = credentials_report(Utc::now(), None, &[], &[], &observations);
        assert_eq!(report.publications_checked, 3);
        assert_eq!(report.issues.len(), 3, "{:?}", report.issues);
        assert!(report.issues[0].contains("diverges"));
        assert!(report.issues[1].contains("no request:result-tree:v1 claim"));
        assert!(report.issues[2].contains("no terminal execute evidence envelope"));
    }
}
