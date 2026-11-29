-- SALSA-3-04: factory-wide daily spend ledger. One row per UTC calendar
-- day; admission reserves expected-case cost x safety factor before any
-- provider work, attribution reconciles the reservation into attributed
-- spend. The ceiling check and the reservation increment happen in one
-- conditional statement, so concurrent admissions can never jointly
-- exceed the configured ceiling.
CREATE TABLE model_gateway_daily_spend (
    day DATE PRIMARY KEY,
    reserved_usd DOUBLE PRECISION NOT NULL CHECK (reserved_usd >= 0),
    attributed_usd DOUBLE PRECISION NOT NULL CHECK (attributed_usd >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

REVOKE ALL ON model_gateway_daily_spend FROM PUBLIC;
-- Unlike append-only attribution, the ledger mutates its single daily row
-- (reservation increments and reconciliation), so the writer needs UPDATE.
GRANT SELECT, INSERT, UPDATE ON model_gateway_daily_spend TO factory_writer;
