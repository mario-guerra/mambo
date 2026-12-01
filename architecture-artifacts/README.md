# MAMBO Architecture Artifacts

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

1. **JSON is the source of truth; HTML and `png/` are generated.** Never
   hand-edit the HTML or PNGs. If representations disagree, the JSON wins
   and the others are stale. (Exception applied once: the 2026-11-18
   SALSA rename patched display labels in two HTML files in place rather
   than regenerating — equivalent output, recorded here.)
   Regenerate a snapshot after any HTML regeneration:

   ```sh
   "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
     --headless=new --disable-gpu --hide-scrollbars \
     --window-size=1800,1200 --virtual-time-budget=8000 \
     --screenshot=png/<name>.png "file://$PWD/<name>.html"
   ```
2. **Topology changes update diagrams in the same change set.** Any commit
   that alters architecture topology — a ref-arch amendment, a new/superseded
   ADR, stage-contract routing, workflow sequencing — must update the
   affected JSON sources (and regenerate HTML + PNG when Archify is
   available) or explicitly record the staleness here. Diagrams that
   silently contradict the ref-arch are defects. The root README embeds
   the PNGs — a stale PNG is a stale front page.
3. **The ref-arch and its amendments are normative.** On any conflict,
   `docs/architecture/reference-architecture.md` (including §12 Amendments)
   governs; the diagram is the thing that gets fixed.

## Regeneration status

| Artifact | JSON | HTML |
|---|---|---|
| planning-loop.workflow | ✅ updated for ref-arch §12 Amendment A1 (revise always returns to critique; critique GO is the only entry to happy-gate; critique joins the independence requirement; exhaustion escalates) | ✅ regenerated from the A1 JSON (2026-11-17) |
| all others | current | current |
