use crate::proxy::Refusal;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CacheError {
    #[error("writer was purged")]
    Purged,
    #[error("not enough space in the cache")]
    NotEnoughSpace,
    #[error("io error: {0}")]
    Io(String),
    #[error("io error: {message}")]
    Os { errno: i32, message: String },
}

impl From<std::io::Error> for CacheError {
    fn from(error: std::io::Error) -> Self {
        let message = error.to_string();
        match error.raw_os_error() {
            Some(errno) => CacheError::Os { errno, message },
            None => CacheError::Io(message),
        }
    }
}

impl From<CacheError> for Refusal {
    fn from(error: CacheError) -> Self {
        match error {
            CacheError::Purged => Refusal::Purged,
            CacheError::NotEnoughSpace => Refusal::Budget,
            CacheError::Io(_) => Refusal::Io(None),
            CacheError::Os { errno, .. } => Refusal::Io(Some(errno)),
        }
    }
}
