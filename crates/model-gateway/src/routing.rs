use std::{
    collections::BTreeMap,
    env, fmt, fs,
    path::{Path, PathBuf},
    str::FromStr,
};

const REASONING_EFFORTS: [&str; 3] = ["low", "medium", "high"];
const DEFAULT_REASONING_EFFORT: &str = "low";

/// Environment variable selecting an alternate routing table file.
pub const ROUTING_TABLE_PATH_ENV: &str = "MAMBO_ROUTING_TABLE_PATH";
/// Default routing table path relative to the repository/config root.
pub const DEFAULT_ROUTING_TABLE_REL_PATH: &str = "config/routing.v2.toml";

/// Provider identifier for routes relayed over the OpenAI-compatible
/// upstream (the `/v1/responses` and `/v1/chat/completions` facade
/// surfaces). Matches the `provider` values in `config/routing.v2.toml`.
pub const OPENAI_COMPATIBLE_PROVIDER: &str = "openai-compatible";
pub const OPENROUTER_PROVIDER: &str = "openrouter";
/// Provider identifier for routes relayed over the Anthropic Messages
/// upstream (the `/v1/messages` facade surface). Matches the `provider`
/// values in `config/routing.v2.toml`.
pub const ANTHROPIC_MESSAGES_PROVIDER: &str = "anthropic-messages";

const KNOWN_PROVIDERS: [&str; 3] = [
    OPENAI_COMPATIBLE_PROVIDER,
    OPENROUTER_PROVIDER,
    ANTHROPIC_MESSAGES_PROVIDER,
];

/// Immutable startup routing policy. Construct a new gateway to load another version.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutingTable {
    version: String,
    safety_factor: f64,
    daily_ceiling_usd: f64,
    request_budget_defaults: RequestBudgetDefaults,
    routes: BTreeMap<String, Route>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RequestBudgetDefaults {
    planning_usd: f64,
    execution_usd: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub provider: String,
    pub model: String,
    pub min_useful_output_tokens: u64,
    pub expected_case_usd: f64,
    pub reasoning_effort: String,
    pub price: PriceCard,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceCard {
    pub input_usd_per_token: f64,
    pub cached_input_usd_per_token: f64,
    pub output_usd_per_token: f64,
}

#[derive(Debug)]
pub enum RoutingError {
    Io(std::io::Error),
    Toml(toml::de::Error),
    Invalid(String),
    UnknownRouteClass(String),
}

impl fmt::Display for RoutingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read routing table: {error}"),
            Self::Toml(error) => write!(f, "cannot parse routing table: {error}"),
            Self::Invalid(reason) => write!(f, "invalid routing table: {reason}"),
            Self::UnknownRouteClass(class) => write!(f, "unknown route class: {class}"),
        }
    }
}

impl std::error::Error for RoutingError {}

impl From<std::io::Error> for RoutingError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<toml::de::Error> for RoutingError {
    fn from(value: toml::de::Error) -> Self {
        Self::Toml(value)
    }
}

