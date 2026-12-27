use std::{error, fmt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// The magic value belongs to no known kind of Granny file.
    Unknown,
    Damaged(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => write!(f, "not a Granny file"),
            Self::Damaged(what) => write!(f, "damaged Granny file: {what}"),
        }
    }
}

impl error::Error for FileError {}

/// Names from the file can be of any length, so a message is cut short.
pub(crate) fn damaged<T>(what: impl AsRef<str>) -> Result<T, FileError> {
    let what = what.as_ref().chars().take(200).collect();
    Err(FileError::Damaged(what))
}
