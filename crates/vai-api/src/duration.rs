use std::time::Duration;

/// Parses `<number><unit>` with unit `ms`, `s`, `m`, `h` or `d`, or plain
/// seconds.
///
/// # Errors
///
/// A message when `text` is not such a duration.
pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let invalid =
        || format!("`{text}` is not a duration such as `500ms`, `90s`, `10m`, `2h` or `30d`");
    let (number, unit) = match text.as_bytes() {
        [.., b'm', b's'] => (&text[..text.len() - 2], Duration::from_millis(1)),
        [.., b's'] => (&text[..text.len() - 1], Duration::from_secs(1)),
        [.., b'm'] => (&text[..text.len() - 1], Duration::from_mins(1)),
        [.., b'h'] => (&text[..text.len() - 1], Duration::from_hours(1)),
        [.., b'd'] => (&text[..text.len() - 1], Duration::from_hours(24)),
        _ => (text, Duration::from_secs(1)),
    };
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let count: u32 = number.parse().map_err(|_| invalid())?;
    unit.checked_mul(count).ok_or_else(invalid)
}
