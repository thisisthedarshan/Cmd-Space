//! Sums, and conversions between number bases.

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Shown beside the value: `Hex`, `≈`, or nothing.
    pub label: String,
    /// Shown, and copied on Enter.
    pub value: String,
    /// Shown after the value, never copied.
    pub unit: String,
}

/// Answers for a query. Empty unless it is a calculation, a conversion or a prefixed number.
pub fn answers(_query: &str) -> Vec<Answer> {
    Vec::new()
}
