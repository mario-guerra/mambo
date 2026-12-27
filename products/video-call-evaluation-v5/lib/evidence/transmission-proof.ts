/**
 * Relay transmission-proof reference for visual observations (C1).
 *
 * A `transmitted_visual_observation` is only valid when it cites proof that an
 * authorized frame was actually transmitted for the same session. The proof
 * record and reader below are the C1-owned in-memory seam that the relay
 * producer registers and `EvidenceStore` reads; they carry no media bytes.
 */

import {
  SOURCE_KINDS,
  type AuthorizationGeneration,
  type IsoTimestamp,
  type SessionId,
  type SourceKind,
} from "../contracts";

/** Redacted record that one authorized visual frame was transmitted. */
export interface TransmissionProof {
  transmissionProofId: string;
  sessionId: SessionId;
  sourceKind: SourceKind;
  authorizationGeneration: AuthorizationGeneration;
  /** True only after the relay actually transmitted the frame. */
  transmitted: boolean;
  transmittedAtServer: IsoTimestamp;
}

/** Read-only proof lookup consumed by the evidence store. */
export interface TransmissionProofReader {
  readTransmissionProof(transmissionProofId: string): TransmissionProof | null;
}

/** Boring in-memory proof registry; stores frozen copies, never media. */
export class InMemoryTransmissionProofRegistry implements TransmissionProofReader {
  readonly #proofs = new Map<string, TransmissionProof>();

  register(proof: TransmissionProof): void {
    if (
      typeof proof !== "object" ||
      proof === null ||
      typeof proof.transmissionProofId !== "string" ||
      proof.transmissionProofId.trim().length === 0
    ) {
      throw new TypeError(
        "transmission proof requires a non-empty transmissionProofId",
      );
    }
    if (typeof proof.sessionId !== "string" || proof.sessionId.trim() === "") {
      throw new TypeError("transmission proof requires a sessionId");
    }
    if (!(SOURCE_KINDS as readonly string[]).includes(proof.sourceKind)) {
      throw new TypeError("transmission proof requires a supported sourceKind");
    }
    if (
      typeof proof.authorizationGeneration !== "number" ||
      !Number.isInteger(proof.authorizationGeneration) ||
      proof.authorizationGeneration < 0
    ) {
      throw new TypeError(
        "transmission proof requires a non-negative integer authorizationGeneration",
      );
    }
    if (typeof proof.transmitted !== "boolean") {
      throw new TypeError("transmission proof requires a boolean transmitted");
    }
    if (!Number.isFinite(Date.parse(proof.transmittedAtServer))) {
      throw new TypeError(
        "transmission proof requires an ISO transmittedAtServer timestamp",
      );
    }
    this.#proofs.set(proof.transmissionProofId, Object.freeze({ ...proof }));
  }

  readTransmissionProof(transmissionProofId: string): TransmissionProof | null {
    return this.#proofs.get(transmissionProofId) ?? null;
  }
}
