/**
 * C1 evidence module public surface (MAMBO-57569-04).
 */

export {
  EVIDENCE_REASON_ERROR_CODES,
  EVIDENCE_VALIDATION_REASONS,
  EvidenceValidationError,
  isEvidenceValidationError,
} from "./errors";
export type { EvidenceValidationReason } from "./errors";
export {
  InMemoryEvidenceStore,
  createInMemoryEvidenceStore,
} from "./store";
export type {
  EvidenceProofReader,
  EvidenceSessionReader,
  EvidenceStoreDependencies,
} from "./store";
export {
  InMemoryTransmissionProofRegistry,
} from "./transmission-proof";
export type {
  TransmissionProof,
  TransmissionProofReader,
} from "./transmission-proof";