impl RoutingTable {
    /// Resolves the active routing table path against `root`. Blank or absent
    /// overrides fall back to `root/config/routing.v2.toml`; relative overrides
    /// resolve against `root`; absolute overrides are used as-is.
    #[must_use]
    pub fn resolve_path(root: &Path, override_value: Option<&str>) -> PathBuf {
        match override_value
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            None => root.join(DEFAULT_ROUTING_TABLE_REL_PATH),
            Some(value) => {
                let path = PathBuf::from(value);
                if path.is_relative() {
                    root.join(path)
                } else {
                    path
                }
            }
        }
    }

    /// Resolves [`ROUTING_TABLE_PATH_ENV`] from the current process environment
    /// against `root`.
    #[must_use]
    pub fn resolve_path_from_env(root: &Path) -> PathBuf {
        let value = env::var(ROUTING_TABLE_PATH_ENV).ok();
        Self::resolve_path(root, value.as_deref())
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, RoutingError> {
        let source = fs::read_to_string(path)?;
        source.parse()
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn route(&self, class: &str) -> Result<&Route, RoutingError> {
        self.routes
            .get(class)
            .ok_or_else(|| RoutingError::UnknownRouteClass(class.to_owned()))
    }

    pub fn safety_factor(&self) -> f64 {
        self.safety_factor
    }

    /// Factory-wide daily spend ceiling in USD per UTC calendar day
    /// (SALSA-3-04). Required, finite, and positive at parse time: a table
    /// without a valid ceiling fails startup rather than running uncapped.
    pub fn daily_ceiling_usd(&self) -> f64 {
        self.daily_ceiling_usd
    }

    pub fn planning_budget_default_usd(&self) -> f64 {
        self.request_budget_defaults.planning_usd
    }

    pub fn execution_budget_default_usd(&self) -> f64 {
        self.request_budget_defaults.execution_usd
    }

    pub fn model_identifiers(&self) -> impl Iterator<Item = &str> {
        self.routes.values().map(|route| route.model.as_str())
    }

    pub fn uses_provider(&self, provider: &str) -> bool {
        self.routes.values().any(|route| route.provider == provider)
    }
}

impl FromStr for RoutingTable {
    type Err = RoutingError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        let document: toml::Value = toml::from_str(source)?;
        let table = document
            .as_table()
            .ok_or_else(|| RoutingError::Invalid("root must be a table".to_owned()))?;
        let version = required_string(table, "version")?.to_owned();
        if version.trim().is_empty() {
            return Err(RoutingError::Invalid(
                "version must not be empty".to_owned(),
            ));
        }
        let safety_factor = required_float(table, "safety_factor")?;
        if !safety_factor.is_finite() || safety_factor <= 0.0 {
            return Err(RoutingError::Invalid(
                "safety_factor must be finite and positive".to_owned(),
            ));
        }
        let daily_ceiling_usd = parse_daily_ceiling(table)?;
        let request_budget_defaults = parse_request_budget_defaults(table)?;
        let route_values = table
            .get("routes")
            .and_then(toml::Value::as_table)
            .ok_or_else(|| RoutingError::Invalid("routes table is required".to_owned()))?;
        if route_values.is_empty() {
            return Err(RoutingError::Invalid(
                "at least one route is required".to_owned(),
            ));
        }

        let mut routes = BTreeMap::new();
        for (class, value) in route_values {
            let fields = value
                .as_table()
                .ok_or_else(|| RoutingError::Invalid(format!("route {class} must be a table")))?;
            let min_tokens = required_integer(fields, "min_useful_output_tokens")?;
            let route = Route {
                provider: required_string(fields, "provider")?.to_owned(),
                model: required_string(fields, "model")?.to_owned(),
                min_useful_output_tokens: u64::try_from(min_tokens).map_err(|_| {
                    RoutingError::Invalid(format!(
                        "route {class} min_useful_output_tokens must be non-negative"
                    ))
                })?,
                expected_case_usd: required_float(fields, "expected_case_usd")?,
                reasoning_effort: parse_reasoning_effort(fields, class)?,
                price: PriceCard {
                    input_usd_per_token: required_float(fields, "input_usd_per_token")?,
                    cached_input_usd_per_token: required_float(
                        fields,
                        "cached_input_usd_per_token",
                    )?,
                    output_usd_per_token: required_float(fields, "output_usd_per_token")?,
                },
            };
            validate_route(class, &route)?;
            routes.insert(class.clone(), route);
        }
        Ok(Self {
            version,
            safety_factor,
            daily_ceiling_usd,
            request_budget_defaults,
            routes,
        })
    }
}

/// SALSA-3-04: the daily ceiling is mandatory and fail-closed — a missing,
/// zero, negative, or non-finite value rejects the whole table at startup.
fn parse_daily_ceiling(table: &toml::Table) -> Result<f64, RoutingError> {
    let ceiling = table
        .get("daily_ceiling")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| RoutingError::Invalid("daily_ceiling table is required".to_owned()))?;
    let usd = required_float(ceiling, "usd")?;
    if !usd.is_finite() || usd <= 0.0 {
        return Err(RoutingError::Invalid(
            "daily_ceiling usd must be finite and positive".to_owned(),
        ));
    }
    Ok(usd)
}

