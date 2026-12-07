-- MAMBO-6-07: request measures — free-form `key=value` observations a
-- factory surface records about a planning request, starting with the
-- advisory intake-time ticket-shape classification (enterprise gap #90).
-- The evidence chain's envelope schemas are frozen (ADR-0007 lineage),
-- and the plan workflow's terminal evidence append is first-record
-- idempotent, so submission-time measures get their own factory-owned
-- table (the operator_action_records precedent from MAMBO-5-09) instead
-- of inventing an envelope kind or pre-seeding evidence rows. Advisory
-- by design: nothing in admission reads this table. Append-only:
-- factory_writer holds no UPDATE or DELETE privilege.
CREATE TABLE request_measures (
    measure_id  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    request_id  UUID NOT NULL,
    measure     TEXT NOT NULL
                CHECK (measure ~ '^[a-z0-9_.]+=.+$'),
    recorded_by TEXT NOT NULL
                CHECK (recorded_by <> ''),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX request_measures_request_id_recorded_at_idx
    ON request_measures (request_id, recorded_at);

REVOKE ALL ON request_measures FROM PUBLIC;
GRANT SELECT, INSERT ON request_measures TO factory_writer;
