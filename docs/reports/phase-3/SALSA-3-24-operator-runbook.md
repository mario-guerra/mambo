# SALSA-3-24 operator runbook — plan execution closure

How an operator drives a converged plan from `awaiting-ratification`
to released, member by member, using only factory verbs. Every act in
this runbook leaves a chain-recorded trace; there are no out-of-band
steps. Live closure (dispatching a real ticket member) is
operator-controlled and happens **after** the SALSA-3-24 branch is
merged.

## Preconditions

- `FACTORY_WRITER_DATABASE_URL` set (writer role; all verbs below).
- `SALSA_RESTATE_INGRESS_URL` set (for `salsa execute` only; e.g.
  `http://127.0.0.1:8080`).
- The plane-B worker is running (it executes the dispatched member).
- A converged plan: `salsa runs --queue awaiting-ratification` lists
  the planning run; `salsa show <planning-request-id>` shows the
  terminal planning envelope with its plan artifact.

## The loop (repeat per member)

### 1. Reserve a dispatch approval

One digest-bound reservation authorizes exactly one member dispatch.

```sh
salsa approve plan <planning-request-id> --approver <principal>
```

Output: `plan digest: <sha256:…>`, `approval id: <uuid>`, then
`approved plan for <planning-request-id>; evidence seq <n>`. The
approval is **reserved**, not consumed — consumption happens at
workflow admission, on-chain, when the member is dispatched.

For a plan whose planning run escalated and was dispositioned, add
`--resolve-escalation`. For scripted use, `--digest <sha256:…>`
asserts the located plan digest matches.

### 2. Dispatch the next member

```sh
salsa execute <planning-request-id> [--no-watch]
```

The verb derives the next eligible member from durable evidence
(nothing is caller-overridable), selects the single reserved
exact-match approval, and submits the member to the
`ExecutionWorkflow` ingress. On success it prints:

```text
planning request: <uuid>
plan digest:      sha256:…
member:           <PARENT-SUFFIX> (index <n>)
approval id:      <uuid>
consumer key:     execution:<execution-id>:<planning-id>:<index>:<plan-digest>
request id:       <uuid>
disposition:      submitted to ExecutionWorkflow ingress
```

Without `--no-watch` it then follows the run to its terminal
evidence record. Zero or multiple matching reserved approvals, or a
non-eligible plan state, refuse with an actionable message (see the
refusal table below).

**Uncertain submission.** If ingress submission errors, the outcome
is uncertain: *wait for the consumption narration* (`salsa runs show
<planning-request-id>`) *before re-running execute; never dispatch a
replacement request*. Re-running `execute` with the same durable
state is safe — the workflow is keyed by request id and an identical
resubmission is idempotent; a new dispatch, by contrast, would race
the in-flight one (accepted single-operator limitation — never run
concurrent `execute` commands against one planning request).

### 3. Publish the accepted member

Progression is barred until the accepted member's exact result tree
is published. `salsa execute` refuses with `publication parked: …`
naming the execution request id; publish it:

```sh
salsa publish <execution-request-id>
```

The default `local` target pushes the verified result tree as branch
`salsa/<execution-request-id>` to the repository named by
`SALSA_LOCAL_PUBLISH_REPO`. The publication record must match the
member's execution request id **and** result tree digest exactly — a
publication of any other request or digest does not unblock.

### 4. Gate-GO (gated members only)

If the member declares `Gate: <gate>` in its plan section, the plan
parks after publication: `salsa execute` refuses with `gate parked:
…` and the runs index shows `gate-parked:<gate>`. Review the member's
published report, then record the digest-bound GO:

```sh
salsa approve gate <planning-request-id> --approver <principal>
```

This reserves and immediately consumes (verifying read against the
stored result tree) a gate-GO approval bound to the gated member's
result tree digest, and appends the consumption narration. Output:

```text
gate approval: <uuid>
gate:          <gate>
member:        <PARENT-SUFFIX> (index <n>)
bound digest:  sha256:…
consumer key:  gate-go:<planning-id>:<index>:<gate>:<result-tree-digest>
narration seq: <n>
```

A withheld GO parks the plan indefinitely — there is no timeout
dispatch. Re-running the verb after consumption reports `(replayed
consumption)` idempotently.

### 5. Next member / completion

Go back to step 1 (one new reservation per member). When every member
is accepted, published, and gate-released, `salsa execute` refuses
with: `plan execution is already complete: every member is accepted,
published, and released`.

### 6. Merge

Merge authority remains with the operator (A4 item 3 not yet
landed): review and merge each published `salsa/<request-id>` branch
manually. Record the merge in the plan's exit note.

## Refusal table

