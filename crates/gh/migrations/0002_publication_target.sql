-- SALSA-3-08: publication targets. The golden path (ADR-0010) publishes
-- to an operator-configured local Git repository with zero GitHub
-- credentials; GitHub becomes the explicit opt-in target. Publication
-- records therefore carry a durable target identity, and the PR-shaped
-- columns become target-conditional: a GitHub publication always has a
-- PR and an evidence comment; a local publication never does.
--
-- Existing rows all predate the local target and were published to
-- GitHub, so the NOT NULL DEFAULT back-fill is truthful.

ALTER TABLE publication_records
    ADD COLUMN target TEXT NOT NULL DEFAULT 'github'
        CONSTRAINT publication_records_target_known
            CHECK (target IN ('github', 'local'));

-- The existing per-column CHECKs (pr_number > 0, pr_url <> '',
-- comment_id > 0) remain and pass NULL; the shape constraint below ties
-- nullability to the target.
ALTER TABLE publication_records
    ALTER COLUMN pr_number DROP NOT NULL,
    ALTER COLUMN pr_url DROP NOT NULL,
    ALTER COLUMN comment_id DROP NOT NULL;

ALTER TABLE publication_records
    ADD CONSTRAINT publication_records_target_shape CHECK (
        CASE target
            WHEN 'github' THEN pr_number IS NOT NULL
                AND pr_url IS NOT NULL
                AND comment_id IS NOT NULL
            WHEN 'local' THEN pr_number IS NULL
                AND pr_url IS NULL
                AND comment_id IS NULL
        END
    );
