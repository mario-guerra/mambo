use std::error::Error;

use contracts::{RiskTier, StageName};
use evidence::telemetry::{RequestId, RequestReference, StageId, StageReference, Telemetry};

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let telemetry = Telemetry::init_otlp("http://127.0.0.1:4318/v1/traces")?;
    let request_id = RequestId::from_bytes([
        0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x11,
    ])
    .expect("smoke request id is UUIDv7");
    let request = RequestReference::new(request_id, Some(RiskTier::T0));
    {
        let workflow = telemetry.workflow_span(&request);
        for (stage_id, name, suffix) in [
            (
                [
                    0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
                    0x00, 0x00, 0x12,
                ],
                StageName::IntakeClassify,
                "12",
            ),
            (
                [
                    0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
                    0x00, 0x00, 0x13,
                ],
                StageName::Architect,
                "13",
            ),
        ] {
            let id = StageId::from_bytes(stage_id).expect("smoke stage id is UUIDv7");
            let stage = StageReference::new(id, name);
            let _span = telemetry.stage_span(&workflow, &request, &stage);
            println!("emitted smoke stage {suffix}");
        }
    }
    telemetry.flush()?;
    println!("request trace flushed to http://127.0.0.1:16686");
    telemetry.shutdown()?;
    Ok(())
}
