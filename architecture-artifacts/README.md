# SOLO Factory Architecture Artifacts

Interactive Archify documents grounded in the current repository architecture and contracts.

| Document | Purpose | Interactive artifact | Source |
|---|---|---|---|
| System architecture | Control plane, execution planes, model providers, evidence, and GitHub | [HTML](./factory-system.architecture.html) | [JSON](./factory-system.architecture.json) |
| Planning loop | Architect, critique, revise, happy-gate, policy, and planning package workflow | [HTML](./planning-loop.workflow.html) | [JSON](./planning-loop.workflow.json) |
| Plan request sequence | Request normalization, policy admission, agent execution, and evidence retention | [HTML](./plan-request.sequence.html) | [JSON](./plan-request.sequence.json) |
| Evidence data flow | Request, stage, policy, attribution, evidence storage, and downstream consumers | [HTML](./evidence-flow.dataflow.html) | [JSON](./evidence-flow.dataflow.json) |
| Request lifecycle | Admission, governed execution, approval waits, checkpointing, and terminal outcomes | [HTML](./request-lifecycle.lifecycle.html) | [JSON](./request-lifecycle.lifecycle.json) |

Each JSON source and generated HTML artifact passed Archify's `showcase` validation and delivery checks.

## Keeping these current (maintenance contract)

These diagrams are versioned review collateral, not decoration. The rules:

1. **JSON is the source of truth; HTML is generated.** Never hand-edit the
   HTML. If a JSON source and its HTML disagree, the JSON wins and the HTML
   is stale.
2. **Topology changes update diagrams in the same change set.** Any commit
   that alters architecture topology — a ref-arch amendment, a new/superseded
   ADR, stage-contract routing, workflow sequencing — must update the
   affected JSON sources (and regenerate HTML when Archify is available) or
   explicitly record the staleness here. Diagrams that silently contradict
   the ref-arch are defects.
3. **The ref-arch and its amendments are normative.** On any conflict,
   `docs/architecture/reference-architecture.md` (including §12 Amendments)
   governs; the diagram is the thing that gets fixed.

## Regeneration status

| Artifact | JSON | HTML |
|---|---|---|
| planning-loop.workflow | ✅ updated for ref-arch §12 Amendment A1 (revise always returns to critique; critique GO is the only entry to happy-gate; critique joins the independence requirement; exhaustion escalates) | ⚠️ STALE — predates A1, shows a revise → happy-gate edge; regenerate with Archify |
| all others | current | current |
