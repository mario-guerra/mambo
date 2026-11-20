CREATE TABLE artifacts (
    digest TEXT PRIMARY KEY CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
    content BYTEA NOT NULL,
    size_bytes BIGINT NOT NULL,
    media_type TEXT NOT NULL CHECK (media_type ~ '^[!-~]+/[!-~]+$'),
    provenance TEXT NOT NULL CHECK (provenance IN ('factory', 'imported-post-hoc')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

REVOKE ALL ON artifacts FROM PUBLIC;
REVOKE ALL ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO factory_writer;
GRANT SELECT, INSERT ON artifacts TO factory_writer;
