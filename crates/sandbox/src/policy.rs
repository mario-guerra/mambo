use crate::config::{DomainAllowlist, GatewayEndpoint};
use crate::error::SandboxError;
use crate::names::StageIdentity;

/// The gateway access rules rendered into `{{gateway_access_lines}}` for a
/// stage that holds a facade lease (SALSA-2-21): plain HTTP to exactly one
/// `host:port`, with CONNECT to that port explicitly denied first. Placed
/// before `http_access deny !mambo_safe_ports` by the template so the
/// facade's ephemeral port is reachable; every other destination on that
/// port still falls through to the default-deny rules.
fn gateway_access_lines(gateway: &GatewayEndpoint) -> [String; 4] {
    [
        format!("acl mambo_gateway_dst dstdomain {}", gateway.host()),
        format!("acl mambo_gateway_port port {}", gateway.port()),
        "http_access deny mambo_connect mambo_gateway_port".to_owned(),
        "http_access allow mambo_gateway_dst mambo_gateway_port".to_owned(),
    ]
}

/// Render the stage proxy's native policy from the committed template, the
/// resolved allowlist, the immutable launch identity, and — for stages
/// that hold a facade lease — the gateway endpoint. The template is
/// the sole translation point from `config/plane-a.toml` to the proxy's
/// native configuration; the rendered output is verified to carry exactly
/// the resolved allowlist, exactly the requested gateway rules (none when
/// no endpoint was requested), full default-deny, and exact attribution
/// before it is accepted. Without a gateway endpoint the token renders to
/// nothing, leaving the output byte-identical to the pre-gateway render.
pub(crate) fn render_policy(
    template: &str,
    identity: &StageIdentity,
    allowlist: &DomainAllowlist,
    proxy_port: u16,
    gateway: Option<&GatewayEndpoint>,
) -> Result<String, SandboxError> {
    let allowlist_lines = allowlist
        .hosts()
        .iter()
        .map(|host| format!("acl mambo_allowed_dst dstdomain {host}"))
        .collect::<Vec<_>>()
        .join("\n");

    let rendered = template
        .replace("{{request_id}}", &identity.request_id)
        .replace("{{stage_id}}", &identity.stage_id)
        .replace("{{stage_name}}", &identity.stage_name)
        .replace("{{proxy_port}}", &proxy_port.to_string())
        .replace("{{allowlist_lines}}", &allowlist_lines);
    let rendered = match gateway {
        Some(gateway) => rendered.replace(
            "{{gateway_access_lines}}",
            &gateway_access_lines(gateway).join("\n"),
        ),
        // Remove the token line entirely: the no-lease render stays
        // byte-identical to the pre-gateway template's output.
        None => rendered.replace("{{gateway_access_lines}}\n", ""),
    };

    verify_rendered_policy(&rendered, identity, allowlist, gateway)?;
    Ok(rendered)
}

