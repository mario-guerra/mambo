use std::{collections::HashMap, env, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository_slug = env::var("SALSA_REPOSITORY_SLUG")?;
    let repository_path = PathBuf::from(env::var("SALSA_REPOSITORY_PATH")?);
    let port = env::var("SALSA_INTAKE_PORT")
        .unwrap_or_else(|_| "3000".to_owned())
        .parse()?;
    let state = intake::IntakeState::from_env(HashMap::from([(repository_slug, repository_path)]))?;

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(intake::serve_loopback(state, port))?;
    Ok(())
}
