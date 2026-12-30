//! Display formatting for values the backend returns as plain strings.

/// `2026-11-29T16:19:14.123` → `2026-11-29 16:19`. Anything else is returned unchanged.
pub fn timestamp(value: &str) -> String {
    let value = value.trim();
    let looks_like_date = |date: &str| {
        date.len() == 10
            && date.char_indices().all(|(ix, c)| if ix == 4 || ix == 7 { c == '-' } else { c.is_ascii_digit() })
    };
    match value.split_once(['T', ' ']) {
        Some((date, time)) if looks_like_date(date) => format!("{date} {}", time.get(..5).unwrap_or(time)),
        _ => value.to_owned(),
    }
}

/// `850` → `850 ms`, `3200` → `3.2 s`, `125000` → `2 min 5 s`.
pub fn duration(milliseconds: i64) -> String {
    match milliseconds {
        ms if ms < 1_000 => format!("{ms} ms"),
        ms if ms < 60_000 => format!("{:.1} s", ms as f64 / 1_000.0),
        ms => format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1_000),
    }
}

/// Pretty-print JSON text, or return it unchanged when it is not JSON.
pub fn pretty_json(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .and_then(|value| serde_json::to_string_pretty(&value))
        .unwrap_or_else(|_| text.to_owned())
}

/// One part of a path with its `%2F`-style codes turned back into characters.
pub fn decode_path_part(part: &str) -> String {
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = tail.get(..2).filter(|_| *first == b'%').and_then(|hex| std::str::from_utf8(hex).ok());
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_and_durations() {
        assert_eq!(timestamp("2026-11-29T16:19:14.123"), "2026-11-29 16:19");
        assert_eq!(timestamp("not a time"), "not a time");
        assert_eq!(timestamp("2026-11-29 08:05:00"), "2026-11-29 08:05");
        assert_eq!(duration(850), "850 ms");
        assert_eq!(duration(3_200), "3.2 s");
        assert_eq!(duration(125_000), "2 min 5 s");
    }

    #[test]
    fn decodes_parts_of_a_path() {
        assert_eq!(decode_path_part("a%2Fb%20%C3%BC"), "a/b ü");
        assert_eq!(decode_path_part("50%"), "50%");
        assert_eq!(decode_path_part("%zz"), "%zz");
    }

    #[test]
    fn pretty_prints_only_valid_json() {
        assert_eq!(pretty_json("{\"a\":1}"), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_json("plain"), "plain");
    }
}
