use crate::config::SandboxConfig;
use crate::error::SandboxError;

/// The `x-plane-a` values the Plane A compose file publishes for the
/// single-source conformance check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComposeTopology {
    pub registry_endpoint: String,
    pub sandbox_repository: String,
    pub egress_network: String,
    pub proxy_image: String,
}

/// Extract the `x-plane-a` conformance values from the compose source.
/// Line-oriented on purpose: zero new dependencies, and the keys are
/// unique quoted scalars by construction.
pub(crate) fn parse_compose_topology(source: &str) -> Result<ComposeTopology, SandboxError> {
    let mut registry_endpoint = None;
    let mut sandbox_repository = None;
    let mut egress_network = None;
    let mut proxy_image = None;
    for line in source.lines() {
        let trimmed = line.trim();
        for (key, slot) in [
            ("registry_endpoint", &mut registry_endpoint),
            ("sandbox_repository", &mut sandbox_repository),
            ("egress_network", &mut egress_network),
            ("proxy_image", &mut proxy_image),
        ] {
            if let Some(rest) = trimmed.strip_prefix(&format!("{key}:")) {
                let value = rest.trim().trim_matches('"').to_owned();
                if value.is_empty() {
                    return Err(SandboxError::InvalidConfig(format!(
                        "compose x-plane-a {key} is empty"
                    )));
                }
                if slot.is_some() {
                    return Err(SandboxError::InvalidConfig(format!(
                        "compose declares x-plane-a {key} more than once"
                    )));
                }
                *slot = Some(value);
            }
        }
    }
    let require = |slot: Option<String>, key: &str| {
        slot.ok_or_else(|| {
            SandboxError::InvalidConfig(format!("compose is missing x-plane-a {key}"))
        })
    };
    Ok(ComposeTopology {
        registry_endpoint: require(registry_endpoint, "registry_endpoint")?,
        sandbox_repository: require(sandbox_repository, "sandbox_repository")?,
        egress_network: require(egress_network, "egress_network")?,
        proxy_image: require(proxy_image, "proxy_image")?,
    })
}

/// Reject any disagreement between `config/plane-a.toml` and the compose
/// topology before a single Docker resource is created.
pub(crate) fn check_agreement(
    config: &SandboxConfig,
    topology: &ComposeTopology,
) -> Result<(), SandboxError> {
    if config.sandbox_repository() != topology.sandbox_repository {
        return Err(SandboxError::InvalidConfig(format!(
            "sandbox repository disagreement: config {} vs compose {}",
            config.sandbox_repository(),
            topology.sandbox_repository
        )));
    }
    let endpoint_prefix = format!("{}/", topology.registry_endpoint);
    if !topology.sandbox_repository.starts_with(&endpoint_prefix) {
        return Err(SandboxError::InvalidConfig(format!(
            "sandbox repository {} is not served by the local registry endpoint {}",
            topology.sandbox_repository, topology.registry_endpoint
        )));
    }
    if config.proxy().image != topology.proxy_image {
        return Err(SandboxError::InvalidConfig(format!(
            "proxy image disagreement: config {} vs compose {}",
            config.proxy().image,
            topology.proxy_image
        )));
    }
    if config.proxy().egress_network != topology.egress_network {
        return Err(SandboxError::InvalidConfig(format!(
            "egress network disagreement: config {} vs compose {}",
            config.proxy().egress_network,
            topology.egress_network
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;
    use std::path::Path;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn config() -> SandboxConfig {
        let source = format!(
            r#"
version = "plane-a.v1"
compose_file = "infra/plane-a/docker-compose.yml"
[sandbox_image]
reference = "127.0.0.1:5010/mambo/plane-a-sandbox@sha256:{DIGEST}"
[proxy]
image = "docker.io/ubuntu/squid@sha256:{DIGEST}"
internal_network_prefix = "mambo-plane-a-net"
egress_network = "mambo-plane-a-egress"
host = "proxy"
port = 3128
denial_log_root = ".tmp/plane-a"
policy_template = "infra/plane-a/squid-policy.conf.tmpl"
[stage_allowlists]
code = ["github.com"]
review = ["host.docker.internal"]
fix = ["github.com"]
test = ["crates.io"]
verify = ["crates.io"]
"#
        );
        parse_config(&source, Path::new("/repo")).expect("config")
    }

    fn compose_source() -> String {
        format!(
            r#"x-plane-a:
  registry_endpoint: "127.0.0.1:5010"
  sandbox_repository: "127.0.0.1:5010/mambo/plane-a-sandbox"
  egress_network: "mambo-plane-a-egress"
  proxy_image: "docker.io/ubuntu/squid@sha256:{DIGEST}"
services: {{}}
"#
        )
    }

    #[test]
    fn agreement_passes_when_sources_match() {
        let topology = parse_compose_topology(&compose_source()).expect("topology");
        assert!(check_agreement(&config(), &topology).is_ok());
    }

    #[test]
    fn committed_compose_file_parses() {
        let source = include_str!("../../../infra/plane-a/docker-compose.yml");
        let topology = parse_compose_topology(source).expect("committed compose");
        assert_eq!(topology.registry_endpoint, "127.0.0.1:5010");
        assert!(topology.sandbox_repository.starts_with("127.0.0.1:5010/"));
    }

    #[test]
    fn missing_key_rejects() {
        let source = compose_source().replace("  egress_network: \"mambo-plane-a-egress\"\n", "");
        assert!(matches!(
            parse_compose_topology(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn proxy_image_disagreement_rejects() {
        let source = compose_source().replace("@sha256:0123", "@sha256:ffff");
        let topology = parse_compose_topology(&source).expect("topology");
        assert!(matches!(
            check_agreement(&config(), &topology),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn egress_network_disagreement_rejects() {
        let source = compose_source().replace("mambo-plane-a-egress", "other-net");
        let topology = parse_compose_topology(&source).expect("topology");
        assert!(matches!(
            check_agreement(&config(), &topology),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn repository_outside_local_registry_rejects() {
        let source = compose_source().replace(
            "127.0.0.1:5010/mambo/plane-a-sandbox\"",
            "ghcr.io/mambo/plane-a-sandbox\"",
        );
        let topology = parse_compose_topology(&source).expect("topology");
        assert!(matches!(
            check_agreement(&config(), &topology),
            Err(SandboxError::InvalidConfig(_))
        ));
    }
}
