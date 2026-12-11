//! The MAMBO static identity model (SALSA-2-06, defect 6): a versioned,
//! reviewable configuration file (`config/identity.v1.toml`) declaring
//! principals, roles, and role→action grants over a closed action
//! vocabulary, loaded fail-closed into an immutable in-memory
//! [`IdentityPolicy`].
//!
//! At n=1 this verifies *role membership*, never cryptographic identity —
//! the authn cut is recorded in `docs/enterprise-gap-ledger.md`. There is
//! no default-allow path anywhere: an unknown principal, an unknown
//! action, or any malformed configuration refuses.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error as StdError,
    fmt,
    path::Path,
};

/// The closed action vocabulary. Unknown action names fail configuration
/// loading; there is no catch-all action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
    Approve,
    Revoke,
    ResolveEscalation,
    Dispatch,
    AppendEvidence,
    OpenPr,
}

impl Action {
    /// The canonical configuration spelling of this action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Revoke => "revoke",
            Self::ResolveEscalation => "resolve-escalation",
            Self::Dispatch => "dispatch",
            Self::AppendEvidence => "append-evidence",
            Self::OpenPr => "open-pr",
        }
    }

    /// Parses a configuration action name; anything outside the closed
    /// vocabulary is `None` (the loader fails closed on it).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "approve" => Some(Self::Approve),
            "revoke" => Some(Self::Revoke),
            "resolve-escalation" => Some(Self::ResolveEscalation),
            "dispatch" => Some(Self::Dispatch),
            "append-evidence" => Some(Self::AppendEvidence),
            "open-pr" => Some(Self::OpenPr),
            _ => None,
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The closed principal kinds. A principal's `kind` must equal the prefix
/// of its canonical `kind/name` id; a mismatch is a load error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrincipalKind {
    Operator,
    /// An autonomous operator surface (MAMBO-5-09): subject to the verb
    /// policy's agent-tier ceilings rather than human authority.
    OperatorAgent,
    Service,
    Agent,
    /// A policy engine acting as the accountable grantor for decisions the
    /// policy of record delegates to automation (risk-tiers.v0: plan
    /// approval is Auto for tiers T0-T2).
    Policy,
}

impl PrincipalKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::OperatorAgent => "operator-agent",
            Self::Service => "service",
            Self::Agent => "agent",
            Self::Policy => "policy",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "operator" => Some(Self::Operator),
            "operator-agent" => Some(Self::OperatorAgent),
            "service" => Some(Self::Service),
            "agent" => Some(Self::Agent),
            "policy" => Some(Self::Policy),
            _ => None,
        }
    }
}

/// Errors that make an identity configuration unusable. Every variant is
/// fail-closed: no partially-loaded or defaulted policy ever exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    Io(String),
    Parse(String),
    MissingVersion,
    UnsupportedVersion(i64),
    InvalidPrincipal(String),
    InvalidKind(String),
    EmptyDescription(String),
    EmptyRoleMembership(String),
    DuplicatePrincipal(String),
    DuplicateRole(String),
    UnknownRole(String),
    UnknownAction(String),
    InvalidGrant(String),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(formatter, "identity config could not be read: {message}"),
            Self::Parse(message) => {
                write!(formatter, "identity config is not valid: {message}")
            }
            Self::MissingVersion => {
                formatter.write_str("identity config does not declare a version")
            }
            Self::UnsupportedVersion(found) => write!(
                formatter,
                "identity config declares unsupported version {found}, expected 1"
            ),
            Self::InvalidPrincipal(id) => write!(
                formatter,
                "principal {id:?} does not match the canonical v1 principal form"
            ),
            Self::InvalidKind(message) => {
                write!(formatter, "invalid principal kind: {message}")
            }
            Self::EmptyDescription(id) => {
                write!(formatter, "principal {id} has an empty description")
            }
            Self::EmptyRoleMembership(id) => {
                write!(formatter, "principal {id} declares no roles")
            }
            Self::DuplicatePrincipal(id) => {
                write!(formatter, "principal {id} is declared more than once")
            }
            Self::DuplicateRole(name) => {
                write!(formatter, "role {name} is declared more than once")
            }
            Self::UnknownRole(message) => write!(formatter, "unknown role: {message}"),
            Self::UnknownAction(message) => write!(formatter, "unknown action: {message}"),
            Self::InvalidGrant(message) => write!(formatter, "invalid grant: {message}"),
        }
    }
}

impl StdError for IdentityError {}

