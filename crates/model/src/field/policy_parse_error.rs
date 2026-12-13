/// Error returned when [`crate::FieldPolicy::from_str`] cannot parse
/// the given policy name.
///
/// Carries the rejected input verbatim - valid spellings are
/// `suppress` and `passthrough` in any case, with `-`/`_`
/// interchangeable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown field policy: {0}")]
pub struct FieldPolicyParseError(pub String);

impl FieldPolicyParseError {
    /// Creates the error from the rejected input.
    pub(crate) fn new(input: &str) -> Self {
        Self(input.to_string())
    }
}
