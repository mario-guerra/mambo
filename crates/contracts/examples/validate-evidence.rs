use std::{env, fs, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: validate-evidence <envelope.json> <request_id>");
        return ExitCode::FAILURE;
    };
    let Some(expected_request_id) = args.next() else {
        eprintln!("usage: validate-evidence <envelope.json> <request_id>");
        return ExitCode::FAILURE;
    };
    if args.next().is_some() {
        eprintln!("usage: validate-evidence <envelope.json> <request_id>");
        return ExitCode::FAILURE;
    }

    let result = (|| -> Result<(), String> {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../contracts/schemas/evidence-envelope.v0.schema.json"
        ))
        .map_err(|error| error.to_string())?;
        let envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        let actual_request_id = envelope
            .get("request_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "envelope has no string request_id".to_owned())?;
        if actual_request_id != expected_request_id {
            return Err(format!(
                "request id mismatch: expected {expected_request_id}, found {actual_request_id}"
            ));
        }
        let validator = jsonschema::validator_for(&schema).map_err(|error| error.to_string())?;
        let errors = validator
            .iter_errors(&envelope)
            .map(|error| error.to_string())
            .collect::<Vec<_>>();
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            println!("PASS: evidence-envelope.v0 valid for request {expected_request_id}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("FAIL: evidence-envelope.v0 invalid: {error}");
            ExitCode::FAILURE
        }
    }
}