/// A refused authorization: the structured denial every enforcement point
/// surfaces, naming principal, action, and the exact rule that refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizationError {
    Denied {
        principal: String,
        action: Action,
        rule: &'static str,
    },
}

/// The rule name when the principal is not declared at all.
pub const RULE_PRINCIPAL_NOT_DECLARED: &str = "principal_not_declared";
/// The rule name when the principal is declared but lacks the grant.
pub const RULE_ACTION_NOT_GRANTED: &str = "action_not_granted";

impl fmt::Display for AuthorizationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::Denied {
            principal,
            action,
            rule,
        } = self;
        write!(
            formatter,
            "identity denial: principal={principal} action={action} rule={rule}"
        )?;
        // Operator remedy: the denial names the roster and the fix, so a
        // first-time user is not left guessing where principals live.
        // Principal names match byte-for-byte — no aliasing or inference.
        if *rule == RULE_PRINCIPAL_NOT_DECLARED {
            write!(
                formatter,
                "; principal {principal:?} is not declared in the identity roster \
                 (config/identity.v1.toml) — declare it there or pass a declared \
                 principal (names match byte-for-byte, e.g. operator/<name>)"
            )?;
        } else if *rule == RULE_ACTION_NOT_GRANTED {
            write!(
                formatter,
                "; principal {principal:?} is declared but has no grant for \
                 {action} — grant the action in config/identity.v1.toml"
            )?;
        }
        Ok(())
    }
}

impl StdError for AuthorizationError {}

/// One validated principal declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Principal {
    kind: PrincipalKind,
    actions: BTreeSet<Action>,
}

/// The validated, immutable identity policy. Loaded per command
/// invocation; never cached, refreshed, or defaulted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityPolicy {
    principals: BTreeMap<String, Principal>,
}

impl IdentityPolicy {
    /// Parses and validates an `identity.v1` configuration. Every
    /// malformed, duplicate, unknown, or inconsistent declaration is a
    /// load error — the policy either validates completely or does not
    /// exist.
    pub fn from_toml_str(input: &str) -> Result<Self, IdentityError> {
        let table: toml::Table = input
            .parse()
            .map_err(|error: toml::de::Error| IdentityError::Parse(error.to_string()))?;
        for key in table.keys() {
            if !matches!(key.as_str(), "version" | "principals" | "roles") {
                return Err(IdentityError::Parse(format!(
                    "unknown top-level key {key:?}"
                )));
            }
        }
        match table.get("version") {
            None => return Err(IdentityError::MissingVersion),
            Some(value) => {
                let version = value
                    .as_integer()
                    .ok_or_else(|| IdentityError::Parse("version must be an integer".to_owned()))?;
                if version != 1 {
                    return Err(IdentityError::UnsupportedVersion(version));
                }
            }
        }
        let roles = parse_roles(&table)?;
        let principals = parse_principals(&table, &roles)?;
        Ok(Self { principals })
    }

    /// Reads and validates the configuration at `path`.
    pub fn load(path: &Path) -> Result<Self, IdentityError> {
        let input = std::fs::read_to_string(path)
            .map_err(|error| IdentityError::Io(format!("{}: {error}", path.display())))?;
        Self::from_toml_str(&input)
    }

    /// Whether `principal` is declared, by byte equality only.
    #[must_use]
    pub fn is_declared(&self, principal: &str) -> bool {
        self.principals.contains_key(principal)
    }

    /// Whether `principal` is declared and granted `action` through at
    /// least one of its roles. Unknown principals are never granted
    /// anything; there is no default-allow path.
    #[must_use]
    pub fn is_granted(&self, principal: &str, action: Action) -> bool {
        self.principals
            .get(principal)
            .is_some_and(|declared| declared.actions.contains(&action))
    }

    /// Fail-closed authorization: `Ok` only when the principal is
    /// declared and granted the action; otherwise a structured denial
    /// naming principal, action, and rule.
    pub fn require(&self, principal: &str, action: Action) -> Result<(), AuthorizationError> {
        let Some(declared) = self.principals.get(principal) else {
            return Err(AuthorizationError::Denied {
                principal: principal.to_owned(),
                action,
                rule: RULE_PRINCIPAL_NOT_DECLARED,
            });
        };
        if declared.actions.contains(&action) {
            Ok(())
        } else {
            Err(AuthorizationError::Denied {
                principal: principal.to_owned(),
                action,
                rule: RULE_ACTION_NOT_GRANTED,
            })
        }
    }
}

