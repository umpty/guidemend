//! What ends a command early.

use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// The command line or the rules ask for something that cannot be.
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    Failed(String),
    /// Whoever read the output is gone, which is no fault.
    #[error("the output is closed")]
    Closed,
}

impl Failure {
    pub fn writing(name: &str, error: &io::Error) -> Self {
        if error.kind() == io::ErrorKind::BrokenPipe {
            Self::Closed
        } else {
            Self::Failed(format!("{name} cannot be written: {}", reason(error)))
        }
    }
}

/// The reason without the number that the standard library adds.
pub fn reason(error: &io::Error) -> String {
    let text = error.to_string();
    let end = text.find(" (os error").unwrap_or(text.len());
    text[..end].to_lowercase()
}
