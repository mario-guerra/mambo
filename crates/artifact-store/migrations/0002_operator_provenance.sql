-- SALSA-2-19: admit operator-authored provenance (escalation disposition
-- documents written by `salsa escalation resolve`, SALSA-2-14). Purely
-- widening — existing rows are untouched.
ALTER TABLE artifacts
    DROP CONSTRAINT artifacts_provenance_check,
    ADD CONSTRAINT artifacts_provenance_check
        CHECK (provenance IN ('factory', 'imported-post-hoc', 'operator-authored'));
