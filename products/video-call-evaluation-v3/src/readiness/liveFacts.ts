import type { DeployedProviderConfig, ProviderAttestation, ProviderContractManifest, RevocationLookup } from "./types";
import type { VerificationKeyDirectory } from "./signature";

/**
 * Everything the gate needs about the live deployment besides the
 * presented attestation itself: the deployment's own binding/privacy
 * configuration, the set of provider-contract versions it supports, the
 * recognized verification-key directory, and the revocation authority.
 * Grouped together so "no committed live provider deployment authority
 * exists" (see `docs/mambo-69249-02-verified-facts.md`) is expressed as
 * one absent value, distinct from an absent *attestation* being
 * presented against an otherwise-configured deployment.
 */
export type LiveProviderFacts = {
  deployedConfig: DeployedProviderConfig;
  contractManifest: ProviderContractManifest;
  keyDirectory: VerificationKeyDirectory;
  revocationLookup: RevocationLookup;
};

/**
 * The runtime source of live provider facts. No committed repository
 * authority establishes a supported live provider deployment (operator
 * signing keys, a deployed organization/project/model binding, a
 * provider-contract manifest, and a revocation service are all
 * explicitly out of scope for this member — see
 * `docs/mambo-69249-02-verified-facts.md` and
 * `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-02.md`
 * §6 "Live seams"), so this function always returns `null` in
 * production. The pure verification function maps a `null` result to
 * the fail-closed `live_provider_facts_absent` reason. Only a direct
 * test-only call site may substitute a simulated `LiveProviderFacts`
 * value: no request input, query parameter, header, cookie, or
 * production fixture selector may ever reach this seam.
 */
export function loadLiveProviderFacts(): LiveProviderFacts | null {
  return null;
}

/**
 * The runtime source of a presented provider attestation. This member
 * ships no attestation-ingestion endpoint (issuance/deployment is a
 * later, operator-held concern per MAMBO-69249-02 §4 "Out of scope"), so
 * this always returns `null` in production, mapped to the fail-closed
 * `missing_attestation` reason. Only a direct test-only call site may
 * substitute a simulated `ProviderAttestation` value.
 */
export function loadRuntimeAttestation(): ProviderAttestation | null {
  return null;
}
