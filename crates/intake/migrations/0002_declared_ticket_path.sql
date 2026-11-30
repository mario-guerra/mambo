-- SALSA-3-21: persist the declared ticket path at intake admission. The
-- SALSA-3-11 lint seam already resolves the ticket identity
-- (targets[0].paths[0]) for plan requests during admission; this column
-- makes that identity durable so downstream readers (runs index, spend
-- roll-ups) can key by ticket. Nullable because history cannot be
-- backfilled (the value was never stored) and non-plan requests carry no
-- ticket; no default, no rewrite of existing rows, no constraint change,
-- and no grant change (the table-level grants from 0001 cover added
-- columns).

ALTER TABLE intake_records
    ADD COLUMN declared_ticket_path TEXT;
