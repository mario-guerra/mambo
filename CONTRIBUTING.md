# Contributing to MAMBO

Thanks for your interest in MAMBO. This repository is unusual: it is an AI
software factory that builds software — including parts of itself — through
a governed, evidence-producing pipeline. Contributions are welcome, but they
flow through the same discipline the factory holds its own agents to.

## Ground rules

1. **Be respectful.** Critique designs and evidence, not people.
2. **No secrets, ever.** Never commit API keys, `.env`/`.env.local` files,
   tokens, live session transcripts, or provider payload captures.
   `.gitignore` already excludes `.env*`; keep it that way.
3. **Respect the freeze.** [`.lockedfiles`](.lockedfiles) lists paths
   (schemas, ADRs, policies, ticket packages, agent workflows) that must
   not be modified without explicit maintainer approval. Code conforms to
   contracts — never the reverse. If your change seems to require editing
   a locked file, open an issue describing the conflict instead of working
   around it.
4. **License.** By contributing, you agree your contributions are licensed
   under the [MIT License](LICENSE).

## Before you start

- Read the [README](README.md) for the architecture overview and repository
  layout, and skim the relevant
  [ADRs](docs/architecture/adr/) — they are the design of record.
- For anything non-trivial, **open an issue first** describing the problem,
  the proposed approach, and which parts of the tree it touches. This saves
  everyone time if the design conflicts with a frozen decision.
- Check the [enterprise gap ledger](docs/enterprise-gap-ledger.md): many
  "missing" features are deliberate, documented scope cuts with a planned
  scaling path. A PR that closes a ledger entry should say so.

## Development setup

### Rust workspace (`crates/`)

Use the pinned toolchain (`rust-toolchain.toml` is authoritative). From
`crates/`:

```bash
cargo build --workspace
cargo test --workspace
```

### Products (`products/<name>/`)

Each product is self-contained with its own README, setup, and test
commands. For example, the video-call evaluation product uses a current
Node.js LTS and documents its full workflow in
[its README](products/video-call-evaluation/README.md).

## Definition of done

Every change must pass the same gates the factory's own agents are held to.
For Rust changes, from `crates/`:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For product changes, the product's own test/lint/build commands (for
example `npm test`, `npm run lint`, `npm run build`) must be green.

Additional expectations:

- **Tests accompany behavior.** A bug fix includes a test that fails
  without it; a feature includes focused tests for the behavior it
  introduces. Don't chase coverage or restate the implementation.
- **Validate at the seams.** External input crosses a strict, versioned
  schema boundary; internal invariants fail closed, never silently
  default. This codebase treats "unpriceable", "unparseable", and
  "unconfirmed" as stop conditions — keep it that way.
- **Offline tests stub providers by design.** If your change touches a
  live provider seam (OpenAI, GitHub, etc.), say in the PR how you
  validated it live; green stubs alone are not proof (we learned this
  the hard way — see the
  [provenance notes](products/video-call-evaluation/README.md#provenance-built-by-mambo)).

## Commits and pull requests

- **Conventional commits**: `feat(scope): …`, `fix(scope): …`,
  `docs: …`, etc. Use the crate or product name as the scope
  (for example `fix(video-call-evaluation): …`).
- **One logical change per PR.** Small, reviewable diffs land fast; grab-bag
  PRs stall. Keep refactoring separate from behavior changes.
- **Write the PR description for the reviewer**: what changed, why, how it
  was validated (paste the gate commands you ran and their results), and
  any follow-up work deliberately left out.
- **Don't fix unrelated pre-existing issues** in the same PR — file an
  issue or a separate PR.
- Update documentation that your change makes stale (READMEs, tables of
  limits, env-var references) in the same PR.

## AI-assisted contributions

This project is built with and by AI agents, so AI-assisted PRs are
obviously welcome — with the same accountability as any other:

- **You are the author.** Review every generated line before submitting;
  "the model wrote it" is not a review response.
- Agents and humans alike must respect `.lockedfiles` and must not invent
  dependencies: new dependencies need explicit justification in the PR.
- Validation evidence matters more than provenance. Paste real gate output,
  not a claim that gates passed.

## Reporting issues

- **Bugs**: include reproduction steps, expected vs. actual behavior, and
  environment details. For product bugs, note whether the failure is
  offline (tests) or live (real provider session) — the distinction has
  mattered in every defect found so far.
- **Security issues**: do **not** open a public issue. Report privately via
  GitHub security advisories
  ([Security tab](https://github.com/mario-guerra/mambo/security)).

## Questions

Open a GitHub issue or discussion. Design questions that touch frozen
decisions (ADRs, policies, schemas) will be answered with the relevant
record — bring evidence if you think the record is wrong, and it can be
revisited through an explicit amendment rather than a drive-by edit.
