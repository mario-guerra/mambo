CREATE TABLE model_gateway_attribution (
    invocation_id BIGSERIAL PRIMARY KEY,
    request_id TEXT NOT NULL,
    stage_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    input_tokens BIGINT NOT NULL CHECK (input_tokens >= 0),
    cached_input_tokens BIGINT CHECK (cached_input_tokens >= 0),
    output_tokens BIGINT NOT NULL CHECK (output_tokens >= 0),
    cost_usd DOUBLE PRECISION NOT NULL CHECK (cost_usd >= 0),
    accounting_class TEXT NOT NULL CHECK (accounting_class = 'gateway-metered'),
    routing_table_version TEXT NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE model_gateway_input_artifact_attribution (
    invocation_id BIGINT NOT NULL REFERENCES model_gateway_attribution(invocation_id),
    artifact_id TEXT NOT NULL,
    input_tokens BIGINT NOT NULL CHECK (input_tokens >= 0),
    PRIMARY KEY (invocation_id, artifact_id)
);

REVOKE ALL ON model_gateway_attribution,
    model_gateway_input_artifact_attribution FROM PUBLIC;
GRANT SELECT, INSERT ON model_gateway_attribution,
    model_gateway_input_artifact_attribution TO factory_writer;
GRANT USAGE, SELECT ON SEQUENCE model_gateway_attribution_invocation_id_seq TO factory_writer;
