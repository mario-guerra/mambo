use std::{collections::BTreeMap, fmt, fs, path::Path, str::FromStr};

/// Immutable startup routing policy. Construct a new gateway to load another version.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutingTable {
    version: String,
    safety_factor: f64,
    routes: BTreeMap<String, Route>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub provider: String,
    pub model: String,
    pub min_useful_output_tokens: u64,
    pub expected_case_usd: f64,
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

    pub fn model_identifiers(&self) -> impl Iterator<Item = &str> {
        self.routes.values().map(|route| route.model.as_str())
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
            routes,
        })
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
