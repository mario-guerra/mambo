CREATE TABLE approvals (
    approval_id     UUID PRIMARY KEY,
    request_id      UUID NOT NULL,
    gate            TEXT NOT NULL,
    approved_digest TEXT NOT NULL
                    CHECK (approved_digest ~ '^sha256:[0-9a-f]{64}$'),
    approver        TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'reserved'
                    CHECK (state IN ('reserved', 'consumed', 'revoked')),
    consumer_key    TEXT,
    state_changed_by TEXT,
    granted_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    state_changed_at TIMESTAMPTZ,
    CHECK ((state = 'reserved') = (consumer_key IS NULL AND state_changed_by IS NULL))
);

REVOKE ALL ON approvals FROM PUBLIC;
REVOKE ALL ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO factory_writer;
GRANT SELECT, INSERT, UPDATE ON approvals TO factory_writer;