fn parse_request_budget_defaults(
    table: &toml::Table,
) -> Result<RequestBudgetDefaults, RoutingError> {
    let defaults = table
        .get("request_budget_defaults")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| {
            RoutingError::Invalid("request_budget_defaults table is required".to_owned())
        })?;
    let planning_usd = required_float(defaults, "planning_usd")?;
    let execution_usd = required_float(defaults, "execution_usd")?;
    for (name, value) in [
        ("planning_usd", planning_usd),
        ("execution_usd", execution_usd),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(RoutingError::Invalid(format!(
                "request_budget_defaults {name} must be finite and positive"
            )));
        }
    }
    Ok(RequestBudgetDefaults {
        planning_usd,
        execution_usd,
    })
}

fn parse_reasoning_effort(fields: &toml::Table, class: &str) -> Result<String, RoutingError> {
    match fields.get("reasoning_effort") {
        None => Ok(DEFAULT_REASONING_EFFORT.to_owned()),
        Some(value) => {
            let effort = value.as_str().ok_or_else(|| {
                RoutingError::Invalid(format!("route {class} reasoning_effort must be a string"))
            })?;
            if REASONING_EFFORTS.contains(&effort) {
                Ok(effort.to_owned())
            } else {
                Err(RoutingError::Invalid(format!(
                    "route {class} reasoning_effort must be one of low, medium, high"
                )))
            }
        }
    }
}

fn required_string<'a>(table: &'a toml::Table, name: &str) -> Result<&'a str, RoutingError> {
    table
        .get(name)
        .and_then(toml::Value::as_str)
        .ok_or_else(|| RoutingError::Invalid(format!("{name} must be a string")))
}

fn required_integer(table: &toml::Table, name: &str) -> Result<i64, RoutingError> {
    table
        .get(name)
        .and_then(toml::Value::as_integer)
        .ok_or_else(|| RoutingError::Invalid(format!("{name} must be an integer")))
}

fn required_float(table: &toml::Table, name: &str) -> Result<f64, RoutingError> {
    table
        .get(name)
        .and_then(|value| {
            value
                .as_float()
                .or_else(|| value.as_integer().map(|v| v as f64))
        })
        .ok_or_else(|| RoutingError::Invalid(format!("{name} must be a number")))
}

