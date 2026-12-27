//! What became of every declaration of a theme.

/// From worst to best. A declaration that reaches several parts is applied only when each of
/// them shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// A browser ignores it too.
    Invalid,
    /// A browser would use it and Flaxative cannot.
    Unsupported,
    /// It styles something Flaxative does not have, or does not draw from themes yet.
    NoCounterpart,
    /// It waits for a condition, such as an option that is off.
    Inactive,
    /// It works, but not exactly as in a browser.
    Approximated,
    Applied,
}

impl Status {
    pub const ALL: [Self; 6] = [
        Self::Applied,
        Self::Approximated,
        Self::Inactive,
        Self::NoCounterpart,
        Self::Unsupported,
        Self::Invalid,
    ];
}

/// One line of the report. It never holds an address from the theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// The selector list or the at-rule.
    pub rule: String,
    /// `name: value`, or empty when the whole rule is meant.
    pub declaration: String,
    pub status: Status,
    pub reason: &'static str,
}

impl Issue {
    pub(super) fn new(rule: &str, declaration: &str, status: Status, reason: &'static str) -> Self {
        Self {
            rule: rule.to_owned(),
            declaration: declaration.to_owned(),
            status,
            reason,
        }
    }

    pub(super) fn invalid(rule: &str, declaration: &str, reason: &'static str) -> Self {
        Self::new(rule, declaration, Status::Invalid, reason)
    }
}

/// Every declaration and every rule that was dropped whole, in the order of the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    pub entries: Vec<Issue>,
}

impl Coverage {
    #[must_use]
    pub fn count(&self, status: Status) -> usize {
        self.with(status).count()
    }

    pub fn with(&self, status: Status) -> impl Iterator<Item = &Issue> {
        self.entries
            .iter()
            .filter(move |entry| entry.status == status)
    }
}
