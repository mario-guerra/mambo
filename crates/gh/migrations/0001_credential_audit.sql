-- SALSA-2-13: immutable GitHub credential audit, publication records, and
-- operator dispositions for revocation-failure defects.
--
-- Shape per the approved plan (ticket N3/N9/N10/N10a refinements):
--   * credential_mints            one immutable row per minted installation token
--   * credential_revocation_outcomes
--                                 at most one immutable outcome per mint; either a
--                                 revocation timestamp or a typed revocation
--                                 exception — never both, never neither
--   * credential_audit            read-only projection: one row per mint with its
--                                 outcome columns (nullable while in flight)
--   * publication_records         one durable idempotency record per published request
--   * credential_dispositions     at most one accountable operator disposition per
--                                 mint, resolving a revocation-failure defect
--
-- No token value, JWT, or key material ever appears in any of these tables.

CREATE TABLE credential_mints (
    mint_id UUID PRIMARY KEY,
    request_id UUID NOT NULL,
    installation_id BIGINT NOT NULL CHECK (installation_id > 0),
    repository TEXT NOT NULL CHECK (repository ~ '^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$'),
    -- The downscoped permission set requested at mint time, as recorded JSON.
    permissions JSONB NOT NULL,
    minted_at TIMESTAMPTZ NOT NULL,
    -- The platform-reported token expiry.
    expires_at TIMESTAMPTZ NOT NULL,
    CHECK (expires_at > minted_at)
);

CREATE INDEX credential_mints_request_id_idx ON credential_mints (request_id);

CREATE TABLE credential_revocation_outcomes (
    mint_id UUID NOT NULL UNIQUE REFERENCES credential_mints (mint_id),
    revoked_at TIMESTAMPTZ,
    revocation_exception TEXT,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    -- Exactly one of revocation success or typed exception.
    CHECK ((revoked_at IS NULL) <> (revocation_exception IS NULL)),
    -- Exceptions carry the exact ticket-mandated type prefix.
    CHECK (
        revocation_exception IS NULL
        OR revocation_exception LIKE 'github-credential-revocation-failure: %'
    )
);

-- One row per mint: the audit projection the consistency checker reads.
-- Outcome columns are NULL exactly while no outcome row exists.
CREATE VIEW credential_audit AS
SELECT
    m.mint_id,
    m.request_id,
    m.installation_id,
    m.repository,
    m.permissions,
    m.minted_at,
    m.expires_at,
    o.revoked_at,
    o.revocation_exception
FROM credential_mints m
LEFT JOIN credential_revocation_outcomes o USING (mint_id);

CREATE TABLE publication_records (
    request_id UUID PRIMARY KEY,
    result_tree_digest TEXT NOT NULL CHECK (result_tree_digest ~ '^sha256:[0-9a-f]{64}$'),
    branch TEXT NOT NULL CHECK (branch <> ''),
    head_sha CHAR(40) NOT NULL CHECK (head_sha ~ '^[0-9a-f]{40}$'),
    pr_number BIGINT NOT NULL CHECK (pr_number > 0),
    pr_url TEXT NOT NULL CHECK (pr_url <> ''),
    comment_id BIGINT NOT NULL CHECK (comment_id > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE credential_dispositions (
    mint_id UUID NOT NULL UNIQUE REFERENCES credential_mints (mint_id),
    resolved_by TEXT NOT NULL CHECK (resolved_by <> ''),
    note TEXT NOT NULL CHECK (btrim(note) <> ''),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

-- ADR-0007 grant style: audit rows are physically insert-only for the
-- runtime writer; no UPDATE or DELETE grants exist on any of these tables.
REVOKE ALL ON credential_mints, credential_revocation_outcomes,
    publication_records, credential_dispositions, credential_audit FROM PUBLIC;
GRANT SELECT, INSERT ON credential_mints, credential_revocation_outcomes,
    publication_records, credential_dispositions TO factory_writer;
GRANT SELECT ON credential_audit TO factory_writer;
