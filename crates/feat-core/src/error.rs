use std::fmt;

pub type Result<T> = std::result::Result<T, FeatError>;

#[derive(Debug)]
pub enum FeatError {
    Validation(String),
    NotFound(String),
    Conflict(String),
    Git(String),
    Locked(String),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for FeatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(message)
            | Self::NotFound(message)
            | Self::Conflict(message)
            | Self::Git(message)
            | Self::Locked(message) => f.write_str(message),
            Self::Io(error) => write!(f, "{error}"),
            Self::Json(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for FeatError {}

impl From<std::io::Error> for FeatError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for FeatError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl FeatError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "VALIDATION",
            Self::NotFound(_) => "NOT_FOUND",
            Self::Conflict(_) => "CONFLICT",
            Self::Git(_) => "GIT",
            Self::Locked(_) => "LOCKED",
            Self::Io(_) | Self::Json(_) => "IO",
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Validation(_) => 2,
            Self::Git(_) | Self::Io(_) | Self::Json(_) => 3,
            Self::NotFound(_) => 4,
            Self::Conflict(_) | Self::Locked(_) => 5,
        }
    }
}