fn verify_rendered_policy(
    rendered: &str,
    identity: &StageIdentity,
    allowlist: &DomainAllowlist,
    gateway: Option<&GatewayEndpoint>,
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
                .starts_with("acl mambo_allowed_dst dstdomain ")
        })
        .count();
    if destination_rules != allowlist.hosts().len() {
        return Err(SandboxError::ProxyProvisionFailed(format!(
            "rendered policy carries {destination_rules} destination rules, expected {}",
            allowlist.hosts().len()
        )));
    }
    for host in allowlist.hosts() {
        if !rendered.contains(&format!("acl mambo_allowed_dst dstdomain {host}")) {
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
    verify_gateway_rules(rendered, gateway)?;
    Ok(())
}

/// Fail-closed gateway-rule verification (SALSA-2-21): the rendered policy
/// must carry exactly the requested gateway rules — no rules when no
/// endpoint was requested, the exact four-line block (CONNECT denied
/// before the single host:port allow) when one was, and the allow must
/// precede the `deny !mambo_safe_ports` port gate or the facade port stays
/// unreachable.
fn verify_gateway_rules(
    rendered: &str,
    gateway: Option<&GatewayEndpoint>,
) -> Result<(), SandboxError> {
    let lines: Vec<&str> = rendered.lines().map(str::trim).collect();
    let gateway_lines: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.contains("mambo_gateway"))
        .collect();
    match gateway {
        None => {
            if !gateway_lines.is_empty() {
                return Err(SandboxError::ProxyProvisionFailed(
                    "rendered policy carries gateway rules although no gateway endpoint was \
                     requested"
                        .to_owned(),
                ));
            }
        }
        Some(gateway) => {
            let expected = gateway_access_lines(gateway);
            if gateway_lines != expected {
                return Err(SandboxError::ProxyProvisionFailed(format!(
                    "rendered gateway rules disagree with the requested endpoint {}:{}",
                    gateway.host(),
                    gateway.port()
                )));
            }
            let allow = lines
                .iter()
                .position(|line| *line == "http_access allow mambo_gateway_dst mambo_gateway_port");
            let port_gate = lines
                .iter()
                .position(|line| *line == "http_access deny !mambo_safe_ports");
            match (allow, port_gate) {
                (Some(allow), Some(port_gate)) if allow < port_gate => {}
                _ => {
                    return Err(SandboxError::ProxyProvisionFailed(
                        "gateway allow rule must precede the safe-ports deny".to_owned(),
                    ));
                }
            }
        }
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
verify = ["crates.io"]
"#
        );
        let config = parse_config(&source, Path::new("/repo")).expect("config");
        allowlist_for(&config, "code").expect("stage").clone()
    }

    #[test]
    fn renders_exact_allowlist_and_attribution_from_committed_template() {
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, None)
            .expect("rendered policy");
        assert!(rendered.contains("http_port 3128"));
        assert!(rendered.contains("acl mambo_allowed_dst dstdomain github.com"));
        assert!(rendered.contains("acl mambo_allowed_dst dstdomain crates.io"));
        assert!(rendered.contains("http_access deny all"));
        assert!(rendered.contains("request_id=req-1 stage_id=stage-2 stage_name=code"));
        assert!(!rendered.contains("{{"));
    }

    #[test]
    fn committed_template_encodes_no_domains_of_its_own() {
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, None)
            .expect("rendered policy");
        let rules = rendered
            .lines()
            .filter(|line| {
                line.trim_start()
                    .starts_with("acl mambo_allowed_dst dstdomain ")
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
            render_policy(&template, &identity(), &allowlist(), 3128, None),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_without_default_deny_fails_closed() {
        let template = TEMPLATE.replace("http_access deny all", "");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128, None),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_without_attribution_fails_closed() {
        let template = TEMPLATE.replace("request_id={{request_id}}", "request_id=static");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128, None),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    #[test]
    fn template_with_extra_destination_rule_fails_closed() {
        let template = format!("{TEMPLATE}\nacl mambo_allowed_dst dstdomain evil.example\n");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128, None),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    fn gateway() -> GatewayEndpoint {
        GatewayEndpoint::new("host.docker.internal", 43117).expect("gateway endpoint")
    }

    // AC2(i): with a gateway endpoint the rendered policy allows plain
    // HTTP to exactly that host:port.
    #[test]
    fn gateway_endpoint_renders_single_host_port_allow() {
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, Some(&gateway()))
            .expect("rendered policy");
        assert!(rendered.contains("acl mambo_gateway_dst dstdomain host.docker.internal"));
        assert!(rendered.contains("acl mambo_gateway_port port 43117"));
        assert!(rendered.contains("http_access allow mambo_gateway_dst mambo_gateway_port"));
        assert!(!rendered.contains("{{"));
    }

    // AC2(i): the gateway allow precedes the safe-ports deny — otherwise
    // the ephemeral facade port would be rejected before the allow.
    #[test]
    fn gateway_allow_precedes_safe_ports_deny() {
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, Some(&gateway()))
            .expect("rendered policy");
        let allow = rendered
            .find("http_access allow mambo_gateway_dst mambo_gateway_port")
            .expect("gateway allow present");
        let port_gate = rendered
            .find("http_access deny !mambo_safe_ports")
            .expect("safe-ports deny present");
        assert!(
            allow < port_gate,
            "gateway allow must precede the port gate"
        );
    }

    // AC2(ii): CONNECT to the gateway port is denied before the allow; the
    // facade speaks plain HTTP only, so tunnelling to it is never allowed.
    #[test]
    fn gateway_port_denies_connect_before_allowing_plain_http() {
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, Some(&gateway()))
            .expect("rendered policy");
        let deny_connect = rendered
            .find("http_access deny mambo_connect mambo_gateway_port")
            .expect("gateway CONNECT deny present");
        let allow = rendered
            .find("http_access allow mambo_gateway_dst mambo_gateway_port")
            .expect("gateway allow present");
        assert!(
            deny_connect < allow,
            "CONNECT deny must precede the gateway allow"
        );
    }

    // AC2(iii): without a gateway endpoint the render is byte-identical to
    // the pre-gateway template's output for the same inputs.
    #[test]
    fn no_gateway_render_is_byte_identical_to_pre_gateway_output() {
        let pre_gateway_template = TEMPLATE.replace("{{gateway_access_lines}}\n", "");
        assert!(
            !pre_gateway_template.contains("gateway"),
            "pre-gateway template reconstruction must carry no gateway content"
        );
        let with_token = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, None)
            .expect("rendered policy");
        let without_token =
            render_policy(&pre_gateway_template, &identity(), &allowlist(), 3128, None)
                .expect("rendered policy");
        assert_eq!(with_token, without_token);
        assert!(!with_token.contains("mambo_gateway"));
    }

    // A template that lost the gateway token cannot silently drop the
    // requested gateway rules: render fails closed.
    #[test]
    fn missing_gateway_token_with_endpoint_fails_closed() {
        let template = TEMPLATE.replace("{{gateway_access_lines}}\n", "");
        assert!(matches!(
            render_policy(&template, &identity(), &allowlist(), 3128, Some(&gateway())),
            Err(SandboxError::ProxyProvisionFailed(_))
        ));
    }

    /// AC2(iv): the gateway-bearing rendered policy passes the proxy's
    /// native validation (`squid -k parse`) in the pinned proxy image.
    /// `#[ignore]`d: requires Docker. Run with:
    /// `cargo test -p sandbox gateway_policy_passes_squid_parse -- --ignored --nocapture`
    #[test]
    #[ignore = "requires Docker and the pinned proxy image"]
    fn gateway_policy_passes_squid_parse() {
        let committed = include_str!("../../../config/plane-a.toml");
        let config = parse_config(committed, Path::new("/repo")).expect("committed config parses");
        let rendered = render_policy(TEMPLATE, &identity(), &allowlist(), 3128, Some(&gateway()))
            .expect("rendered policy");
        let dir =
            std::env::temp_dir().join(format!("mambo-2-21-squid-parse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("squid.conf");
        std::fs::write(&path, &rendered).expect("write rendered policy");
        let output = std::process::Command::new("docker")
            .args(["run", "--rm", "--entrypoint", "squid", "-v"])
            .arg(format!("{}:/etc/squid/rendered.conf:ro", path.display()))
            .arg(&config.proxy().image)
            .args(["-k", "parse", "-f", "/etc/squid/rendered.conf"])
            .output()
            .expect("run squid -k parse");
        let stderr = String::from_utf8_lossy(&output.stderr);
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            output.status.success(),
            "squid -k parse must accept the gateway-bearing policy:\n{stderr}"
        );
    }
}
