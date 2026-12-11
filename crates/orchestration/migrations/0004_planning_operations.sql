-- B1 (hill-climbing plan): idempotent planning-stage completions.
--
-- One row per COMPLETED probabilistic planning stage, keyed by the
-- deterministic stage identity (request_id, stage_name, sequence). A
-- re-dispatched planning invocation whose durable journal was lost (for
-- example an operator purge followed by a crash-window re-submission
-- under the same derived request id) recalls the recorded completion
-- instead of re-buying the model call — this is what the retry-loop
-- night's double-spend actually taught.
--
-- The recall guards on the recorded input digest set: a replay whose
-- inputs diverge from the recorded run re-executes instead of reusing a
-- completion for different inputs. Rows are operational/economics data,
-- NOT evidence (ADR-0002 posture): no hash linkage, prunable, and the
-- stage path degrades to plain re-execution when the table or database
-- is unavailable.
--
-- Append-only: like execution_operations, deliberately no UPDATE or
-- DELETE grant to the writer role. First write wins (ON CONFLICT DO
-- NOTHING in the store), so a racing duplicate stage records nothing.

CREATE TABLE planning_operations (
    request_id    TEXT NOT NULL,
    stage_name    TEXT NOT NULL,
    sequence      BIGINT NOT NULL CHECK (sequence >= 0),
    input_digests JSONB NOT NULL,
    response      JSONB NOT NULL,
    recorded_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (request_id, stage_name, sequence)
);

REVOKE ALL ON planning_operations FROM PUBLIC;
GRANT SELECT, INSERT ON planning_operations TO factory_writer;
