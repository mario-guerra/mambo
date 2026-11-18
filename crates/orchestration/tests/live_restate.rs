#[test]
#[ignore = "requires downloading and launching Restate 1.8.1-hotfix.2"]
fn crash_resume_has_no_duplicate_stages_or_terminal_append() {
    let status = std::process::Command::new("bash")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/live-crash-resume.sh"
        ))
        .status()
        .expect("launch live Restate script");
    assert!(status.success());
}
