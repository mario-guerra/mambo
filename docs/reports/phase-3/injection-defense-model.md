# Injection defense model

## Scope and claim boundary

The factory treats text from outside the skill/system layer as untrusted data.
**no scanner-based prevention is claimed.** Provenance labels make that boundary
visible to a stage; they do not determine whether text is malicious.

## Untrusted inputs and applicable defenses

| Untrusted input class | How it enters | Structural defenses that bound it |
|---|---|---|
| Third-party ticket files | Materialized ticket artifacts and planning-stage inputs | Provenance delimiters; independent adversarial review on a separate routing identity; admission, diff-guard, budget, and egress-allowlist gates; sandboxed default-deny egress; scoped, revocable credentials; human-only merge |
| Future GitHub issue bodies | Future issue intake materialized as an artifact | Provenance delimiters; independent adversarial review on a separate routing identity; admission, diff-guard, budget, and egress-allowlist gates; sandboxed default-deny egress; scoped, revocable credentials; human-only merge |
| Target-repository contents | Checked-out files, repository maps, and source context | Provenance delimiters; independent adversarial review on a separate routing identity; admission, diff-guard, budget, and egress-allowlist gates; sandboxed default-deny egress; scoped, revocable credentials; human-only merge |
| Tool output in sandboxes | Commands and tools run by a stage | Provenance delimiters when incorporated into prompts; independent adversarial review on a separate routing identity; admission, diff-guard, budget, and egress-allowlist gates; sandboxed default-deny egress; scoped, revocable credentials; human-only merge |

## Defense limits

| Structural defense | What it stops or bounds | What it explicitly does not stop |
|---|---|---|
| Provenance delimiters | Distinguishes third-party ticket/issue material, target-repository content, and other artifacts from skill/system instructions when prompt assembly concatenates them. | It does not detect malicious text, make a model obey the label, or sanitize data read directly from a workspace or tool. |
| Independent adversarial review on a separate routing identity | Reduces a single model route's ability to approve its own injected or unsafe change; a reviewer can hold material defects. | It does not prove reviewer independence in every failure mode, guarantee detection, or replace human merge authority. |
| Deterministic fail-closed gates: admission, diff guards, budget, and egress allowlist | Refuses disallowed requests, prohibited diffs, over-budget work, and undeclared network destinations before they proceed. | They do not judge semantic correctness, recognize every harmful instruction, or prevent allowed operations from being misused. |
| Sandboxed execution with default-deny egress | Contains stage processes and blocks network access unless an allowlisted path is explicitly available. | It does not make in-sandbox repository content trustworthy or prevent an authorized destination from receiving permitted traffic. |
| Credential scoping and revocation | Limits credentials to a stage identity and lifetime; revocation cuts off the lease after completion or failure. | It does not undo actions already authorized or recover data already disclosed to an allowed service. |
| Human-only merge | Reserves final integration authority for a human rather than any stage or model. | It does not guarantee that a human notices every defect or eliminate risks before the merge decision. |

## Operating consequence

A provenance label is an instruction-boundary aid, not a probabilistic
classifier. Stages must treat labeled content as data and report attempted
instruction-smuggling for review. The deterministic controls above provide the
fail-closed enforcement points; merge remains a human decision.
