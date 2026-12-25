# Provider facts record — MAMBO-4752-02 (C1)

Record id: `provider-facts.v1/openai_realtime/2026-12-25`
Schema version: `provider-facts.v1`
Access date: `2026-12-25`
Machine registry: `lib/provider-facts/index.ts`

## 1. Record scope and access date

This document is the human-auditable companion to the committed
`ProviderFactRecord` exported by `lib/provider-facts/index.ts`. It records the
one selected provider, model and server-owned transport together with source
links, access dates, per-claim `factId` and status, tariff rows, disabled
capabilities and escalation conditions.

The record is dated `2026-12-25` (`FACT_ACCESS_DATE`). Every claim was checked
against primary-source retrieval on that access date. Outbound source
retrieval from the build sandbox was denied by the sandbox network policy, so
no primary-source page content was read; every claim is therefore recorded
`unverifiable` and every capability is disabled. No tariff figure is authored
from memory.

## 2. Provider, model, and transport selection

| field | value |
| --- | --- |
| providerId | openai_realtime |
| providerName | OpenAI Realtime API |
| modelId | gpt-realtime |
| transportContract | server-owned-websocket.v1 |

The browser-facing leg stays the product's server-owned HTTP relay envelope
(`relay.v1`); the provider transport is opened and owned by the product
server. No provider key, provider session secret, signing secret or reusable
provider authority reaches browser code. Because the transport fact is
unverifiable, no transport dependency is added and
`provider_model_and_transport` remains disabled.

## 3. Primary sources

| sourceId | title | url | publisher | accessedOn | retrievalStatus |
| --- | --- | --- | --- | --- | --- |
| src_openai_realtime_guide | OpenAI Realtime API guide | https://platform.openai.com/docs/guides/realtime | OpenAI | 2026-12-25 | unavailable |
| src_openai_realtime_api | OpenAI Realtime API reference | https://platform.openai.com/docs/api-reference/realtime | OpenAI | 2026-12-25 | unavailable |
| src_openai_pricing | OpenAI API pricing | https://platform.openai.com/docs/pricing | OpenAI | 2026-12-25 | unavailable |
| src_openai_enterprise_privacy | OpenAI enterprise privacy commitments | https://openai.com/policies/enterprise-privacy/ | OpenAI | 2026-12-25 | unavailable |
| src_openai_data_controls | OpenAI data controls and retention | https://platform.openai.com/docs/guides/your-data | OpenAI | 2026-12-25 | unavailable |
| src_openai_security | OpenAI security and privacy | https://openai.com/security-and-privacy/ | OpenAI | 2026-12-25 | unavailable |

Source retrieval was attempted on 2026-12-25 and denied by the stage sandbox
network policy; page content was not read. These links are the designated
primary-source locations an operator must re-verify at the recorded access
date before any claim can be marked `verified`.

## 4. Supported model and transport

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_model_and_transport | model_and_transport | unverifiable | src_openai_realtime_guide | esc_source_retrieval |

Claim: The selected provider exposes the selected realtime model over the
server-owned transport contract.

`provider_model_and_transport` is disabled with reason
`grounding_fact_unverifiable` and escalation `esc_source_retrieval`.

## 5. Authentication boundary

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_authentication_boundary | authentication_boundary | unverifiable | src_openai_realtime_api | esc_source_retrieval |

Claim: Provider authentication stays server-side so browser code receives no
provider key, session secret or reusable authority.

`authentication_boundary` is disabled with reason `grounding_fact_unverifiable`
and escalation `esc_source_retrieval`.

## 6. Usage event semantics

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_usage_event_semantics | usage_event_semantics | unverifiable | src_openai_realtime_api | esc_source_retrieval |

Claim: Provider usage events are server-observable per modality with
sufficient identifiers to attribute them to one session.

`usage_event_intake` is disabled with reason `grounding_fact_unverifiable` and
escalation `esc_source_retrieval`.

## 7. Modality tariffs

Tariff effective date: `2026-12-25` (`TARIFF_EFFECTIVE_DATE`). Required
modality tariff rows:

| modality | capabilityId | tariffId | effectiveFrom | unit | usdNanosPerUnit | status | reason | escalationId |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| audio_in | audio_in_tariff | none | 2026-12-25 | unavailable | unavailable | disabled | no_verified_tariff | esc_audio_in_tariff |
| audio_out | audio_out_tariff | none | 2026-12-25 | unavailable | unavailable | disabled | no_verified_tariff | esc_audio_out_tariff |
| visual_in | visual_in_tariff | none | 2026-12-25 | unavailable | unavailable | disabled | no_verified_tariff | esc_visual_in_tariff |

