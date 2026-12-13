//! Durable execution operation state and atomic idempotency claims
//! (SALSA-2-11, E-SALSA-2-11-04/05).
//!
//! The implementation lives in the `execution-state` crate so the
//! publication pipeline (`gh`) and the delivery layer can read execution
//! state without depending on `orchestration`; this module re-exports it
//! at the historical path every in-crate caller and test uses.

pub use execution_state::{
    ClaimError, ClaimResult, CompletedOperation, CompletionDisposition, DispatchState,
    ExecutionStateError, ExecutionStateRepo, FinalOperation, OperationOutput, PendingClaim,
};
