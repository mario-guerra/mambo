use crate::config::DomainAllowlist;
use crate::error::SandboxError;
use crate::names::StageIdentity;

/// Render the stage proxy's native policy from the committed template, the
/// resolved allowlist, and the immutable launch identity. The template is
/// the sole translation point from `config/plane-a.toml` to the proxy's
/// native configuration; the rendered output is verified to carry exactly
/// the resolved allowlist, full default-deny, and exact attribution before
/// it is accepted.
pub(crate) fn render_policy(
    template: &str,
    identity: &StageIdentity,
    allowlist: &DomainAllowlist,
    proxy_port: u16,
) -> Result<String, SandboxError> {
    let allowlist_lines = allowlist
        .hosts()
        .iter()
        .map(|host| format!("acl salsa_allowed_dst dstdomain {host}"))
        .collect::<Vec<_>>()
        .join("\n");

    let rendered = template
        .replace("{{request_id}}", &identity.request_id)
        .replace("{{stage_id}}", &identity.stage_id)
        .replace("{{stage_name}}", &identity.stage_name)
        .replace("{{proxy_port}}", &proxy_port.to_string())
        .replace("{{allowlist_lines}}", &allowlist_lines);

    verify_rendered_policy(&rendered, identity, allowlist)?;
    Ok(rendered)
}

fn verify_rendered_policy(
    rendered: &str,
    identity: &StageIdentity,
    allowlist: &DomainAllowlist,
) -> Result<(), SandboxError> {
    if rendered.contains("{{") {
        return Err(SandboxError::ProxyProvisionFailed(
            "rendered policy contains an unsubstituted template token".to_owned(),
        ));
    }
    if !rendered.contains("http_access deny all") {
        return Err(SandboxError::ProxyProvisionFailed(
            "rendered policy is missing the default-deny rule".to_owned(),
        ));
    }
    let destination_rules = rendered
        .lines()
        .filter(|line| {
            line.trim_start()
                .starts_with("acl salsa_allowed_dst dstdomain ")
        })
        .count();
    if destination_rules != allowlist.hosts().len() {
        return Err(SandboxError::ProxyProvisionFailed(format!(
            "rendered policy carries {destination_rules} destination rules, expected {}",
            allowlist.hosts().len()
        )));
    }
    for host in allowlist.hosts() {
        if !rendered.contains(&format!("acl salsa_allowed_dst dstdomain {host}")) {
            return Err(SandboxError::ProxyProvisionFailed(format!(
                "rendered policy is missing allowlisted host {host}"
            )));
        }
    }
    for attribution in [
        format!("request_id={}", identity.request_id),
        format!("stage_id={}", identity.stage_id),
        format!("stage_name={}", identity.stage_name),
    ] {
        if !rendered.contains(&attribution) {
            return Err(SandboxError::ProxyProvisionFailed(format!(
                "rendered policy is missing immutable attribution field {attribution}"
            )));
        }
    }
    if !rendered.contains("access_log ") {
        return Err(SandboxError::ProxyProvisionFailed(
            "rendered policy does not configure the structured policy log".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{allowlist_for, parse_config};
    use std::path::Path;

    const TEMPLATE: &str = include_str!("../../../infra/plane-a/squid-policy.conf.tmpl");

    fn identity() -> StageIdentity {
        StageIdentity::new("req-1", "stage-2", "code").expect("identity")
    }

    fn allowlist() -> DomainAllowlist {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let source = format!(
            r#"
version = "plane-a.v1"
compose_file = "c.yml"
[sandbox_image]
reference = "127.0.0.1:5010/x@sha256:{digest}"
[proxy]
image = "docker.io/ubuntu/squid@sha256:{digest}"
internal_network_prefix = "net"
egress_network = "egress"
host = "proxy"
port = 3128
denial_log_root = "state"
policy_template = "t.tmpl"
[stage_allowlists]
code = ["github.com", "crates.io"]
review = ["host.docker.internal"]
fix = ["github.com"]
test = ["crates.io"]
"#
        );
        let config = parse_config(&source, Path::new("/repo")).expect("config");
        allowlist_for(&config, "code").expect("stage").clone()
    }

    #[test]
    fn renders_exact_allowlist_and_attribution_from_committed_template() {
        let rendered =
            render_policy(TEMPLATE, &identity(), &allowlist(), 3128).expect("rendered policy");
        assert!(rendered.contains("http_port 3128"));
        assert!(rendered.contains("acl salsa_allowed_dst dstdomain github.com"));
        assert!(rendered.contains("acl salsa_allowed_dst dstdomain crates.io"));
        assert!(rendered.contains("http_access deny all"));
        assert!(rendered.contains("request_id=req-1 stage_id=stage-2 stage_name=code"));
        assert!(!rendered.contains("{{"));
    }

    #[test]
    fn committed_template_encodes_no_domains_of_its_own() {
        let rendered =
            render_policy(TEMPLATE, &identity(), &allowlist(), 3128).expect("rendered policy");
        let rules = rendered
            .lines()
            .filter(|line| {
                line.trim_start()
                    .starts_with("acl salsa_allowed_dst dstdomain ")
            })
            .count();
        assert_eq!(
            rules, 2,
            "template must add no destination rules beyond the allowlist"
        );
    }

    #[test]
    fn leftover_token_fails_closed() {
        let template = format!("{TEMPLATE}\n# bogus {{{{unknown_token}}}}\n");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_without_default_deny_fails_closed() {
        let template = TEMPLATE.replace("http_access deny all", "");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_without_attribution_fails_closed() {
        let template = TEMPLATE.replace("request_id={{request_id}}", "request_id=static");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_with_extra_destination_rule_fails_closed() {
        let template = format!("{TEMPLATE}\nacl salsa_allowed_dst dstdomain evil.example\n");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }
}