Claim: The provider publishes tariff-dated per-modality rates for audio_in,
audio_out and visual_in (`fact_modality_tariffs`, status `unverifiable`,
source `src_openai_pricing`, escalation `esc_source_retrieval`).

No primary-source tariff figure was retrievable, so the committed `tariffs`
collection is empty and no figure is authored from memory. A lookup at the
tariff effective date returns `unavailable` with reason `no_effective_tariff`.
When a verified tariff exists, per-charge rounding uses exact integer nanos:
`USD_NANOS_PER_CENT = 10_000_000` and `USD_NANOS_PER_USD = 1_000_000_000` over
`usdNanosPerUnit`.

## 8. Attestation and deployed-configuration facts

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_signed_deployment_attestation | attestation_or_deployed_configuration | unverifiable | src_openai_security | esc_signed_deployment_attestation |

Claim: The provider issues a signed deployment attestation or equivalent
deployed-configuration proof usable by server-side readiness verification.

`signed_deployment_attestation` is disabled with reason
`grounding_fact_unverifiable` and escalation
`esc_signed_deployment_attestation`.

## 9. Revocation

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_revocation | revocation | unverifiable | src_openai_security | esc_source_retrieval |

Claim: The provider exposes a revocation signal or status that readiness
verification can check against server time.

`revocation_check` is disabled with reason `grounding_fact_unverifiable` and
escalation `esc_source_retrieval`.

## 10. Privacy posture

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_privacy_posture | privacy_posture | unverifiable | src_openai_enterprise_privacy | esc_source_retrieval |

Claim: The provider's documented data-control posture supports transient
processing and the required setup disclosures.

`privacy_posture` is disabled with reason `grounding_fact_unverifiable` and
escalation `esc_source_retrieval`.

## 11. Retention controls

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_retention_controls | retention_controls | unverifiable | src_openai_data_controls | esc_enterprise_retention_configuration |

Claim: The provider exposes enterprise retention configuration that bounds
provider-side retention independently of application retention.

`enterprise_retention_configuration` is disabled with reason
`grounding_fact_unverifiable` and escalation
`esc_enterprise_retention_configuration`.

## 12. Unsupported claims, conflicts and escalations

### 12.1 Unsupported and unverifiable claims

| factId | topic | status | sourceRef | escalationId |
| --- | --- | --- | --- | --- |
| fact_model_and_transport | model_and_transport | unverifiable | src_openai_realtime_guide | esc_source_retrieval |
| fact_authentication_boundary | authentication_boundary | unverifiable | src_openai_realtime_api | esc_source_retrieval |
| fact_usage_event_semantics | usage_event_semantics | unverifiable | src_openai_realtime_api | esc_source_retrieval |
| fact_modality_tariffs | modality_tariffs | unverifiable | src_openai_pricing | esc_source_retrieval |
| fact_signed_deployment_attestation | attestation_or_deployed_configuration | unverifiable | src_openai_security | esc_signed_deployment_attestation |
| fact_revocation | revocation | unverifiable | src_openai_security | esc_source_retrieval |
| fact_privacy_posture | privacy_posture | unverifiable | src_openai_enterprise_privacy | esc_source_retrieval |
| fact_retention_controls | retention_controls | unverifiable | src_openai_data_controls | esc_enterprise_retention_configuration |
| fact_unsupported_claims | unsupported_claims | unverifiable | src_openai_security | esc_source_retrieval |

### 12.2 Disabled capabilities

No claim is marked `unsupported` or `verified` without a read primary source.
Every claim above is recorded `unverifiable`, and every capability below is
disabled rather than enabled through a permissive fallback.

| capabilityId | state | groundingFactId | disabledReason | escalationId |
| --- | --- | --- | --- | --- |
| provider_model_and_transport | disabled | fact_model_and_transport | grounding_fact_unverifiable | esc_source_retrieval |
| authentication_boundary | disabled | fact_authentication_boundary | grounding_fact_unverifiable | esc_source_retrieval |
| usage_event_intake | disabled | fact_usage_event_semantics | grounding_fact_unverifiable | esc_source_retrieval |
| signed_deployment_attestation | disabled | fact_signed_deployment_attestation | grounding_fact_unverifiable | esc_signed_deployment_attestation |
| revocation_check | disabled | fact_revocation | grounding_fact_unverifiable | esc_source_retrieval |
| privacy_posture | disabled | fact_privacy_posture | grounding_fact_unverifiable | esc_source_retrieval |
| enterprise_retention_configuration | disabled | fact_retention_controls | grounding_fact_unverifiable | esc_enterprise_retention_configuration |
| audio_in_tariff | disabled | fact_modality_tariffs | no_verified_tariff | esc_audio_in_tariff |
| audio_out_tariff | disabled | fact_modality_tariffs | no_verified_tariff | esc_audio_out_tariff |
| visual_in_tariff | disabled | fact_modality_tariffs | no_verified_tariff | esc_visual_in_tariff |

