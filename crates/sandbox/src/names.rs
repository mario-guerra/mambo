use std::path::{Path, PathBuf};

use crate::error::SandboxError;

/// Immutable launch identity. Rendered into the stage proxy policy and
/// applied as Docker labels on every stage resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageIdentity {
    pub request_id: String,
    pub stage_id: String,
    pub stage_name: String,
}

impl StageIdentity {
    pub(crate) fn new(
        request_id: &str,
        stage_id: &str,
        stage_name: &str,
    ) -> Result<Self, SandboxError> {
        validate_identifier("request_id", request_id)?;
        validate_identifier("stage_id", stage_id)?;
        validate_identifier("stage_name", stage_name)?;
        Ok(Self {
            request_id: request_id.to_owned(),
            stage_id: stage_id.to_owned(),
            stage_name: stage_name.to_owned(),
        })
    }

    pub(crate) fn suffix(&self) -> String {
        format!("{}-{}", self.request_id, self.stage_id)
    }

    pub(crate) fn labels(&self) -> Vec<String> {
        vec![
            format!("salsa.request_id={}", self.request_id),
            format!("salsa.stage_id={}", self.stage_id),
            format!("salsa.stage_name={}", self.stage_name),
            "salsa.plane=linux-container".to_owned(),
        ]
    }
}

/// Deterministic per-stage resource identities (plan §6 data model).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResourceNames {
    pub sandbox_container: String,
    pub proxy_container: String,
    pub network: String,
    pub proxy_state_dir: PathBuf,
}

impl ResourceNames {
    pub(crate) fn derive(
        identity: &StageIdentity,
        internal_network_prefix: &str,
        denial_log_root: &Path,
    ) -> Self {
        let suffix = identity.suffix();
        Self {
            sandbox_container: format!("salsa-plane-a-{suffix}"),
            proxy_container: format!("salsa-plane-a-proxy-{suffix}"),
            network: format!("{internal_network_prefix}-{suffix}"),
            proxy_state_dir: denial_log_root.join(&suffix),
        }
    }
}

/// Identifiers become path components, Docker names, labels, and rendered
/// policy values; validate before any of that. Lowercase alphanumeric plus
/// interior hyphens, max 48 chars — traversal and option injection are
/// structurally impossible.
pub(crate) fn validate_identifier(field: &'static str, value: &str) -> Result<(), SandboxError> {
    let valid = !value.is_empty()
        && value.len() <= 48
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !value.starts_with('-')
        && !value.ends_with('-');
    if valid {
        Ok(())
    } else {
        Err(SandboxError::InvalidIdentifier {
            field,
            value: value.to_owned(),
        })
    }
}

/// A pinned git ref (commit SHA, tag, or fully qualified ref). Rejects
/// anything that could be parsed as a git option or traverse paths.
pub(crate) fn validate_pinned_ref(value: &str) -> Result<(), SandboxError> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c));
    if valid {
        Ok(())
    } else {
        Err(SandboxError::InvalidIdentifier {
            field: "pinned_ref",
            value: value.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_requires_valid_identifiers() {
        assert!(StageIdentity::new("req-1", "stage-2", "code").is_ok());
        for bad in [
            "",
            "Re q",
            "UPPER",
            "a/b",
            "-lead",
            "trail-",
            "a..b",
            &"x".repeat(49),
        ] {
            assert!(
                matches!(
                    StageIdentity::new(bad, "s", "code"),
                    Err(SandboxError::InvalidIdentifier {
                        field: "request_id",
                        ..
                    })
                ),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn resource_names_follow_the_plan_data_model() {
        let identity = StageIdentity::new("req-1", "stage-2", "code").expect("identity");
        let names = ResourceNames::derive(&identity, "salsa-plane-a-net", Path::new("/state"));
        assert_eq!(names.sandbox_container, "salsa-plane-a-req-1-stage-2");
        assert_eq!(names.proxy_container, "salsa-plane-a-proxy-req-1-stage-2");
        assert_eq!(names.network, "salsa-plane-a-net-req-1-stage-2");
        assert_eq!(names.proxy_state_dir, Path::new("/state/req-1-stage-2"));
    }

    #[test]
    fn labels_carry_full_attribution() {
        let identity = StageIdentity::new("req-1", "stage-2", "code").expect("identity");
        assert_eq!(
            identity.labels(),
            vec![
                "salsa.request_id=req-1".to_owned(),
                "salsa.stage_id=stage-2".to_owned(),
                "salsa.stage_name=code".to_owned(),
                "salsa.plane=linux-container".to_owned(),
            ]
        );
    }

    #[test]
    fn pinned_ref_validation() {
        assert!(validate_pinned_ref("0123abc").is_ok());
        assert!(validate_pinned_ref("refs/tags/v1.2.3").is_ok());
        for bad in ["", "-rf", "a..b", "a b", "a;b", &"x".repeat(129)] {
            assert!(
                validate_pinned_ref(bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }
}
