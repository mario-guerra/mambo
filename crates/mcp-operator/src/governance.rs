//! MAMBO-5-09 Part C — tiered authorization for the write surface.
//!
//! Three mechanisms, all fail-closed:
//!
//! 1. **Typed principal.** The server runs only with
//!    `MAMBO_OPERATOR_PRINCIPAL` set to `operator/<name>` (a human) or
//!    `operator-agent/<name>` (an agent). The prefix IS the tier.
//! 2. **Verb policy.** `config/operator-verbs.v1.toml` maps every write
//!    verb to a minimum tier, marks the irreversible ones `confirm`,
//!    and bounds what agents may do at all. The file is re-read on
//!    every write attempt; absent or malformed policy refuses ALL
//!    write verbs while the read surface keeps working.
//! 3. **Confirm token.** Verbs the policy marks `confirm` follow the
//!    two-key pattern: a human principal may act directly, an agent
//!    principal must supply the single-use token the server printed to
//!    its own stderr at startup. A consumed token is immediately
//!    replaced (and the replacement printed to stderr again); token
//!    text never enters any tool output.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

use toml::Value as TomlValue;

/// The exact schema version this loader accepts.
pub const VERB_POLICY_SCHEMA_VERSION: &str = "operator-verbs.v1";

/// The policy-verb key for `publish_run` with `dry_run = false` — the
/// irreversible form carries its own rule.
pub const PUBLISH_RUN_REAL_VERB: &str = "publish_run_real";

/// The policy-verb key for the governed `merge_run` tool (MAMBO-4757-01).
pub const MERGE_RUN_VERB: &str = "merge_run";

// ---------------------------------------------------------------------
// Typed principal.
// ---------------------------------------------------------------------

/// The authority class a typed principal carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// `operator-agent/<name>`: automation under ceilings.
    Agent,
    /// `operator/<name>`: an accountable human.
    Human,
}

impl Tier {
    /// The tier as its policy-file name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Human => "human",
        }
    }

    /// Whether this tier meets `required`.
    #[must_use]
    pub const fn meets(self, required: Self) -> bool {
        matches!(
            (self, required),
            (Self::Human, _) | (Self::Agent, Self::Agent)
        )
    }
}

/// The publication target an agent principal's real (`dry_run = false`)
/// publication addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPublishTarget {
    /// The zero-credential local publication target (ADR-0010).
    Local,
    /// The GitHub target, which opens a draft PR / mints credentials.
    Github,
}

impl AgentPublishTarget {
    /// The target as its CLI/policy spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Github => "github",
        }
    }
}

/// Server-side authorization guard for `Tier::Agent` real publications
/// (MAMBO-4757-01): an agent may execute `publish_run(dry_run = false)`
/// without a confirm token only for `target = "local"` and a run whose
/// recorded risk tier is `T0`, `T1`, or `T2`. `github` targets, `T3`
/// runs, and any other/absent recorded tier refuse regardless of what
/// `config/operator-verbs.v1.toml` permits, so a policy edit cannot widen
/// the agent's reach past the bounded local golden path.
///
/// # Errors
/// Returns the refusal diagnostic naming why the agent is not authorized.
pub fn authorize_agent_real_publish(
    target: AgentPublishTarget,
    recorded_risk_tier: Option<&str>,
) -> Result<(), String> {
    if target != AgentPublishTarget::Local {
        return Err(format!(
            "publish_run with dry_run = false for an agent principal is permitted only for \
             target = \"local\"; target = {:?} requires human tier",
            target.as_str()
        ));
    }
    match recorded_risk_tier {
        Some("T0" | "T1" | "T2") => Ok(()),
        Some("T3") => Err(
            "publish_run with dry_run = false for an agent principal is refused \
                           for a T3 run (recorded risk tier T3); T3 requires human tier"
                .to_owned(),
        ),
        Some(other) => Err(format!(
            "publish_run with dry_run = false for an agent principal requires a recorded \
             risk tier in T0-T2; recorded risk tier {other:?} is not permitted"
        )),
        None => Err(
            "publish_run with dry_run = false for an agent principal requires a \
                     run with a recorded risk tier in T0-T2; none is recorded"
                .to_owned(),
        ),
    }
}

/// The server's acting principal: canonical id plus derived tier.
#[derive(Debug, Clone)]
pub struct OperatorPrincipal {
    /// The canonical `kind/name` id, recorded on every write attempt.
    pub id: String,
    /// The tier the id's kind prefix carries.
    pub tier: Tier,
}

