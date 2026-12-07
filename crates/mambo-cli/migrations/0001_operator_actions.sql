-- MAMBO-5-09: the operator-action record — the durable audit row every
-- governed MCP write verb appends for every attempt, accepted or refused.
-- The evidence chain's envelope schemas are frozen (ADR-0007 lineage), so
-- operator-surface attempts get their own factory-owned table instead of
-- inventing an envelope kind. Append-only by design: factory_writer holds
-- no UPDATE or DELETE privilege.
CREATE TABLE operator_action_records (
    action_id        UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    recorded_at      TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    principal        TEXT NOT NULL,
    verb             TEXT NOT NULL,
    arguments_digest TEXT NOT NULL
                     CHECK (arguments_digest ~ '^sha256:[0-9a-f]{64}$'),
    outcome          TEXT NOT NULL
                     CHECK (outcome IN ('accepted', 'refused')),
    reason           TEXT NOT NULL,
    request_id       TEXT
);

CREATE INDEX operator_action_records_verb_outcome_recorded_at_idx
    ON operator_action_records (verb, outcome, recorded_at);
CREATE INDEX operator_action_records_principal_recorded_at_idx
    ON operator_action_records (principal, recorded_at);

REVOKE ALL ON operator_action_records FROM PUBLIC;
GRANT SELECT, INSERT ON operator_action_records TO factory_writer;
