# SALSA-3-24 exit note — plan execution closure (TEMPLATE)

> Fill in after the live closure journey (AC5): at least one real
> factory ticket member executed end-to-end through `salsa execute`,
> published, and merged by the operator. Every claim below must cite
> durable identifiers an auditor can replay against the evidence
> chain. Do not submit with placeholders remaining.

**Operator:** `<principal>` · **Date:** `<YYYY-MM-DD>` ·
**Plan:** `<parent ticket id>` · **Planning request:** `<uuid>`

## 1. Journey identifiers

| Member (index) | Execution request id | Terminal status | Evidence seqs |
|---|---|---|---|
| `<PARENT-SUFFIX> (0)` | `<uuid>` | accepted | `<first..last>` |

- Plan digest: `sha256:…` · Decomposition digest: `sha256:…`
- `salsa verify-chain` output (verbatim): `<status, records_checked, last_seq, chain_head>`

## 2. Approval reservations and consumptions

One row per `salsa approve plan` reservation and its admission-time
consumption narration; plus any gate-GO rows.

| Approval id | Kind | Consumer key | Reserved (seq) | Consumed (narration seq) |
|---|---|---|---|---|
| `<uuid>` | dispatch | `execution:<exec>:<planning>:<index>:<digest>` | `<n>` | `<n>` |
| `<uuid>` | gate-GO | `gate-go:<planning>:<index>:<gate>:<digest>` | `<n>` | `<n>` |

## 3. Publication records

| Execution request id | Result tree digest | Target | Branch/PR | Merged by |
|---|---|---|---|---|
| `<uuid>` | `sha256:…` | local | `salsa/<uuid>` | `<principal>, <date>` |

## 4. Gate behavior (live)

- Gated member and gate: `<member> / <gate>` — or state explicitly
  that the live plan had no gated member and cite the integration
  test (`crates/salsa-cli/tests/closure_flow.rs`) as the gate proof.
- Parked observation: `salsa runs` showed `gate-parked:<gate>` at
  `<timestamp>`; withheld GO left it parked for `<duration>` with no
  timeout dispatch.
- GO narration seq: `<n>`.

## 5. Restart proof

- Test: `restart_safe_progression_publication_and_gate_barriers`
  (`crates/salsa-cli/tests/closure_flow.rs`) — every step re-derives
  from durable rows in a fresh process; no accepted member was
  re-dispatched, no unaccepted member skipped.
- Live corroboration (if any): `<control-plane restart during the
  journey, and what `salsa execute` derived afterward>`.

## 6. Escalation behavior

- Live escalated member: `<uuid / none>`. If none, cite
  `escalation_blocks_and_duplicate_lineage_is_surfaced` as proof
  that an escalated member parks the plan and disposition does not
  auto-resume past it.

## 7. Spend versus D4

| | Factory dispatch | Equivalent D4 dispatch |
|---|---|---|
| Model spend (USD) | `<x>` | `<estimate + basis>` |
| Operator wall-clock | `<x>` | `<estimate>` |

## 8. D4 retirement statement

> As of `<date>`, the D4 carve-out is retired for in-capability work:
> factory tickets whose members fit the sandbox loop's capabilities
> are dispatched through `salsa execute`. The architect-subagent
> carve-out survives only for the shapes named in §9, and each use
> must name its capability gap in the dispatch record
> (`docs/tickets/phase-3/README.md`, "Plan execution closure").

## 9. Capability boundary (honest)

Ticket shapes the loop **can** execute today: `<list, with the live
member as evidence>`.

Ticket shapes it **cannot** yet execute, and why (these remain D4
with per-use rationale): `<e.g. locked-file exceptions, multi-repo
targets, migration-bearing members, work requiring interactive
operator judgment mid-member, …>`.

## 10. Discovered limitations

`<Anything the journey surfaced that the plan/discovery did not
predict: ingress behavior, watch ergonomics, runs-index gaps,
concurrency near-misses, …. "None" is acceptable only with a
sentence of justification.>`