### 12.3 Conflicts and escalations

#### esc_source_retrieval

- summary: Primary-source provider documentation could not be retrieved at access date 2026-12-25 because the stage sandbox denied outbound network access, so every provider claim remains unverifiable.
- affectedEpicIds: AC-27, AC-23, INV-01, INV-11
- requiredDecision: Operator retrieves the cited primary sources at the recorded access date and confirms or corrects each provider claim, or parks the provider-dependent feature.
- safeDefault: Every provider capability remains disabled; readiness blocks capture and no tariff figure is used.
- rollbackTrigger: Epic Rollback: provider facts cannot verify a required capability.

#### esc_signed_deployment_attestation

- summary: The epic requires signed deployment attestation or deployed-configuration verification, but no primary source could be retrieved to confirm that the selected provider offers it.
- affectedEpicIds: AC-01, AC-27, INV-01
- requiredDecision: Operator confirms a primary-source signed deployment attestation mechanism or selects a provider that offers one.
- safeDefault: The signed_deployment_attestation capability remains disabled and readiness cannot permit capture.
- rollbackTrigger: Epic Rollback: a provider conflict would weaken the readiness contract.

#### esc_enterprise_retention_configuration

- summary: The epic requires provider retention controls, but no primary source could be retrieved to confirm an enterprise retention configuration for the selected provider.
- affectedEpicIds: AC-13, AC-27, INV-01
- requiredDecision: Operator confirms a primary-source enterprise retention configuration or accepts the documented retention limitation without weakening the contract.
- safeDefault: The enterprise_retention_configuration capability remains disabled and provider retention is not represented as enforced.
- rollbackTrigger: Epic Rollback: retention or redaction cannot be enforced from verified provider facts.

#### esc_audio_in_tariff

- summary: The epic requires a tariff-dated audio_in modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.
- affectedEpicIds: AC-23, AC-14, AC-27, INV-11
- requiredDecision: Operator records a primary-source audio_in tariff effective on the tariff effective date and confirms the access date.
- safeDefault: The audio_in_tariff capability remains disabled and audio_in usage cannot be priced or settled.
- rollbackTrigger: Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.

#### esc_audio_out_tariff

- summary: The epic requires a tariff-dated audio_out modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.
- affectedEpicIds: AC-23, AC-14, AC-27, INV-11
- requiredDecision: Operator records a primary-source audio_out tariff effective on the tariff effective date and confirms the access date.
- safeDefault: The audio_out_tariff capability remains disabled and audio_out usage cannot be priced or settled.
- rollbackTrigger: Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.

#### esc_visual_in_tariff

- summary: The epic requires a tariff-dated visual_in modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.
- affectedEpicIds: AC-23, AC-14, AC-27, INV-11
- requiredDecision: Operator records a primary-source visual_in tariff effective on the tariff effective date and confirms the access date.
- safeDefault: The visual_in_tariff capability remains disabled and visual_in usage cannot be priced or settled.
- rollbackTrigger: Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.

## §Verification record

Folded Phase-0 findings for MAMBO-4752-02:

- Deliverable scope: the three deliverable paths are
  `docs/provider-facts/provider-facts.md`, `lib/provider-facts/index.ts` and
  `tests/provider-facts.test.ts`; none matches a `.lockedfiles` glob, and no
  dependency or package manifest is changed.
- Provider selection: one provider/model/transport contract is selected
  (`openai_realtime`, `gpt-realtime`, `server-owned-websocket.v1`) and the
  browser-boundary authority remains server-owned; the selection is parked
  pending primary-source verification.
- Source-retrieval outcome: a sanctioned retrieval attempt on 2026-12-25 was
  denied by the sandbox network policy, so zero primary-source pages were
  read; every claim is `unverifiable` and every capability is `disabled`.
- No tariff figure is authored from memory; the committed tariff collection
  is empty and every modality tariff lookup fails closed with
  `no_effective_tariff`.
- Registry validation: `validateProviderFactsRegistry(PROVIDER_FACT_RECORD)`
  returns `{ ok: true, violations: [] }`.
- Record and document parity: the 13 required `##` headings, provider,
  model id, transport contract, every source URL, every fact id, every
  capability id and every escalation id are asserted verbatim by
  `tests/provider-facts.test.ts`.
- Module purity: `lib/provider-facts/index.ts` has zero imports and performs
  no network, clock, environment, console or filesystem access.
- Check outcome: the registered product `build`, `test` and `lint` commands
  pass for this record.
