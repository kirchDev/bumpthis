use serde::Serialize;
use std::fmt;

/// The subject of a diagnostic, when a failure can be traced to one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum Location {
    File(String),
    Tag(String),
    Commit(String),
    Command(String),
    Repository(String),
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, value) = match self {
            Self::File(value) => ("file", value),
            Self::Tag(value) => ("tag", value),
            Self::Commit(value) => ("commit", value),
            Self::Command(value) => ("command", value),
            Self::Repository(value) => ("repository", value),
        };
        write!(f, "{kind}: {value}")
    }
}

/// A user-facing failure. Scripts should branch on the stable code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub suggestion: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

impl Diagnostic {
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        suggestion: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            suggestion: suggestion.into(),
            location: None,
        }
    }

    pub fn at(mut self, location: Location) -> Self {
        self.location = Some(location);
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "error[{}]: {}", self.code, self.message)?;
        if let Some(location) = &self.location {
            writeln!(f, "{location}")?;
        }
        write!(f, "help: {}", self.suggestion)
    }
}

impl std::error::Error for Diagnostic {}