/// Parses and types `MAMBO_OPERATOR_PRINCIPAL`. Only the two operator
/// kinds are acceptable here: services, pipeline agents, and policy
/// engines are not operator surfaces.
pub fn parse_principal(raw: &str) -> Result<OperatorPrincipal, String> {
    let raw = raw.trim();
    if !identity::is_principal(raw) {
        return Err(format!(
            "MAMBO_OPERATOR_PRINCIPAL {raw:?} is not a canonical principal \
             (expected operator/<name> or operator-agent/<name>)"
        ));
    }
    let tier = match raw.split_once('/') {
        Some(("operator", _)) => Tier::Human,
        Some(("operator-agent", _)) => Tier::Agent,
        _ => {
            return Err(format!(
                "MAMBO_OPERATOR_PRINCIPAL {raw:?} is not an operator principal \
                 (expected operator/<name> or operator-agent/<name>)"
            ));
        }
    };
    Ok(OperatorPrincipal {
        id: raw.to_owned(),
        tier,
    })
}

// ---------------------------------------------------------------------
// Verb policy (operator-verbs.v1), fail-closed.
// ---------------------------------------------------------------------

/// One verb's authorization rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerbRule {
    /// The minimum tier that may exercise the verb without a token.
    pub min_tier: Tier,
    /// Two-key verbs: a human acts directly; an agent needs the
    /// single-use confirm token.
    pub confirm: bool,
}

/// The numeric and boolean ceilings on `operator-agent/*` principals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentCeilings {
    /// Most review-loop grants one call may attach.
    pub max_review_loop_grants: u32,
    /// Most `resolve_escalation` acceptances per UTC day.
    pub max_accepted_escalations_per_utc_day: i64,
    /// Whether `publish_run` with `dry_run = false` is reachable at all
    /// (the confirm token is still required when it is).
    pub allow_real_publish: bool,
}

/// The loaded verb policy: per-verb rules plus agent ceilings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbPolicy {
    rules: BTreeMap<String, VerbRule>,
    /// The ceilings every agent-tier call is checked against.
    pub agent_ceilings: AgentCeilings,
}

impl VerbPolicy {
    /// Loads and strictly validates the policy file. Every error is a
    /// refusal of the whole write surface — no partial or defaulted
    /// policy ever exists.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            format!(
                "operator verb policy {} is not readable: {error}",
                path.display()
            )
        })?;
        Self::from_toml_str(&text)
            .map_err(|error| format!("operator verb policy {} : {error}", path.display()))
    }

    /// Parses the policy document, rejecting unknown keys, missing
    /// sections, and out-of-range values.
    pub fn from_toml_str(text: &str) -> Result<Self, String> {
        let document: TomlValue = toml::from_str(text).map_err(|error| error.to_string())?;
        let table = document.as_table().ok_or("document must be a table")?;
        for key in table.keys() {
            if !matches!(key.as_str(), "schema_version" | "verbs" | "agent_ceilings") {
                return Err(format!("unknown top-level key {key:?}"));
            }
        }
        let version = table
            .get("schema_version")
            .and_then(TomlValue::as_str)
            .ok_or("schema_version must be a string")?;
        if version != VERB_POLICY_SCHEMA_VERSION {
            return Err(format!(
                "schema_version {version:?} is not {VERB_POLICY_SCHEMA_VERSION:?}"
            ));
        }
        let verbs = table
            .get("verbs")
            .and_then(TomlValue::as_table)
            .ok_or("[verbs] table is required")?;
        let mut rules = BTreeMap::new();
        for (verb, entry) in verbs {
            let entry = entry
                .as_table()
                .ok_or_else(|| format!("verbs.{verb} must be a table"))?;
            for key in entry.keys() {
                if !matches!(key.as_str(), "min_tier" | "confirm") {
                    return Err(format!("verbs.{verb} has unknown key {key:?}"));
                }
            }
            let min_tier = match entry.get("min_tier").and_then(TomlValue::as_str) {
                Some("agent") => Tier::Agent,
                Some("human") => Tier::Human,
                Some(other) => {
                    return Err(format!(
                        "verbs.{verb}.min_tier {other:?} must be \"agent\" or \"human\""
                    ));
                }
                None => return Err(format!("verbs.{verb}.min_tier is required")),
            };
            let confirm = entry
                .get("confirm")
                .and_then(TomlValue::as_bool)
                .ok_or_else(|| format!("verbs.{verb}.confirm must be a boolean"))?;
            rules.insert(verb.clone(), VerbRule { min_tier, confirm });
        }
        let ceilings = table
            .get("agent_ceilings")
            .and_then(TomlValue::as_table)
            .ok_or("[agent_ceilings] table is required")?;
        for key in ceilings.keys() {
            if !matches!(
                key.as_str(),
                "max_review_loop_grants"
                    | "max_accepted_escalations_per_utc_day"
                    | "allow_real_publish"
            ) {
                return Err(format!("agent_ceilings has unknown key {key:?}"));
            }
        }
        let grants = ceilings
            .get("max_review_loop_grants")
            .and_then(TomlValue::as_integer)
            .ok_or("agent_ceilings.max_review_loop_grants must be an integer")?;
        let grants = u32::try_from(grants)
            .map_err(|_| "agent_ceilings.max_review_loop_grants must be non-negative".to_owned())?;
        let acceptances = ceilings
            .get("max_accepted_escalations_per_utc_day")
            .and_then(TomlValue::as_integer)
            .ok_or("agent_ceilings.max_accepted_escalations_per_utc_day must be an integer")?;
        if acceptances < 0 {
            return Err(
                "agent_ceilings.max_accepted_escalations_per_utc_day must be non-negative"
                    .to_owned(),
            );
        }
        let allow_real_publish = ceilings
            .get("allow_real_publish")
            .and_then(TomlValue::as_bool)
            .ok_or("agent_ceilings.allow_real_publish must be a boolean")?;
        Ok(Self {
            rules,
            agent_ceilings: AgentCeilings {
                max_review_loop_grants: grants,
                max_accepted_escalations_per_utc_day: acceptances,
                allow_real_publish,
            },
        })
    }

    /// The rule for one verb; a verb the policy does not name refuses.
    pub fn rule(&self, verb: &str) -> Result<VerbRule, String> {
        self.rules.get(verb).copied().ok_or_else(|| {
            format!("the operator verb policy declares no rule for {verb:?}; refusing")
        })
    }
}

