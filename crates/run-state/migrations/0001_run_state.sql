-- ADR-0014 §S2: the durable run-state projection.
--
-- One row per in-flight (or finished) workflow run, keyed by the run key
-- the old Restate deployment used as the workflow key (the request id,
-- optionally suffixed — `{id}--prd-retry-1`, re-arm resume keys). The
-- evidence chain REMAINS the system of record: this table is a queryable
-- projection that makes "in flight" answerable without replaying the
-- chain, and is rebuildable from the chain plus the durable intake and
-- dispatch records.
--
-- Crash-safety discipline: the resume loop updates a row strictly AFTER
-- the durable evidence/artifact writes the update summarizes, so a stale
-- `in_flight` row only ever causes a safe re-entry — B1 idempotency keys
-- and completion reuse make the re-entry cheap, and idempotent terminal
-- appends make it converge on byte-identical evidence.
--
-- Exactly-once workflow starts: the enqueue is `ON CONFLICT DO NOTHING`
-- on the primary key, written in the same transaction as the admission
-- record (intake) or after the durable dispatch derivation (the loop), so
-- a repeated submission attaches to the existing run instead of starting
-- a second one — the same guarantee Restate ingress keyed-workflow dedup
-- provided, with one fewer hop.
--
-- Unlike the append-only evidence and operation tables, this projection
-- is deliberately mutable (status/step/attempts advance in place); it
-- carries no hash linkage and is NOT evidence (ADR-0002 posture).

CREATE TABLE run_state (
    run_key     TEXT PRIMARY KEY CHECK (run_key <> ''),
    workflow    TEXT NOT NULL CHECK (
        workflow IN (
            'plan', 'plan-resume', 'program', 'program-decomposition',
            'program-dispatch', 'execution', 'execution-resume'
        )
    ),
    -- The exact serialized request the resume loop re-drives; the same
    -- JSON body the Restate ingress submission used to carry.
    payload     JSONB NOT NULL,
    status      TEXT NOT NULL DEFAULT 'in_flight' CHECK (
        status IN ('in_flight', 'awaiting_human', 'parked', 'terminal')
    ),
    -- Operator-facing progress marker (last derivation/outcome summary).
    step        TEXT NOT NULL DEFAULT 'enqueued',
    attempts    INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error  TEXT,
    enqueued_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

-- The resume loop's scan and the alerter's stuck-run check both filter on
-- in-flight rows ordered/aged by updated_at.
CREATE INDEX run_state_in_flight_idx ON run_state (updated_at)
    WHERE status = 'in_flight';

REVOKE ALL ON run_state FROM PUBLIC;
GRANT SELECT, INSERT, UPDATE ON run_state TO factory_writer;
