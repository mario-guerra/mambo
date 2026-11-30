//! Strict result-tree archive validation and canonical tree digest.
//!
//! The implementation lives in `stage_runner::archive` (SALSA-3-14) so the
//! result-tree capture seam and this publish-admission path run the SAME
//! validator: capture refuses an unpublishable tree before convergence,
//! and publication keeps validating independently as the fail-closed
//! backstop. This module re-exports it verbatim; every existing
//! `gh::archive::…` path and all acceptance semantics are unchanged.

pub use stage_runner::archive::*;
