-- SALSA-3-42: live agent transcript window (streamed, redacted, bounded).
--
-- One row per flushed transcript chunk the stage runner tails off a
-- probabilistic workload's stdout while the stage is still running
-- (operator request 2026-12-03: "a window into what the agent is doing").
-- Rows here are operational/observability data only (ADR-0002 posture):
-- they are NOT part of the evidence chain, carry no hash linkage, and are
-- prunable — manual DELETE by the operator role is acceptable. Every
-- chunk is credential-redacted BEFORE it reaches this table and the
-- per-stage total is capped (8 MiB + one terminal truncation marker).
--
-- Append-only: like execution_dispatches, deliberately no UPDATE or
-- DELETE grant to the writer role. `request_id` and `stage_id` are TEXT
-- by design, matching model_gateway_attribution (the runner's stage
-- identity values are strings).

CREATE TABLE stage_transcripts (
    request_id  TEXT NOT NULL,
    stage_id    TEXT NOT NULL,
    seq         BIGINT NOT NULL CHECK (seq >= 0),
    captured_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    content     TEXT NOT NULL,
    PRIMARY KEY (request_id, stage_id, seq)
);

REVOKE ALL ON stage_transcripts FROM PUBLIC;
GRANT SELECT, INSERT ON stage_transcripts TO factory_writer;
