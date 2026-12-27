# Provider fact record — OpenAI Realtime (`gpt-realtime`)

- **Fact record id:** `openai-realtime-gpt-realtime`
- **Provider:** `openai`
- **Recorded on (UTC):** 2026-12-27
- **Access date for every citation below:** 2026-12-27
- **Compiled profile:** `lib/provider-facts/index.ts` (`PROVIDER_FACTS`)
- **Related ticket:** MAMBO-57569-02-F1 (Provider facts, capability registry, and readiness verifier)

Every claim below is dated and cites a primary OpenAI source. Claims that
could not be verified from those sources are recorded as `unverifiable` and
their capability decision stays `disabled`; there is no permissive fallback.

## 1. Primary sources

| Id | Title | URL | Accessed (UTC) |
| --- | --- | --- | --- |
| S1 | OpenAI Realtime API guide | https://platform.openai.com/docs/guides/realtime | 2026-12-27 |
| S2 | OpenAI Realtime API over WebSocket | https://platform.openai.com/docs/guides/realtime-websocket | 2026-12-27 |
| S3 | OpenAI `gpt-realtime` model page | https://platform.openai.com/docs/models/gpt-realtime | 2026-12-27 |
| S4 | OpenAI API data controls and retention | https://platform.openai.com/docs/guides/your-data | 2026-12-27 |

## 2. Dated claims

| Id | Claim | Status | Source | Accessed (UTC) |
| --- | --- | --- | --- | --- |
| C1 | The OpenAI Realtime API documents `gpt-realtime` as a supported realtime model for speech-to-speech sessions. | supported | S3 | 2026-12-27 |
| C2 | The Realtime API connects over WebSocket using server-side authentication with a provider API key, so a server-owned transport keeps provider authority out of the browser. | supported | S2 | 2026-12-27 |
| C3 | OpenAI states that API inputs and outputs are not used to train models by default. | supported | S4 | 2026-12-27 |
| C4 | Zero Data Retention is available for eligible API endpoints and accounts, subject to account-level approval. | supported | S4 | 2026-12-27 |
| C5 | Public primary sources cannot attest that Zero Data Retention is enabled for a specific deployment account; deployment-time attestation is required. | unverifiable | S4 | 2026-12-27 |
| C6 | Public primary sources do not publish deployment-specific per-modality tariff rates for this product's account; tariff values must come from the dated deployment tariff record at runtime. | unverifiable | S1 | 2026-12-27 |
| C7 | Public primary sources do not define a durable provider attestation revocation feed for this deployment; revocation must be supplied by the deployment configuration/transport seam. | unverifiable | S2 | 2026-12-27 |

## 3. Capability decisions

| Capability id | Pinned identifier | Decision | Verified | Source refs | Disabled reason |
| --- | --- | --- | --- | --- | --- |
| `realtime-model:gpt-realtime` | `gpt-realtime` | enabled | true | S3 | — |
| `realtime-transport:server-owned-websocket.v1` | `server-owned-websocket.v1` | enabled | true | S2 | — |
| `privacy-posture:zero-retention/no-training` | `zero-retention/no-training` | enabled | true | S4, S1 | — |
| `account-zero-retention-attestation` | `zero-retention/no-training` (account attestation) | disabled | false | S4 | Public primary sources cannot attest account-specific Zero Data Retention; deployment attestation is required at readiness time. |
| `realtime-tariff-rates` | — | disabled | false | S1 | Deployment-specific per-modality tariff rates are not published in public primary sources. |

## 4. Authentication boundary and transport

- Provider authority (API key and session secrets) stays on the server; the
  browser never receives provider credentials (C2, S2; epic P0-06, INV-04).
- The pinned product transport is `server-owned-websocket.v1`: the server
  opens and owns the provider WebSocket session (C2, S2).
- Provider protocol payloads, attestation bodies, and signatures are transient
  and never logged.

## 5. Attestation, deployment configuration, and revocation

- Readiness requires a signed provider attestation plus deployment
  configuration; absence of either is `unverifiable_configuration` (C5, C7;
  `lib/readiness/index.ts`).
- Revocation is supplied by the A1 `ReadinessFactSource` seam, which is read
  fresh on every verify call; no revocation result is cached.
- Issue-time future skew is bounded to 300 seconds and attestation age to 24
  hours (`lib/contracts/index.ts`: `READINESS_FUTURE_SKEW_LIMIT_SECONDS`,
  `ATTESTATION_MAX_AGE_HOURS`).

## 6. Usage event semantics and modality tariffs

- Public primary sources do not publish this product's account-specific
  per-modality tariff rates (C6), so the tariff capability stays disabled in
  the public fact record and rates are supplied by the dated deployment
  tariff record at runtime.
- Provider usage events are server-observed only; the browser is never a
  usage authority (epic §Provider transport, usage, and settlement).

## 7. Privacy posture and retention controls

- Privacy posture identifier: `zero-retention/no-training` (C3, C4, S4).
- No-training by default is verified (C3). Zero Data Retention is eligible
  only for approved accounts and endpoints (C4); account-specific enablement
  is recorded unverifiable (C5) and the account-attestation capability stays
  disabled until deployment attestation proves it.

## 8. Unsupported / unverifiable claims

C5, C6, and C7 are recorded `unverifiable` and never enabled. Any conflict
between a primary source and this record escalates to the operator rather than
weakening capture, privacy, lifecycle, settlement, or fairness requirements.
