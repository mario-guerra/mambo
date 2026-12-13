//! Persistent intake server (SALSA-2-12 N2): the promoted serve example.
//!
//! Required environment: `MAMBO_OPERATOR_TOKEN`, `MAMBO_REPOSITORY_SLUG`,
//! `MAMBO_REPOSITORY_PATH`, `FACTORY_WRITER_DATABASE_URL`. Optional:
//! `MAMBO_INTAKE_BIND_ADDR` (default 127.0.0.1 — safe), `MAMBO_INTAKE_PORT`
//! (default 3000), `MAMBO_CHECKOUT_REF`, `MAMBO_CONTEXT_BUDGET_BYTES`,
//! `MAMBO_CONFIG_ROOT` (trusted `.lockedfiles` root inside the container).

use std::{
    collections::HashMap,
    env,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository_slug = env::var("MAMBO_REPOSITORY_SLUG")?;
    let repository_path = PathBuf::from(env::var("MAMBO_REPOSITORY_PATH")?);
    let port: u16 = env::var("MAMBO_INTAKE_PORT")
        .unwrap_or_else(|_| "3000".to_owned())
        .parse()?;
    let bind: IpAddr = env::var("MAMBO_INTAKE_BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1".to_owned())
        .parse()?;
    // The runtime must exist before `IntakeState::from_env`: the store's
    // `connect_lazy` spawns a pool maintenance task and panics without a
    // Tokio reactor (E3-08).
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let state = {
        let _runtime_context = runtime.enter();
        intake::IntakeState::from_env(HashMap::from([(repository_slug, repository_path)]))?
    };
    runtime.block_on(intake::serve(state, SocketAddr::new(bind, port)))?;
    Ok(())
}