fn validate_route(class: &str, route: &Route) -> Result<(), RoutingError> {
    if route.provider.trim().is_empty() || route.model.trim().is_empty() {
        return Err(RoutingError::Invalid(format!(
            "route {class} provider and model must not be empty"
        )));
    }
    if !KNOWN_PROVIDERS.contains(&route.provider.as_str()) {
        return Err(RoutingError::Invalid(format!(
            "route {class} provider {:?} is unsupported; expected one of {}",
            route.provider,
            KNOWN_PROVIDERS.join(", ")
        )));
    }
    if route.min_useful_output_tokens == 0 {
        return Err(RoutingError::Invalid(format!(
            "route {class} min_useful_output_tokens must be positive"
        )));
    }
    if !route.expected_case_usd.is_finite() || route.expected_case_usd <= 0.0 {
        return Err(RoutingError::Invalid(format!(
            "route {class} expected_case_usd must be finite and positive"
        )));
    }
    for (name, price) in [
        ("input", route.price.input_usd_per_token),
        ("cached input", route.price.cached_input_usd_per_token),
        ("output", route.price.output_usd_per_token),
    ] {
        if !price.is_finite() || price < 0.0 {
            return Err(RoutingError::Invalid(format!(
                "route {class} {name} price must be finite and non-negative"
            )));
        }
    }
    if route.price.output_usd_per_token == 0.0 {
        return Err(RoutingError::Invalid(format!(
            "route {class} output price must be positive for budget enforcement"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED_TABLE: &str = include_str!("../../../config/routing.v2.toml");

    fn table_source(route_fields: &str, defaults: &str) -> String {
        table_source_with_ceiling(route_fields, defaults, VALID_CEILING)
    }

    fn table_source_with_ceiling(route_fields: &str, defaults: &str, ceiling: &str) -> String {
        format!(
            "version = \"routing.test\"\n\
             safety_factor = 2.0\n\
             {ceiling}\n\
             {defaults}\n\
             [routes.architect]\n\
             provider = \"openai-compatible\"\n\
             model = \"test-model\"\n\
             min_useful_output_tokens = 64\n\
             input_usd_per_token = 0.000002\n\
             cached_input_usd_per_token = 0.0000002\n\
             output_usd_per_token = 0.000008\n\
             expected_case_usd = 0.10\n\
             {route_fields}\n"
        )
    }

    const VALID_DEFAULTS: &str =
        "[request_budget_defaults]\nplanning_usd = 5.0\nexecution_usd = 15.0\n";

    const VALID_CEILING: &str = "[daily_ceiling]\nusd = 50.0\n";

    #[test]
    fn reasoning_effort_defaults_to_low_when_absent() {
        let table: RoutingTable = table_source("", VALID_DEFAULTS).parse().expect("parses");
        assert_eq!(
            table.route("architect").expect("route").reasoning_effort,
            "low"
        );
    }

    #[test]
    fn unknown_provider_fails_closed_at_parse_time() {
        let invalid = table_source("", VALID_DEFAULTS).replace("openai-compatible", "open-router");
        let error = invalid
            .parse::<RoutingTable>()
            .expect_err("unknown provider must be rejected");
        assert!(error.to_string().contains("open-router"), "{error}");
    }

    #[test]
    fn resolve_path_trims_and_anchors_relative_overrides_to_root() {
        let root = Path::new("/srv/repo");
        assert_eq!(
            RoutingTable::resolve_path(root, None),
            PathBuf::from("/srv/repo/config/routing.v2.toml")
        );
        assert_eq!(
            RoutingTable::resolve_path(root, Some("   ")),
            PathBuf::from("/srv/repo/config/routing.v2.toml")
        );
        assert_eq!(
            RoutingTable::resolve_path(root, Some(" config/routing.openrouter.toml \n")),
            PathBuf::from("/srv/repo/config/routing.openrouter.toml")
        );
        assert_eq!(
            RoutingTable::resolve_path(root, Some(" /etc/mambo/routing.toml ")),
            PathBuf::from("/etc/mambo/routing.toml")
        );
    }

    #[test]
    fn reasoning_effort_accepts_each_whitelisted_value() {
        for effort in ["low", "medium", "high"] {
            let table: RoutingTable =
                table_source(&format!("reasoning_effort = \"{effort}\""), VALID_DEFAULTS)
                    .parse()
                    .expect("parses");
            assert_eq!(
                table.route("architect").expect("route").reasoning_effort,
                effort
            );
        }
    }

    #[test]
    fn reasoning_effort_rejects_unknown_values() {
        for fields in ["reasoning_effort = \"minimal\"", "reasoning_effort = 3"] {
            let result = table_source(fields, VALID_DEFAULTS).parse::<RoutingTable>();
            assert!(
                matches!(result, Err(RoutingError::Invalid(_))),
                "{fields} must be rejected"
            );
        }
    }

    #[test]
    fn request_budget_defaults_are_required_and_validated() {
        let cases = [
            "",
            "[request_budget_defaults]\nplanning_usd = 5.0\n",
            "[request_budget_defaults]\nexecution_usd = 15.0\n",
            "[request_budget_defaults]\nplanning_usd = 0.0\nexecution_usd = 15.0\n",
            "[request_budget_defaults]\nplanning_usd = 5.0\nexecution_usd = -1.0\n",
            "[request_budget_defaults]\nplanning_usd = inf\nexecution_usd = 15.0\n",
            "request_budget_defaults = 5.0\n",
        ];
        for defaults in cases {
            let result = table_source("", defaults).parse::<RoutingTable>();
            assert!(
                matches!(result, Err(RoutingError::Invalid(_))),
                "defaults {defaults:?} must be rejected"
            );
        }
    }

    // SALSA-3-04: the daily ceiling is mandatory and fail-closed at startup.
    #[test]
    fn daily_ceiling_rejects_missing_zero_negative_and_non_finite_values() {
        let cases = [
            "",
            "[daily_ceiling]\n",
            "[daily_ceiling]\nusd = 0.0\n",
            "[daily_ceiling]\nusd = -5.0\n",
            "[daily_ceiling]\nusd = inf\n",
            "[daily_ceiling]\nusd = nan\n",
            "daily_ceiling = 50.0\n",
        ];
        for ceiling in cases {
            let result =
                table_source_with_ceiling("", VALID_DEFAULTS, ceiling).parse::<RoutingTable>();
            assert!(
                matches!(result, Err(RoutingError::Invalid(_))),
                "ceiling {ceiling:?} must be rejected"
            );
        }
    }

    #[test]
    fn daily_ceiling_parses_from_configuration() {
        let table: RoutingTable = table_source("", VALID_DEFAULTS).parse().expect("parses");
        assert!((table.daily_ceiling_usd() - 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn shipped_table_carries_a_positive_daily_ceiling() {
        let table: RoutingTable = SHIPPED_TABLE.parse().expect("shipped table parses");
        assert!(table.daily_ceiling_usd() > 0.0);
        assert!(table.daily_ceiling_usd().is_finite());
    }

    #[test]
    fn shipped_table_carries_the_ratified_budget_defaults() {
        let table: RoutingTable = SHIPPED_TABLE.parse().expect("shipped table parses");
        assert_eq!(table.version(), "routing.v2");
        assert!((table.planning_budget_default_usd() - 5.0).abs() < f64::EPSILON);
        assert!((table.execution_budget_default_usd() - 30.0).abs() < f64::EPSILON);
    }

    #[test]
    fn shipped_table_has_one_route_per_probabilistic_stage_with_ruled_efforts() {
        let table: RoutingTable = SHIPPED_TABLE.parse().expect("shipped table parses");
        // 2026-12-13 operator ruling: the authoring routes (architect,
        // revise) run at high effort after three v3 decomposition takes
        // showed low-effort authoring losing whack-a-mole to the strong
        // critique; every other planning route keeps the low default.
        for class in ["architect", "revise"] {
            let route = table.route(class).expect("per-stage route");
            assert_eq!(route.reasoning_effort, "high", "{class} authors at high");
        }
        for class in ["critique", "happy-gate", "tickets"] {
            let route = table.route(class).expect("per-stage route");
            assert_eq!(route.reasoning_effort, "low", "{class} stays at low");
        }
        assert!(matches!(
            table.route("intake-classify"),
            Err(RoutingError::UnknownRouteClass(_))
        ));
    }

    // SALSA-2-10 N6 / AC6: execution stages route by frozen stage name; the
    // review evaluator must resolve to a model identifier different from the
    // code/fix author model (different-model independence). `test` is
    // deterministic and must keep failing closed at lookup.
    #[test]
    fn shipped_table_routes_execution_stages_with_independent_review_model() {
        let table: RoutingTable = SHIPPED_TABLE.parse().expect("shipped table parses");
        let code = table.route("code").expect("code route");
        let fix = table.route("fix").expect("fix route");
        let review = table.route("review").expect("review route");
        assert_ne!(
            review.model, code.model,
            "review must use a different model than code"
        );
        assert_ne!(
            review.model, fix.model,
            "review must use a different model than fix"
        );
        assert!(matches!(
            table.route("test"),
            Err(RoutingError::UnknownRouteClass(_))
        ));
    }
}