fn parse_roles(table: &toml::Table) -> Result<BTreeMap<String, BTreeSet<Action>>, IdentityError> {
    let declared = table
        .get("roles")
        .ok_or_else(|| IdentityError::Parse("config declares no roles".to_owned()))?
        .as_array()
        .ok_or_else(|| IdentityError::Parse("roles must be an array of tables".to_owned()))?;
    let mut roles = BTreeMap::new();
    for entry in declared {
        let entry = entry
            .as_table()
            .ok_or_else(|| IdentityError::Parse("each role must be a table".to_owned()))?;
        for key in entry.keys() {
            if !matches!(key.as_str(), "name" | "actions") {
                return Err(IdentityError::Parse(format!("unknown role key {key:?}")));
            }
        }
        let name = required_string(entry, "name", "role")?;
        if name.is_empty() {
            return Err(IdentityError::Parse(
                "role name must not be empty".to_owned(),
            ));
        }
        let actions_value = entry
            .get("actions")
            .ok_or_else(|| IdentityError::Parse(format!("role {name} declares no actions key")))?
            .as_array()
            .ok_or_else(|| IdentityError::Parse(format!("role {name} actions must be an array")))?;
        let mut actions = BTreeSet::new();
        for action in actions_value {
            let action_name = action.as_str().ok_or_else(|| {
                IdentityError::Parse(format!("role {name} actions must be strings"))
            })?;
            let action = Action::from_name(action_name).ok_or_else(|| {
                IdentityError::UnknownAction(format!(
                    "role {name} grants unknown action {action_name:?}"
                ))
            })?;
            if !actions.insert(action) {
                return Err(IdentityError::InvalidGrant(format!(
                    "role {name} grants action {action} more than once"
                )));
            }
        }
        if roles.insert(name.clone(), actions).is_some() {
            return Err(IdentityError::DuplicateRole(name));
        }
    }
    Ok(roles)
}

fn parse_principals(
    table: &toml::Table,
    roles: &BTreeMap<String, BTreeSet<Action>>,
) -> Result<BTreeMap<String, Principal>, IdentityError> {
    let declared = table
        .get("principals")
        .ok_or_else(|| IdentityError::Parse("config declares no principals".to_owned()))?
        .as_array()
        .ok_or_else(|| IdentityError::Parse("principals must be an array of tables".to_owned()))?;
    let mut principals = BTreeMap::new();
    for entry in declared {
        let entry = entry
            .as_table()
            .ok_or_else(|| IdentityError::Parse("each principal must be a table".to_owned()))?;
        for key in entry.keys() {
            if !matches!(key.as_str(), "id" | "kind" | "description" | "roles") {
                return Err(IdentityError::Parse(format!(
                    "unknown principal key {key:?}"
                )));
            }
        }
        let id = required_string(entry, "id", "principal")?;
        if !is_principal(&id) {
            return Err(IdentityError::InvalidPrincipal(id));
        }
        let kind_name = required_string(entry, "kind", "principal")?;
        let kind = PrincipalKind::from_name(&kind_name).ok_or_else(|| {
            IdentityError::InvalidKind(format!("principal {id} declares kind {kind_name:?}"))
        })?;
        let Some((prefix, _)) = id.split_once('/') else {
            return Err(IdentityError::InvalidKind(format!(
                "principal {id} has no kind/name prefix to match its declared kind"
            )));
        };
        if prefix != kind.as_str() {
            return Err(IdentityError::InvalidKind(format!(
                "principal {id} prefix {prefix:?} does not match declared kind {kind_name:?}"
            )));
        }
        let description = required_string(entry, "description", "principal")?;
        if description.trim().is_empty() {
            return Err(IdentityError::EmptyDescription(id));
        }
        let membership = entry
            .get("roles")
            .ok_or_else(|| IdentityError::EmptyRoleMembership(id.clone()))?
            .as_array()
            .ok_or_else(|| {
                IdentityError::Parse(format!("principal {id} roles must be an array"))
            })?;
        if membership.is_empty() {
            return Err(IdentityError::EmptyRoleMembership(id));
        }
        let mut actions = BTreeSet::new();
        let mut seen_roles = BTreeSet::new();
        for role in membership {
            let role_name = role.as_str().ok_or_else(|| {
                IdentityError::Parse(format!("principal {id} roles must be strings"))
            })?;
            if !seen_roles.insert(role_name.to_owned()) {
                return Err(IdentityError::InvalidGrant(format!(
                    "principal {id} declares role {role_name} more than once"
                )));
            }
            let granted = roles.get(role_name).ok_or_else(|| {
                IdentityError::UnknownRole(format!(
                    "principal {id} references undeclared role {role_name:?}"
                ))
            })?;
            actions.extend(granted.iter().copied());
        }
        if principals
            .insert(id.clone(), Principal { kind, actions })
            .is_some()
        {
            return Err(IdentityError::DuplicatePrincipal(id));
        }
    }
    Ok(principals)
}

