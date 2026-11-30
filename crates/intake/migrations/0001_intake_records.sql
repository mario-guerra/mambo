-- SALSA-3-12 (E3-01): durable intake admission records.
--
--   * intake_records    one immutable row per admitted request, written
--                       strictly BEFORE the Restate dispatch (fail-closed:
--                       no invocation ever exists without a record)
--   * intake_dispatches one immutable invocation correlation per request,
--                       written after Restate acknowledges the send; its
--                       absence marks the recoverable crash/failure window
--
-- The invocation id is Restate-generated and only knowable after a send,
-- so admission identity and invocation correlation are separate
-- append-only tables rather than one row that would need an UPDATE.
--
-- ticket_digest is sha256 over the canonical serialization of the parsed
-- request envelope as submitted (before intake's tier/plane overrides):
-- the ticket identity for duplicate detection and the W2 poller's
-- "already admitted?" lookup.

CREATE TABLE intake_records (
    request_id          UUID PRIMARY KEY,
    ticket_digest       TEXT NOT NULL CHECK (ticket_digest ~ '^sha256:[0-9a-f]{64}$'),
    requester_principal TEXT NOT NULL CHECK (requester_principal <> ''),
    -- The requester-claimed envelope created_at; admitted_at is ledger time.
    submitted_at        TIMESTAMPTZ NOT NULL,
    risk_tier           TEXT NOT NULL CHECK (risk_tier IN ('T0', 'T1', 'T2', 'T3')),
    -- The repo@sha pins resolved at first admission, as a JSON array of
    -- strings; authoritative for any re-dispatch of the same request.
    target_refs         JSONB NOT NULL,
    policy_rule         TEXT NOT NULL CHECK (policy_rule <> ''),
    policy_decision     TEXT NOT NULL CHECK (
        policy_decision IN (
            'auto-proceed', 'sampled-review', 'human-approval-required',
            'denied', 'escalated'
        )
    ),
    -- Refusal records (SALSA-3-11) extend this CHECK in a later migration.
    disposition         TEXT NOT NULL CHECK (disposition = 'admitted'),
    admitted_at         TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX intake_records_ticket_digest_idx ON intake_records (ticket_digest);

CREATE TABLE intake_dispatches (
    request_id    UUID PRIMARY KEY REFERENCES intake_records (request_id),
    invocation_id TEXT NOT NULL CHECK (invocation_id <> ''),
    recorded_at   TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX intake_dispatches_invocation_id_idx ON intake_dispatches (invocation_id);

-- ADR-0007 grant style: admission history is physically insert-only for
-- the runtime writer; no UPDATE or DELETE grants exist on either table.
REVOKE ALL ON intake_records, intake_dispatches FROM PUBLIC;
GRANT SELECT, INSERT ON intake_records, intake_dispatches TO factory_writer;
