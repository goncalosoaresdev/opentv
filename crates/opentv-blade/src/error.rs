use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

#[derive(Debug, Error)]
pub enum BladeError {
    #[error("Blade syntax error in {file} at {span}: {message}")]
    Syntax {
        file: String,
        span: Span,
        message: String,
    },

    #[error("Template not found: '{name}' (looked in {path})")]
    NotFound { name: String, path: String },

    #[error("I/O error reading template '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, BladeError>;
