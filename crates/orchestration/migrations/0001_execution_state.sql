-- SALSA-2-11: durable execution workflow state (E-SALSA-2-11-02/04/05).
--
-- execution_operations protects artifact-producing operation boundaries:
-- one row per (request_id, stage_name, attempt), inserted in state
-- 'dispatched' BEFORE the stage runner is invoked and moved one-way to
-- 'completed' in the same transaction that records the store-returned
-- output digests and the associated idempotency claims. A row found
-- 'dispatched' without 'completed' on replay is in-doubt: the workflow
-- escalates and never redispatches it automatically.
--
-- execution_claims protects idempotent content bindings within one
-- execution request: a request-scoped idempotency key maps to exactly one
-- digest, forever. The digest is immutable by construction (no UPDATE
-- grant, no update path); a same-key/different-digest claim attempt is a
-- typed mismatch failure in the repository layer.

CREATE TABLE execution_operations (
    request_id             UUID NOT NULL,
    stage_name             TEXT NOT NULL,
    attempt                INTEGER NOT NULL CHECK (attempt >= 1),
    stage_id               UUID NOT NULL,
    state                  TEXT NOT NULL DEFAULT 'dispatched'
                           CHECK (state IN ('dispatched', 'completed')),
    input_digest_set       JSONB NOT NULL,
    output_digest_set      JSONB,
    stage_verdict          TEXT,
    completion_disposition TEXT
                           CHECK (completion_disposition IN ('completed', 'cleanup_failed')),
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at           TIMESTAMPTZ,
    PRIMARY KEY (request_id, stage_name, attempt),
    CHECK ((state = 'completed') = (completed_at IS NOT NULL)),
    CHECK ((state = 'completed') = (completion_disposition IS NOT NULL))
);

CREATE TABLE execution_claims (
    request_id      UUID NOT NULL,
    idempotency_key TEXT NOT NULL,
    digest          TEXT NOT NULL CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
    stage_name      TEXT,
    attempt         INTEGER,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (request_id, idempotency_key)
);

REVOKE ALL ON execution_operations FROM PUBLIC;
REVOKE ALL ON execution_claims FROM PUBLIC;
GRANT SELECT, INSERT, UPDATE ON execution_operations TO factory_writer;
-- Claims are immutable: deliberately no UPDATE or DELETE grant.
GRANT SELECT, INSERT ON execution_claims TO factory_writer;