// ---------------------------------------------------------------------
// Single-use confirm token.
// ---------------------------------------------------------------------

/// The single-use confirm token (two-key pattern). The current value
/// lives only in server memory and on the server's own stderr; a
/// successful use replaces it immediately.
pub struct ConfirmToken {
    current: Mutex<String>,
}

impl ConfirmToken {
    /// Mints the initial token and prints it to the server's stderr.
    pub fn mint() -> Result<Self, String> {
        let token = random_hex_token()?;
        announce(&token);
        Ok(Self {
            current: Mutex::new(token),
        })
    }

    /// Attempts to consume the token. On a match the token rotates
    /// (single use) and the replacement is printed to stderr; on a
    /// mismatch nothing changes.
    pub fn consume(&self, supplied: &str) -> bool {
        let mut current = self.current.lock().expect("confirm token lock");
        if !constant_time_eq(current.as_bytes(), supplied.as_bytes()) {
            return false;
        }
        match random_hex_token() {
            Ok(next) => {
                announce(&next);
                *current = next;
            }
            Err(_) => {
                // Fail closed: with no randomness available the consumed
                // token is retired without a successor, so no further
                // confirm-verb call can succeed.
                *current = String::new();
            }
        }
        true
    }

    /// The current token, for the host process that owns this server
    /// in-process (the integration harness). This is a Rust API on the
    /// struct — no MCP tool exposes it, so a connected client can never
    /// reach it.
    #[must_use]
    pub fn peek(&self) -> String {
        self.current.lock().expect("confirm token lock").clone()
    }
}

/// Prints a confirm token to the server's own stderr — the one channel
/// the launching human sees and a connected MCP client does not.
fn announce(token: &str) {
    eprintln!(
        "mcp-operator: single-use confirm token for confirm-marked verbs: {token} \
         (hand it to the agent only to approve one irreversible action)"
    );
}

/// 16 bytes from the operating system's randomness device as 32 hex
/// characters. No new dependency: `/dev/urandom` is the contract on
/// every platform this factory runs on.
fn random_hex_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    let mut source = std::fs::File::open("/dev/urandom")
        .map_err(|error| format!("cannot open /dev/urandom: {error}"))?;
    source
        .read_exact(&mut bytes)
        .map_err(|error| format!("cannot read /dev/urandom: {error}"))?;
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        write!(out, "{byte:02x}").expect("hex into string");
    }
    Ok(out)
}

/// Length-safe constant-shape comparison: every byte is examined.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() || left.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

