//! Compile-time package and Git provenance output for the CLI.

use std::process::ExitCode;

use serde_json::json;

const UNKNOWN_GIT_SHA: &str = "unknown";

fn git_sha_or_unknown(git_sha: Option<&str>) -> &str {
    git_sha
        .filter(|sha| !sha.trim().is_empty())
        .unwrap_or(UNKNOWN_GIT_SHA)
}

fn render_human(version: &str, git_sha: Option<&str>) -> String {
    format!("mambo {version} ({})", git_sha_or_unknown(git_sha))
}

fn render_json(version: &str, git_sha: Option<&str>) -> String {
    json!({
        "version": version,
        "git_sha": git_sha_or_unknown(git_sha),
    })
    .to_string()
}

pub(crate) fn version_command(json_output: bool) -> ExitCode {
    let version = env!("CARGO_PKG_VERSION");
    let git_sha = option_env!("MAMBO_BUILD_GIT_SHA");
    let output = if json_output {
        render_json(version, git_sha)
    } else {
        render_human(version, git_sha)
    };

    println!("{output}");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{UNKNOWN_GIT_SHA, git_sha_or_unknown, render_human, render_json};

    #[test]
    fn git_sha_falls_back_for_missing_or_blank_values() {
        assert_eq!(git_sha_or_unknown(None), UNKNOWN_GIT_SHA);
        assert_eq!(git_sha_or_unknown(Some("")), UNKNOWN_GIT_SHA);
        assert_eq!(git_sha_or_unknown(Some(" \t\n ")), UNKNOWN_GIT_SHA);
    }

    #[test]
    fn git_sha_preserves_valid_value() {
        assert_eq!(git_sha_or_unknown(Some("abc123")), "abc123");
    }

    #[test]
    fn human_renderer_contains_version_and_git_sha() {
        let output = render_human("1.2.3", Some("abc123"));

        assert!(output.contains("1.2.3"));
        assert!(output.contains("abc123"));
    }

    #[test]
    fn json_renderer_has_only_the_version_and_git_sha_fields() {
        let output = render_json(env!("CARGO_PKG_VERSION"), Some("abc123"));
        let parsed: Value = serde_json::from_str(&output).expect("JSON renderer must be parseable");
        let object = parsed
            .as_object()
            .expect("JSON renderer must emit an object");

        assert_eq!(object.len(), 2);
        assert!(object.contains_key("version"));
        assert!(object.contains_key("git_sha"));
        assert_eq!(object["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(object["git_sha"], "abc123");
    }
}
