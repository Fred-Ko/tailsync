use std::fmt;

/// Folder operations shared by the CLI and desktop UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderError {
    MissingDirectory,
    OutsideShare,
    IndexPending,
    InvalidQuery,
    RegistrationChanged,
    NotRegistered,
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingDirectory => "The subfolder could not be found.",
            Self::OutsideShare => "This path is outside the shared folder.",
            Self::IndexPending => "The folder index is not ready yet.",
            Self::InvalidQuery => "Invalid search criteria.",
            Self::RegistrationChanged => {
                "The folder registration has changed. Review it and try again."
            }
            Self::NotRegistered => "You can only browse registered shared folders.",
        })
    }
}

impl std::error::Error for FolderError {}
