-- SALSA-3-33: dispatch-time visibility for execution runs.
--
-- One row per execution dispatch, written when the workflow is submitted
-- or admitted — BEFORE any evidence exists — so the runs index can show
-- the run as `in-flight / dispatched-awaiting-evidence` instead of
-- nothing. Rows here are index metadata only: they are never evidence
-- records, carry no hashes, and participate in no chain. The ticket path
-- and risk tier are carried forward from the planning run's intake record
-- at dispatch time, so execution-created records stop reporting
-- `ticket_path=unknown`.
--
-- The "upgrade" at first evidence is derived, never a row mutation: the
-- read-only runs index classifies from the latest envelope as soon as one
-- exists, and this row only ever fills metadata gaps. Hence append-only:
-- deliberately no UPDATE or DELETE grant.

CREATE TABLE execution_dispatches (
    request_id          UUID PRIMARY KEY,
    planning_request_id UUID NOT NULL,
    ticket_path         TEXT,
    risk_tier           TEXT,
    dispatched_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

REVOKE ALL ON execution_dispatches FROM PUBLIC;
GRANT SELECT, INSERT ON execution_dispatches TO factory_writer;
