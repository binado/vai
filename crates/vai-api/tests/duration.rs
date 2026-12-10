use std::time::Duration;

use vai_api::parse_duration;

#[test]
fn durations_take_a_unit_or_mean_seconds() {
    assert_eq!(parse_duration("500ms"), Ok(Duration::from_millis(500)));
    assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
    assert_eq!(parse_duration("90"), Ok(Duration::from_secs(90)));
    assert_eq!(parse_duration("10m"), Ok(Duration::from_mins(10)));
    assert_eq!(parse_duration("2h"), Ok(Duration::from_hours(2)));
    assert_eq!(parse_duration("30d"), Ok(Duration::from_hours(30 * 24)));
}

#[test]
fn malformed_durations_are_refused() {
    for text in ["", "s", "ms", "1.5s", "-1s", "1x", "99999999999999d"] {
        assert!(parse_duration(text).is_err(), "{text:?}");
    }
}