fn required_string(entry: &toml::Table, key: &str, context: &str) -> Result<String, IdentityError> {
    entry
        .get(key)
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| IdentityError::Parse(format!("each {context} must have a string {key}")))
}

/// Canonical principal form `^[a-z0-9][a-z0-9-]*(/[a-z0-9][a-z0-9-]*)?$`,
/// byte equality only. This is the owned implementation of the frozen
/// evidence-envelope.v1 `principal` shape; `approvals::is_principal`
/// delegates here and `crates/evidence` keeps its private mirror (no new
/// dependency edge into `evidence`) — the test corpus below pins all
/// implementations exactly equivalent.
#[must_use]
pub fn is_principal(value: &str) -> bool {
    let mut segments = value.split('/');
    let Some(first) = segments.next() else {
        return false;
    };
    let second = segments.next();
    segments.next().is_none()
        && is_principal_segment(first)
        && second.is_none_or(is_principal_segment)
}

fn is_principal_segment(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::{
        Action, AuthorizationError, IdentityError, IdentityPolicy, PrincipalKind, is_principal,
    };

    const MINIMUM_POLICY: &str = r#"
version = 1

[[principals]]
id = "operator/mario-guerra"
kind = "operator"
description = "accountable human operator"
roles = ["operator"]

[[principals]]
id = "agent/builder"
kind = "agent"
description = "builder agent"
roles = ["agent"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]

[[roles]]
name = "agent"
actions = ["append-evidence"]
"#;

    #[test]
    fn valid_minimum_policy_loads_and_answers_grants() {
        let policy = IdentityPolicy::from_toml_str(MINIMUM_POLICY).unwrap();
        assert!(policy.is_declared("operator/mario-guerra"));
        assert!(policy.is_granted("operator/mario-guerra", Action::Approve));
        assert!(policy.is_granted("operator/mario-guerra", Action::Revoke));
        assert!(policy.is_granted("operator/mario-guerra", Action::ResolveEscalation));
        assert!(!policy.is_granted("operator/mario-guerra", Action::Dispatch));
        assert!(policy.is_granted("agent/builder", Action::AppendEvidence));
        assert!(!policy.is_granted("agent/builder", Action::Approve));
        policy
            .require("operator/mario-guerra", Action::Approve)
            .unwrap();
    }

    #[test]
    fn undeclared_principal_and_absent_grant_both_deny_fail_closed() {
        let policy = IdentityPolicy::from_toml_str(MINIMUM_POLICY).unwrap();
        // Unknown principal: not declared, never granted, denial names the rule.
        assert!(!policy.is_declared("operator/ghost"));
        assert!(!policy.is_granted("operator/ghost", Action::Approve));
        assert_eq!(
            policy.require("operator/ghost", Action::Approve),
            Err(AuthorizationError::Denied {
                principal: "operator/ghost".to_owned(),
                action: Action::Approve,
                rule: super::RULE_PRINCIPAL_NOT_DECLARED,
            })
        );
        // Declared principal, absent grant: there is no implicit allow.
        assert_eq!(
            policy.require("agent/builder", Action::Revoke),
            Err(AuthorizationError::Denied {
                principal: "agent/builder".to_owned(),
                action: Action::Revoke,
                rule: super::RULE_ACTION_NOT_GRANTED,
            })
        );
        let denial = policy
            .require("agent/builder", Action::Revoke)
            .unwrap_err()
            .to_string();
        assert!(denial.contains("principal=agent/builder"));
        assert!(denial.contains("action=revoke"));
        assert!(denial.contains("rule=action_not_granted"));
        // The denial carries an operator remedy naming the roster file, so
        // a first-time user learns where principals and grants live.
        assert!(denial.contains("config/identity.v1.toml"));
        let undeclared = policy
            .require("operator/ghost", Action::Approve)
            .unwrap_err()
            .to_string();
        assert!(undeclared.contains("not declared in the identity roster"));
        assert!(undeclared.contains("config/identity.v1.toml"));
        assert!(undeclared.contains("byte-for-byte"));
    }

    #[test]
    fn version_is_mandatory_and_closed() {
        let missing = MINIMUM_POLICY.replace("version = 1", "");
        assert_eq!(
            IdentityPolicy::from_toml_str(&missing),
            Err(IdentityError::MissingVersion)
        );
        let unsupported = MINIMUM_POLICY.replace("version = 1", "version = 2");
        assert_eq!(
            IdentityPolicy::from_toml_str(&unsupported),
            Err(IdentityError::UnsupportedVersion(2))
        );
        let not_integer = MINIMUM_POLICY.replace("version = 1", r#"version = "1""#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&not_integer),
            Err(IdentityError::Parse(_))
        ));
    }

    #[test]
    fn malformed_toml_and_unknown_keys_fail_closed() {
        assert!(matches!(
            IdentityPolicy::from_toml_str("version = ["),
            Err(IdentityError::Parse(_))
        ));
        let unknown_top = format!("{MINIMUM_POLICY}\nmodels = []\n");
        assert!(matches!(
            IdentityPolicy::from_toml_str(&unknown_top),
            Err(IdentityError::Parse(_))
        ));
        let unknown_principal_key = MINIMUM_POLICY.replace(
            "roles = [\"agent\"]",
            "roles = [\"agent\"]\ncredential = \"x\"",
        );
        assert!(matches!(
            IdentityPolicy::from_toml_str(&unknown_principal_key),
            Err(IdentityError::Parse(_))
        ));
    }

    #[test]
    fn malformed_and_duplicate_principals_fail_closed() {
        let malformed = MINIMUM_POLICY.replace("agent/builder", "Agent/Builder");
        assert_eq!(
            IdentityPolicy::from_toml_str(&malformed),
            Err(IdentityError::InvalidPrincipal("Agent/Builder".to_owned()))
        );
        let duplicate = format!(
            "{MINIMUM_POLICY}\n[[principals]]\nid = \"agent/builder\"\nkind = \"agent\"\ndescription = \"again\"\nroles = [\"agent\"]\n"
        );
        assert_eq!(
            IdentityPolicy::from_toml_str(&duplicate),
            Err(IdentityError::DuplicatePrincipal(
                "agent/builder".to_owned()
            ))
        );
    }

    #[test]
    fn kind_must_be_known_and_prefix_consistent() {
        let unknown_kind = MINIMUM_POLICY.replace(r#"kind = "agent""#, r#"kind = "model""#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&unknown_kind),
            Err(IdentityError::InvalidKind(_))
        ));
        let mismatched =
            MINIMUM_POLICY.replace(r#"id = "agent/builder""#, r#"id = "service/builder""#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&mismatched),
            Err(IdentityError::InvalidKind(_))
        ));
        // A syntactically valid single-segment principal has no prefix to
        // match its kind: rejected, not defaulted.
        let no_prefix = MINIMUM_POLICY.replace(r#"id = "agent/builder""#, r#"id = "builder""#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&no_prefix),
            Err(IdentityError::InvalidKind(_))
        ));
        assert_eq!(
            PrincipalKind::from_name("operator"),
            Some(PrincipalKind::Operator)
        );
        assert_eq!(
            PrincipalKind::from_name("operator-agent"),
            Some(PrincipalKind::OperatorAgent)
        );
        assert_eq!(PrincipalKind::OperatorAgent.as_str(), "operator-agent");
        assert!(is_principal("operator-agent/triage-bot"));
        assert_eq!(PrincipalKind::from_name("human"), None);
    }

    #[test]
    fn descriptions_and_role_membership_must_be_substantive() {
        let empty_description =
            MINIMUM_POLICY.replace(r#"description = "builder agent""#, r#"description = " ""#);
        assert_eq!(
            IdentityPolicy::from_toml_str(&empty_description),
            Err(IdentityError::EmptyDescription("agent/builder".to_owned()))
        );
        let empty_roles = MINIMUM_POLICY.replace(r#"roles = ["agent"]"#, "roles = []");
        assert_eq!(
            IdentityPolicy::from_toml_str(&empty_roles),
            Err(IdentityError::EmptyRoleMembership(
                "agent/builder".to_owned()
            ))
        );
    }

    #[test]
    fn roles_and_actions_are_a_closed_validated_vocabulary() {
        let unknown_role = MINIMUM_POLICY.replace(r#"roles = ["agent"]"#, r#"roles = ["admin"]"#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&unknown_role),
            Err(IdentityError::UnknownRole(_))
        ));
        let duplicate_role =
            format!("{MINIMUM_POLICY}\n[[roles]]\nname = \"agent\"\nactions = []\n");
        assert_eq!(
            IdentityPolicy::from_toml_str(&duplicate_role),
            Err(IdentityError::DuplicateRole("agent".to_owned()))
        );
        let unknown_action =
            MINIMUM_POLICY.replace(r#"actions = ["append-evidence"]"#, r#"actions = ["sudo"]"#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&unknown_action),
            Err(IdentityError::UnknownAction(_))
        ));
        let duplicate_action = MINIMUM_POLICY.replace(
            r#"actions = ["append-evidence"]"#,
            r#"actions = ["append-evidence", "append-evidence"]"#,
        );
        assert!(matches!(
            IdentityPolicy::from_toml_str(&duplicate_action),
            Err(IdentityError::InvalidGrant(_))
        ));
        let duplicate_membership =
            MINIMUM_POLICY.replace(r#"roles = ["agent"]"#, r#"roles = ["agent", "agent"]"#);
        assert!(matches!(
            IdentityPolicy::from_toml_str(&duplicate_membership),
            Err(IdentityError::InvalidGrant(_))
        ));
    }

    #[test]
    fn action_names_round_trip_the_closed_vocabulary() {
        for action in [
            Action::Approve,
            Action::Revoke,
            Action::ResolveEscalation,
            Action::Dispatch,
            Action::AppendEvidence,
            Action::OpenPr,
        ] {
            assert_eq!(Action::from_name(action.as_str()), Some(action));
        }
        assert_eq!(Action::from_name("approve-all"), None);
        assert_eq!(Action::from_name(""), None);
    }

    /// Pins this crate's validator to the exact frozen corpus asserted by
    /// `approvals::is_principal` and the evidence v1 validator so the
    /// implementations remain byte-for-byte equivalent.
    #[test]
    fn principal_form_matches_the_frozen_v1_corpus() {
        for valid in ["mario", "operator/mario", "a1-b2", "0x/0y-9"] {
            assert!(is_principal(valid), "{valid:?} should be valid");
        }
        for invalid in [
            "",
            "Mario",
            "-mario",
            "mario/",
            "/mario",
            "a/b/c",
            "user@example.com",
        ] {
            assert!(!is_principal(invalid), "{invalid:?} should be invalid");
        }
    }

    /// The repository configuration itself must load, declare every
    /// ticket-mandated principal in canonical syntax, and grant exactly
    /// the ticket-mandated action sets.
    #[test]
    fn repository_identity_config_declares_the_ratified_grants() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
        let policy = IdentityPolicy::load(&path).expect("repository identity config loads");
        for (principal, granted, denied) in [
            (
                "operator/mario-guerra",
                vec![Action::Approve, Action::Revoke, Action::ResolveEscalation],
                vec![Action::Dispatch, Action::AppendEvidence, Action::OpenPr],
            ),
            (
                "service/orchestration",
                // `open-pr` lands here with SALSA-2-13: publication runs
                // under the orchestration service's `publisher` role.
                vec![Action::Dispatch, Action::AppendEvidence, Action::OpenPr],
                vec![Action::Approve, Action::Revoke, Action::ResolveEscalation],
            ),
            (
                "agent/architect",
                vec![Action::AppendEvidence],
                vec![
                    Action::Approve,
                    Action::Revoke,
                    Action::ResolveEscalation,
                    Action::OpenPr,
                ],
            ),
            (
                "agent/critique",
                vec![Action::AppendEvidence],
                vec![
                    Action::Approve,
                    Action::Revoke,
                    Action::ResolveEscalation,
                    Action::OpenPr,
                ],
            ),
            (
                "agent/builder",
                vec![Action::AppendEvidence],
                vec![
                    Action::Approve,
                    Action::Revoke,
                    Action::ResolveEscalation,
                    Action::OpenPr,
                ],
            ),
        ] {
            assert!(is_principal(principal), "{principal} must be canonical");
            assert!(
                policy.is_declared(principal),
                "{principal} must be declared"
            );
            for action in granted {
                assert!(
                    policy.is_granted(principal, action),
                    "{principal} must be granted {action}"
                );
            }
            for action in denied {
                assert!(
                    !policy.is_granted(principal, action),
                    "{principal} must not be granted {action}"
                );
            }
        }
        // The historical pre-2-06 approver string is deliberately absent:
        // its prefix is not a valid principal kind.
        assert!(!policy.is_declared("mario-guerra/architect-delegate"));
    }
}
