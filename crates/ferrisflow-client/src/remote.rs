//! Loading state for data that comes from a [`Backend`](crate::Backend).

use crate::BackendError;

/// A value being fetched. It keeps the previous value while refreshing, so a
/// reload never blanks the screen, and keeps the last error until the next try.
pub struct Remote<T> {
    value: Option<T>,
    loading: bool,
    error: Option<String>,
    /// Identifies the latest request, so a slow, stale reply is ignored.
    revision: u64,
}

impl<T> Default for Remote<T> {
    fn default() -> Self {
        Self { value: None, loading: false, error: None, revision: 0 }
    }
}

impl<T> Remote<T> {
    /// Start a request and return its revision.
    pub fn begin(&mut self) -> u64 {
        self.revision += 1;
        self.loading = true;
        self.error = None;
        self.revision
    }

    /// Store a reply unless a newer request has started since. Returns whether it applied.
    pub fn finish(&mut self, revision: u64, result: Result<T, BackendError>) -> bool {
        if revision != self.revision {
            return false;
        }
        self.loading = false;
        match result {
            Ok(value) => self.value = Some(value),
            Err(error) => self.error = Some(error.message().to_owned()),
        }
        true
    }

    pub fn value(&self) -> Option<&T> {
        self.value.as_ref()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True before the first reply arrives, when there is nothing to show yet.
    pub fn is_first_load(&self) -> bool {
        self.loading && self.value.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;

    #[test]
    fn keeps_previous_value_while_refreshing_and_after_failure() {
        let mut data = Remote::<u32>::default();
        let first = data.begin();
        assert!(data.is_first_load());
        assert!(data.finish(first, Ok(1)));

        let second = data.begin();
        assert!(!data.is_first_load(), "a refresh must not blank the screen");
        assert_eq!(data.value(), Some(&1));
        assert!(data.finish(second, Err(BackendError::new(ErrorKind::Unreachable, "offline"))));
        assert_eq!(data.value(), Some(&1));
        assert_eq!(data.error(), Some("offline"));
    }

    #[test]
    fn ignores_stale_replies() {
        let mut data = Remote::<u32>::default();
        let slow = data.begin();
        let fast = data.begin();
        assert!(data.finish(fast, Ok(2)));
        assert!(!data.finish(slow, Ok(1)));
        assert_eq!(data.value(), Some(&2));
    }
}
