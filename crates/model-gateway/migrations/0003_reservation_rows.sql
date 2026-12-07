-- MAMBO-5-07 (gap #80): per-reservation identity for the daily spend
-- ledger. The day-aggregate `model_gateway_daily_spend` row remains the
-- sole admission authority; these rows only record which slice of
-- `reserved_usd` belongs to which admitted session so that terminations
-- that never reach in-process settlement (kill, process death) can
-- release their unspent remainder back into the aggregate through the
-- existing GREATEST-guarded reconcile path.
--
-- `lease_at` is a liveness lease: every attribution/reconcile for the
-- session refreshes it; `reserve` lazily releases rows whose lease has
-- expired (TTL above the 75-minute stage ceiling) before evaluating the
-- ceiling. Rows are closed by zeroing `remaining_usd`, never deleted:
-- the ledger keeps its audit trail.
CREATE TABLE model_gateway_reservations (
    reservation_id TEXT PRIMARY KEY,
    request_id TEXT NOT NULL,
    reserved_usd DOUBLE PRECISION NOT NULL CHECK (reserved_usd >= 0),
    remaining_usd DOUBLE PRECISION NOT NULL CHECK (remaining_usd >= 0),
    lease_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- Kill-path settlement closes every open row owned by one request id.
CREATE INDEX model_gateway_reservations_open_by_request
    ON model_gateway_reservations (request_id)
    WHERE remaining_usd > 0;
-- Lazy reaping scans open rows by lease age.
CREATE INDEX model_gateway_reservations_open_by_lease
    ON model_gateway_reservations (lease_at)
    WHERE remaining_usd > 0;

REVOKE ALL ON model_gateway_reservations FROM PUBLIC;
-- The writer opens rows at admission and mutates them on reconcile,
-- settle, and reap; rows are never deleted.
GRANT SELECT, INSERT, UPDATE ON model_gateway_reservations TO factory_writer;
