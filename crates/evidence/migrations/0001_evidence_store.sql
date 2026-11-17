-- ADR-0007 Counter assignment: a single locked row owns the gapless counter;
-- PostgreSQL sequences are deliberately not used because nextval is not transactional.
CREATE TABLE chain_head (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    last_seq BIGINT NOT NULL CHECK (last_seq >= 0),
    last_hash CHAR(64) NOT NULL CHECK (last_hash ~ '^[0-9a-f]{64}$')
);

INSERT INTO chain_head (singleton, last_seq, last_hash)
VALUES (TRUE, 0, repeat('0', 64));

CREATE TABLE evidence_records (
    seq BIGINT UNIQUE NOT NULL CHECK (seq > 0),
    request_id UUID NOT NULL,
    prev_record_hash CHAR(64) NOT NULL CHECK (prev_record_hash ~ '^[0-9a-f]{64}$'),
    record_hash CHAR(64) NOT NULL CHECK (record_hash ~ '^[0-9a-f]{64}$'),
    envelope BYTEA NOT NULL,
    inserted_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX evidence_records_request_id_idx ON evidence_records (request_id);

-- SF-1-10 owns the final shapes. These stubs reserve the evidence-store names
-- without inventing gateway fields before that ticket lands.
CREATE TABLE mint_audit (
    id UUID PRIMARY KEY
);

CREATE TABLE attribution (
    id UUID PRIMARY KEY
);

-- ADR-0007 Grants refinement: evidence rows are physically insert-only for the
-- runtime writer. The mutable chain cursor is the sole UPDATE exception.
REVOKE ALL ON evidence_records, chain_head, mint_audit, attribution FROM PUBLIC;
GRANT SELECT, INSERT ON evidence_records, mint_audit, attribution TO factory_writer;
GRANT SELECT, UPDATE ON chain_head TO factory_writer;
