//! SALSA-2-13: GitHub App identity, draft PR publication, and the
//! evidence-envelope PR comment.
//!
//! This crate owns the factory's complete GitHub surface:
//!
//! * [`config`] — fail-closed loading of `config/github-app.v1.toml` and
//!   the out-of-repository App private key.
//! * [`api`] — the trait-shaped GitHub REST boundary: short-lived
//!   downscoped installation-token minting (RS256 App JWT), revocation,
//!   and the minimal read/mutation surface publication needs. Tokens are
//!   memory-only [`api::SecretToken`]s; every error is token-redacted.
//! * [`persistence`] — insert-only repositories over the immutable
//!   credential audit schema (`migrations/0001_credential_audit.sql`),
//!   publication records, and operator dispositions.
//! * [`credentials`] — the mint/finalize lifecycle: the audit row persists
//!   before any token is used; revocation failures become typed
//!   `github-credential-revocation-failure: ` exceptions on the audit row
//!   (never evidence-chain entries — ticket N10).
//! * [`archive`] — strict validation of the CAS result-tree archive and
//!   the canonical tree-content digest (adoption equality).
//! * [`gitwork`] — local git assembly: fetch the pinned base, commit the
//!   validated tree with the config-pinned bot identity, push the
//!   publication branch; token delivery via a process-private environment
//!   variable and per-invocation credential helper only.
//! * [`program_publication`] — MAMBO-3-48 Gate D publication: the ratified
//!   program's ticket files into `docs/tickets/<program-id>/` of the local
//!   target, digest-checked, factory-authored, and crash-convergent.
//! * [`publish`] — the fail-closed publication pipeline: durable-fact
//!   admission, branch/PR/comment create-or-adopt idempotency, the
//!   durable publication record, and guaranteed credential finalization.
//! * [`check`] — the pure `credentials` consistency section consumed by
//!   `mambo check consistency`.
//! * [`scan`] — fail-closed secret (gitleaks) and dependency-advisory
//!   (cargo-deny) guards at publication admission (SALSA-3-02).

pub mod admission;
pub mod api;
pub mod archive;
pub mod check;
pub mod config;
pub mod credentials;
pub mod gitwork;
pub mod persistence;
pub mod program_publication;
pub mod publish;
pub mod scan;

#[cfg(test)]
pub(crate) mod test_support;
