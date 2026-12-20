/// What went wrong, in terms the UI can react to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// No valid session; show the sign-in screen.
    Unauthorized,
    NotFound,
    /// The input was rejected; the message says how to fix it.
    Invalid,
    /// The server or the network could not be reached.
    Unreachable,
    /// Anything else.
    Failed,
}

/// A failed backend call with a message fit to show the user.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct BackendError {
    kind: ErrorKind,
    message: String,
}

impl BackendError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn is_unauthorized(&self) -> bool {
        self.kind == ErrorKind::Unauthorized
    }
}

/// A raw error in plain words: what happened and what to do, for the message shown to people.
/// Messages the app already words well pass through; known machine messages are replaced.
/// The raw text stays available for a "details" tooltip.
pub fn plain_message(raw: &str) -> String {
    // A workflow refused its input. What follows the spec's address says what was wrong with it.
    if let Some((_, detail)) = raw.split_once("errors/validation:") {
        return format!("The input was refused: {}", detail.trim());
    }
    let lower = raw.to_lowercase();
    let known: [(&[&str], &str); 5] = [
        (
            &["error decoding response body", "expected value at line", "invalid json"],
            "The server answered with something this app couldn’t read. Try again, and update the app if it keeps happening.",
        ),
        (
            &["database context expired"],
            "The workflow lost its database connection while it ran. Run it again.",
        ),
        (
            &["connection refused", "error sending request", "dns error", "timed out", "network"],
            "Couldn’t reach the server. Check your connection, then try again.",
        ),
        (&["unauthorized"], "You’re signed out. Sign in again to continue."),
        (&["about:blank"], "The server refused the request. Open the details to see why."),
    ];
    for (needles, words) in known {
        if needles.iter().any(|needle| lower.contains(needle)) {
            return words.to_owned();
        }
    }
    raw.to_owned()
}

#[cfg(test)]
mod tests {
    use super::plain_message;

    #[test]
    fn machine_messages_become_plain_words_and_good_ones_pass_through() {
        assert!(plain_message("error decoding response body").contains("couldn’t read"));
        assert!(plain_message("Primitive database context expired").contains("Run it again"));
        assert!(plain_message("runtime error (status 400): about:blank: x").contains("details"));
        assert_eq!(plain_message("A workflow needs a name."), "A workflow needs a name.");
    }

    #[test]
    fn a_refused_input_keeps_what_was_wrong_and_drops_the_spec_address() {
        let raw = "schema error (status 400): https://open-workflow-specification.org/spec/1.0.0/errors/validation: [] has less than 1 item";
        assert_eq!(plain_message(raw), "The input was refused: [] has less than 1 item");
    }
}