| `salsa execute` says | Meaning | Operator action |
|---|---|---|
| `publication parked: …` | Member accepted, result tree unpublished | `salsa publish <execution-request-id>` |
| `gate parked: …` | Published gated member awaits GO | Review report, then `salsa approve gate …` |
| `escalation parked: …` | Member escalated; plan cannot pass it | `salsa escalation …` disposition; plan stays parked |
| `in doubt: …` | Dispatch approval consumed, no terminal evidence | Wait or `salsa evidence <execution-request-id>`; never re-dispatch |
| `plan execution is already complete: …` | All members released | Nothing — write the exit note |
| `no reserved dispatch approval matches …` | Step 1 missing | `salsa approve plan …` |
| `… the submission outcome is uncertain …` | Ingress transport error | Wait for narration via `salsa runs show`, then re-run `execute` |

An escalated member parks its plan **permanently** — the disposition
records accountability, not a retry. Recovery is a fresh planning
run for the same ticket.

## Known failure: missing execution checkout (gap #37)

If a member escalates at `code` with `git clone failed: repository
'…/checkouts/<owner>/<repo>' does not exist`, the execution-plane
checkout was lost (the entrypoint reseeds only the planning
checkout; a volume wipe destroys this one silently). Re-seed it:

```sh
cd infra/compose
docker compose exec planning-endpoint sh -c \
  'mkdir -p /var/lib/salsa/checkouts/<owner> && \
   git clone --no-local --quiet /srv/repo /var/lib/salsa/checkouts/<owner>/<repo>'
```

Restart the endpoint (or re-run the clone) whenever a plan pins a
base revision newer than the seeded clone's history.

## Known failure: disk exhaustion crashes the engine (gap #40)

A full host disk or Docker VM disk kills the engine mid-execution
(observed 2026-12-01: host at 99 %, VM build cache at 16.7 GB after
three uncapped sandbox rebuilds; the in-flight member's stage
containers died with it). Hygiene rules:

- `infra/plane-a/build.sh` caps the build cache after every build
  (`PLANE_A_BUILD_CACHE_CAP`, default 4GB). Do not rebuild images
  with raw `docker build` outside the script.
- **Scratch dies with its ticket:** any `.tmp/` worktree or
  checkout created for a ticket is deleted in the same closure pass
  that flips the ticket's status. A build worktree carries a cargo
  `target/` that grows to tens of GB.
- Before any image rebuild: `df -h /System/Volumes/Data` and
  `docker system df`; want ≥ 2× the image size free in both.
- Recovery: free host space, `open -a Docker`,
  `docker builder prune -af`, restart the compose stack
  (`--profile dev`) and the plane-a registry, then verify the chain
  and the pinned image digest before re-dispatching. An interrupted
  member escalates or is retried by Restate — check `salsa runs`
  before assuming either.
- **Containerd tag/digest trap:** removing a tag that coexists with
  a digest reference drops the digest reference too (build.sh step 4
  documents this). After any tag-based re-push to the registry,
  re-pull by digest and `docker image inspect` the pinned reference
  before dispatching — admission fails closed on a missing image,
  but it costs the converged plan.

## Verification (after every journey)

- `salsa runs --json` — the planning run has left
  `awaiting-ratification`; no `publication-parked` or
  `gate-parked:<gate>` residue.
- `salsa runs show <planning-request-id>` / `salsa show <id>` —
  consumption narrations, member bindings, gate narration.
- `salsa evidence <execution-request-id>` — per-member terminal
  envelopes with `admission.ticket_digest=` and `result-tree.v1=`
  measures.
- `salsa verify-chain` — clean over the whole journey.

## Known failure: stranded daily-ledger reservations (gap #42, pre-SALSA-3-28)

Until SALSA-3-28 lands, stage reservations on `model_gateway_daily_spend`
release only as costs attribute; the unspent remainder of every ended stage
is stranded until UTC rollover. A day with several escalated requests can
exhaust the ceiling with accounting rather than spend (two $0.00 fail-closed
outages on 2026-12-01, escalation seq 51 / seq 75).

**Operator settlement procedure** (performed 2026-12-01 ~16:45 UTC, operator
ruling): verify NO execution is live — every `in-flight` row in `salsa runs
--json` must be a plan workflow whose execution already reached a terminal
state, and no stage container is running — then settle the aggregate to
reality:

    UPDATE model_gateway_daily_spend
       SET reserved_usd = 0, updated_at = current_timestamp
     WHERE day = <utc-day>;

This table is operational accounting (not the hash-chained evidence store);
the settlement mirrors what SALSA-3-28 performs automatically at
`facade.revoke()`. Never run it while any stage is in flight, and never
touch `attributed_usd`.
