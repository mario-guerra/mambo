//! Read-only compatibility for historical design-verification reports.

use serde_json::{Value, json};

const REPORT_KIND: &str = "design-verify-report.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormalRisk {
    Required,
    None,
    Undeclared,
}

impl FormalRisk {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::None => "none",
            Self::Undeclared => "undeclared",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentStatus {
    Checked,
    Skipped,
    Failed,
}

impl ComponentStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "checked" => Some(Self::Checked),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatus {
    Passed,
    Skipped,
    Failed,
}

impl ReportStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "passed" => Some(Self::Passed),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentReport {
    pub name: String,
    pub formal: FormalRisk,
    pub status: ComponentStatus,
    pub justification: Option<String>,
    pub invariants: Vec<String>,
    pub properties: Vec<String>,
    pub transcript_digest: Option<String>,
    pub findings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignVerifyReport {
    pub status: ReportStatus,
    pub components: Vec<ComponentReport>,
    pub findings: Vec<String>,
}

impl DesignVerifyReport {
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "schema_version": REPORT_KIND,
            "status": self.status.as_str(),
            "components": self.components.iter().map(|component| json!({
                "name": component.name,
                "formal": component.formal.as_str(),
                "status": component.status.as_str(),
                "justification": component.justification,
                "invariants": component.invariants,
                "properties": component.properties,
                "transcript_digest": component.transcript_digest,
                "findings": component.findings,
            })).collect::<Vec<_>>(),
            "findings": self.findings,
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("{REPORT_KIND} is not valid JSON: {error}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| format!("{REPORT_KIND} must be a JSON object"))?;
        match object.get("schema_version").and_then(Value::as_str) {
            Some(found) if found == REPORT_KIND => {}
            _ => return Err(format!("the document does not declare {REPORT_KIND}")),
        }
        let status = object
            .get("status")
            .and_then(Value::as_str)
            .and_then(ReportStatus::parse)
            .ok_or_else(|| format!("{REPORT_KIND} declares no recognized status"))?;
        let entries = object
            .get("components")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{REPORT_KIND} requires a components array"))?;
        let mut components = Vec::with_capacity(entries.len());
        for entry in entries {
            let fields = entry
                .as_object()
                .ok_or_else(|| format!("{REPORT_KIND} component entry must be an object"))?;
            let name = fields
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{REPORT_KIND} component entry requires a name"))?;
            let formal = match fields.get("formal").and_then(Value::as_str) {
                Some("required") => FormalRisk::Required,
                Some("none") => FormalRisk::None,
                _ => FormalRisk::Undeclared,
            };
            let status = fields
                .get("status")
                .and_then(Value::as_str)
                .and_then(ComponentStatus::parse)
                .ok_or_else(|| {
                    format!("{REPORT_KIND} component {name:?} declares no recognized status")
                })?;
            components.push(ComponentReport {
                name: name.to_owned(),
                formal,
                status,
                justification: fields
                    .get("justification")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                invariants: string_list(fields.get("invariants")),
                properties: string_list(fields.get("properties")),
                transcript_digest: fields
                    .get("transcript_digest")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                findings: string_list(fields.get("findings")),
            });
        }
        Ok(Self {
            status,
            components,
            findings: string_list(object.get("findings")),
        })
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