// ---------------------------------------------------------------------
// Rationale validation.
// ---------------------------------------------------------------------

/// The minimum substantive length of a disposition or kill rationale,
/// after trimming.
const RATIONALE_MINIMUM_CHARS: usize = 20;

/// Placeholder bodies that are never an accountable rationale, compared
/// case-insensitively against the whole trimmed text.
const RATIONALE_PLACEHOLDERS: [&str; 8] = [
    "todo",
    "tbd",
    "n/a",
    "na",
    "none",
    "placeholder",
    "xxx",
    "wip",
];

/// Refuses empty or placeholder rationale bodies (MAMBO-5-09 §2.5): a
/// disposition is an accountable document, not a checkbox. Deterministic
/// and intentionally stricter than the CLI's file-based path, where the
/// operator authored a document by hand.
pub fn validate_rationale(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("rationale_markdown must not be empty".to_owned());
    }
    let lowered = trimmed.to_lowercase();
    let stripped: String = lowered
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '/')
        .collect();
    if RATIONALE_PLACEHOLDERS
        .iter()
        .any(|placeholder| stripped == *placeholder)
    {
        return Err(format!(
            "rationale_markdown {trimmed:?} is a placeholder, not an accountable rationale"
        ));
    }
    if trimmed.chars().count() < RATIONALE_MINIMUM_CHARS {
        return Err(format!(
            "rationale_markdown must carry at least {RATIONALE_MINIMUM_CHARS} characters \
             of substantive reasoning; got {trimmed:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD_POLICY: &str = r#"
schema_version = "operator-verbs.v1"

[verbs.submit_work]
min_tier = "agent"
confirm = false

[verbs.kill_run]
min_tier = "human"
confirm = true

[agent_ceilings]
max_review_loop_grants = 2
max_accepted_escalations_per_utc_day = 5
allow_real_publish = true
"#;

    #[test]
    fn principals_are_typed_by_their_kind_prefix() {
        let human = parse_principal("operator/mario").expect("human principal");
        assert_eq!(human.tier, Tier::Human);
        let agent = parse_principal("operator-agent/triage-bot").expect("agent principal");
        assert_eq!(agent.tier, Tier::Agent);
        for invalid in [
            "",
            "mario",
            "agent/builder",
            "service/orchestrator",
            "operator/",
            "Operator/mario",
            "operator/mario/extra",
        ] {
            assert!(parse_principal(invalid).is_err(), "{invalid:?} must refuse");
        }
    }

    #[test]
    fn tiers_order_human_above_agent() {
        assert!(Tier::Human.meets(Tier::Human));
        assert!(Tier::Human.meets(Tier::Agent));
        assert!(Tier::Agent.meets(Tier::Agent));
        assert!(!Tier::Agent.meets(Tier::Human));
    }

    #[test]
    fn policy_parses_rules_and_ceilings() {
        let policy = VerbPolicy::from_toml_str(GOOD_POLICY).expect("valid policy");
        let submit = policy.rule("submit_work").expect("submit rule");
        assert_eq!(submit.min_tier, Tier::Agent);
        assert!(!submit.confirm);
        let kill = policy.rule("kill_run").expect("kill rule");
        assert_eq!(kill.min_tier, Tier::Human);
        assert!(kill.confirm);
        assert_eq!(policy.agent_ceilings.max_review_loop_grants, 2);
        assert_eq!(
            policy.agent_ceilings.max_accepted_escalations_per_utc_day,
            5
        );
        assert!(policy.agent_ceilings.allow_real_publish);
        assert!(policy.rule("unlisted_verb").is_err());
    }

    #[test]
    fn malformed_policies_fail_closed() {
        for (label, text) in [
            ("not toml", "not toml at all ::"),
            (
                "wrong version",
                &GOOD_POLICY.replace("operator-verbs.v1", "operator-verbs.v2"),
            ),
            (
                "missing ceilings",
                &GOOD_POLICY.replace("[agent_ceilings]", "[other]"),
            ),
            ("bad tier", &GOOD_POLICY.replace("\"human\"", "\"root\"")),
            (
                "unknown verb key",
                &GOOD_POLICY.replace("confirm = true", "confirms = true"),
            ),
            (
                "negative ceiling",
                &GOOD_POLICY.replace("max_review_loop_grants = 2", "max_review_loop_grants = -1"),
            ),
        ] {
            assert!(
                VerbPolicy::from_toml_str(text).is_err(),
                "{label} must refuse"
            );
        }
    }

    #[test]
    fn missing_policy_file_fails_closed() {
        let error = VerbPolicy::load(Path::new("/nonexistent/operator-verbs.v1.toml"))
            .expect_err("missing file refuses");
        assert!(error.contains("not readable"), "{error}");
    }

    #[test]
    fn the_shipped_default_policy_is_loadable_and_two_keyed() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/operator-verbs.v1.toml");
        let policy = VerbPolicy::load(&path).expect("shipped policy loads");
        for verb in [
            "submit_work",
            "ratify_prd",
            "ratify_dag",
            "retry_program_rework",
            "dispatch_execution",
            "retry_execution",
            "resolve_escalation",
            "publish_run",
        ] {
            let rule = policy.rule(verb).expect("rule exists");
            assert_eq!(rule.min_tier, Tier::Agent, "{verb} is agent-reachable");
            assert!(!rule.confirm, "{verb} needs no token");
        }
        // MAMBO-4757-01: Foreman's governed merge and the bounded local
        // real publish are agent-reachable without a token; the Rust
        // guardrails (not this file) own the local/T0-T2 bounds.
        for verb in [MERGE_RUN_VERB, PUBLISH_RUN_REAL_VERB] {
            let rule = policy.rule(verb).expect("rule exists");
            assert_eq!(rule.min_tier, Tier::Agent, "{verb} is agent-reachable");
            assert!(!rule.confirm, "{verb} needs no token");
        }
        assert!(
            policy.agent_ceilings.allow_real_publish,
            "real publication stays permitted by the agent ceiling"
        );
        let budget = policy
            .rule("submit_work_budget")
            .expect("budgeted submit rule exists");
        assert_eq!(budget.min_tier, Tier::Human);
        assert!(
            !budget.confirm,
            "budget authorization is audited and reversible before dispatch"
        );
        let kill = policy.rule("kill_run").expect("kill rule exists");
        assert_eq!(kill.min_tier, Tier::Human, "kill_run is human-tier");
        assert!(kill.confirm, "kill_run is two-keyed");
    }

    #[test]
    fn agent_real_publish_guard_is_bounded_to_local_t0_t2() {
        for tier in ["T0", "T1", "T2"] {
            assert!(
                authorize_agent_real_publish(AgentPublishTarget::Local, Some(tier)).is_ok(),
                "{tier} local publication is permitted for agents"
            );
        }
        let t3 = authorize_agent_real_publish(AgentPublishTarget::Local, Some("T3"))
            .expect_err("T3 must refuse for an agent");
        assert!(t3.contains("T3"), "{t3}");
        let unknown = authorize_agent_real_publish(AgentPublishTarget::Local, Some("unknown"))
            .expect_err("an unrecognized tier must refuse");
        assert!(unknown.contains("unknown"), "{unknown}");
        authorize_agent_real_publish(AgentPublishTarget::Local, None)
            .expect_err("a missing recorded tier must refuse");
        for tier in ["T0", "T1", "T2", "T3"] {
            let github = authorize_agent_real_publish(AgentPublishTarget::Github, Some(tier))
                .expect_err("github must refuse for an agent at any tier");
            assert!(github.contains("github"), "{github}");
        }
        let github_none = authorize_agent_real_publish(AgentPublishTarget::Github, None)
            .expect_err("github must refuse before a tier is read");
        assert!(github_none.contains("github"), "{github_none}");
    }

    #[test]
    fn confirm_token_is_single_use_and_rotates() {
        let token = ConfirmToken::mint().expect("mint");
        let first = token.peek();
        assert_eq!(first.len(), 32);
        assert!(!token.consume("wrong"), "wrong value never consumes");
        assert_eq!(token.peek(), first, "a failed attempt changes nothing");
        assert!(token.consume(&first), "the printed value consumes once");
        let second = token.peek();
        assert_ne!(second, first, "a consumed token rotates");
        assert!(!token.consume(&first), "a consumed token cannot replay");
        assert!(token.consume(&second), "the rotated value is live");
    }

    #[test]
    fn rationale_validation_refuses_empty_and_placeholder_bodies() {
        for invalid in [
            "",
            "   ",
            "todo",
            "TBD",
            "n/a",
            "N/A.",
            "placeholder",
            "ok!",
            "short",
        ] {
            assert!(
                validate_rationale(invalid).is_err(),
                "{invalid:?} must refuse"
            );
        }
        validate_rationale(
            "The tooling defect is environmental: the sandbox image lacked git; re-arm is safe.",
        )
        .expect("substantive rationale passes");
    }
}
