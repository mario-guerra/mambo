# SALSA-3-05 exit note

## Evidence and implementation

The E2-22 tracked-but-ignored fixture proved the first loss boundary in the
current publication path: `gh::gitwork::commit_worktree`'s `git add -A` index
construction, after `archive::materialize` had written the validated file.
Git ignored the materialized, tracked-in-the-authoritative-tree path because
the throwaway publication repository had no inherited index. The repaired
path force-stages only paths enumerated by the validated result tree, so it
preserves those bytes while excluding ignored untracked residue.

Admission now compares the fetched pinned-base tree with the validated result
tree before materialization, commit, push, or GitHub API operations. Guarded
changes require `.salsa/deletion-declarations.toml`, which is part of the
reviewed, content-addressed result tree. The file binds `base` to the actual
pinned base; its inclusion in the content-addressed result tree inherently
binds approval to that immutable result identity. Entries require a canonical
path, exact coalesced categories, and a non-empty justification.
Malformed, duplicate, traversal, missing, surplus, and category-mismatched
declarations refuse admission.

## SALSA-3-05-02 authorization record

T3 authorized the in-tree `.salsa/deletion-declarations.toml` carrier in the
validated result tree. It is included only for guarded changes, persisted
immutably with the content-addressed result tree, visible in the reviewed
diff, and approval is inherently bound to that tree digest. Each file records
the pinned base identity, which admission verifies against the actual pinned
base. Entries contain canonical repository-relative paths, exact coalesced
categories, and non-empty justifications. Publication passes the tree
unchanged and `crates/gh` reads the file directly. Parsing or validation fails
closed, including malformed, absolute, traversal, duplicate, missing,
surplus, or category-mismatched declarations. The carrier intentionally
persists on published branches and changes no frozen contract or locked path.

## Validation

Focused `gh` unit coverage exercises lexical deletion diagnostics, exact and
surplus declarations, base/result binding, malformed paths, removed annotated
test functions, and tracked-but-ignored retention with ignored-untracked
exclusion. Full Definition of Done results are recorded with the builder
commit.
