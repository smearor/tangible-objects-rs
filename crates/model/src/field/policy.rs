#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;

use crate::FieldPolicyParseError;

/// How the engine treats contacts inside a [`crate::FieldSet`]'
/// fields (FIELD_SET_PASSTHROUGH.md).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "cynic", serde(rename_all = "SCREAMING_SNAKE_CASE"))]
#[cfg_attr(not(feature = "cynic"), serde(rename_all = "snake_case"))]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::Enum))]
// Serialize follows the feature context (snake_case for TOML/D-Bus,
// SCREAMING_SNAKE for GraphQL input) while deserialization accepts
// every spelling; `cynic::Enum` is a manual impl so serde stays free.
pub enum FieldPolicy {
    /// Contacts inside the set's fields travel the regular pipeline:
    /// occupancy is tracked, `suppress = true` hides them from the OS,
    /// and they may feed pattern matching and spells.
    #[default]
    Suppress,
    /// Contacts inside the set's fields bypass intervention
    /// (guarded withholding, suppression, pattern matching, spells)
    /// and flow through unfiltered; occupancy is still reported.
    Passthrough,
}

impl FieldPolicy {
    /// Whether this is the default [`Self::Suppress`] policy.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Delegates to [`FromStr`] - the parser accepts every spelling
/// (`snake_case` TOML payloads, `SCREAMING_SNAKE_CASE` GraphQL wire
/// under `cynic`, `pass-through` aliases).
impl<'de> Deserialize<'de> for FieldPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Schema mapping for the `FieldPolicy` GraphQL enum - the derive is
/// deliberately not used so serde can keep its multi-case decoding.
#[cfg(feature = "cynic")]
impl cynic::Enum for FieldPolicy {
    type SchemaType = schema::FieldPolicy;
}

impl std::fmt::Display for FieldPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Suppress => "suppress",
            Self::Passthrough => "passthrough",
        };
        write!(f, "{name}")
    }
}

impl std::str::FromStr for FieldPolicy {
    type Err = FieldPolicyParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.to_ascii_lowercase().replace(['-', '_'], "");
        match normalized.as_str() {
            "suppress" => Ok(Self::Suppress),
            "passthrough" => Ok(Self::Passthrough),
            _ => Err(FieldPolicyParseError::new(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FieldPolicy;

    #[test]
    fn parses_policy_names() {
        assert_eq!("suppress".parse(), Ok(FieldPolicy::Suppress));
        assert_eq!("SUPPRESS".parse(), Ok(FieldPolicy::Suppress));
        assert_eq!("passthrough".parse(), Ok(FieldPolicy::Passthrough));
        assert_eq!("PASSTHROUGH".parse(), Ok(FieldPolicy::Passthrough));
        assert_eq!("pass-through".parse(), Ok(FieldPolicy::Passthrough));
        assert!("blocking".parse::<FieldPolicy>().is_err());
    }

    #[test]
    fn default_is_suppress() {
        assert!(FieldPolicy::default().is_default());
        assert_eq!(FieldPolicy::default().to_string(), "suppress");
        assert_eq!(FieldPolicy::Passthrough.to_string(), "passthrough");
    }
}
