//! Numbers, amounts, dates and folder names as the window shows them.

use chrono::{DateTime, Local, TimeZone};

/// A number with a comma between thousands.
pub fn grouped(value: f64) -> String {
    let digits = format!("{:.0}", value.abs());
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    if value < 0.0 && digits != "0" { format!("-{text}") } else { text }
}

/// Small amounts need more digits to say anything.
pub fn money(value: f64) -> String {
    if value >= 1.0 { format!("${value:.2}") } else { format!("${value:.3}") }
}

/// An amount of any size. Something small is never shown as nothing.
pub fn usd(value: f64) -> String {
    match value {
        0.0 => "$0".into(),
        v if v < 0.001 => "under $0.001".into(),
        v if v < 1.0 => format!("${v:.3}"),
        v if v < 1000.0 => format!("${v:.2}"),
        v => format!("${}", grouped(v)),
    }
}

/// An estimated amount.
pub fn about_usd(value: f64) -> String {
    let amount = usd(value);
    if amount.starts_with('$') { format!("about {amount}") } else { amount }
}

fn local(ms: f64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms as i64).single()
}

pub fn short_date(ms: f64) -> String {
    local(ms).map(|time| time.format("%b %-d").to_string()).unwrap_or_default()
}

pub fn date_time(ms: f64) -> String {
    local(ms).map(|time| time.format("%b %-d, %Y, %H:%M").to_string()).unwrap_or_default()
}

/// A day and time close to now.
pub fn moment(ms: f64) -> String {
    local(ms).map(|time| time.format("%b %-d, %H:%M").to_string()).unwrap_or_default()
}

pub fn clock(ms: f64) -> String {
    local(ms).map(|time| time.format("%H:%M").to_string()).unwrap_or_default()
}

/// How long until something happens.
pub fn until(ms: f64) -> String {
    let minutes = (ms / 60_000.0).round() as i64;
    match (minutes / 60, minutes % 60) {
        _ if minutes <= 0 => "now".into(),
        (0, minutes) => format!("in {minutes} min"),
        (hours, 0) if hours < 48 => format!("in {hours} h"),
        (hours, minutes) if hours < 48 => format!("in {hours} h {minutes} min"),
        (hours, _) => format!("in {:.0} days", hours as f64 / 24.0),
    }
}

/// How long ago something happened.
pub fn ago(at: f64, now: f64) -> String {
    let minutes = ((now - at) / 60_000.0).round() as i64;
    match minutes {
        ..1 => "Just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1410 => format!("{} h ago", (minutes + 30) / 60),
        _ => date(at),
    }
}

fn date(ms: f64) -> String {
    local(ms).map(|time| time.format("%b %-d, %Y").to_string()).unwrap_or_default()
}

/// The last part of a path, on any system.
pub fn folder_name(path: &str) -> &str {
    path.split(['/', '\\']).rfind(|part| !part.is_empty()).unwrap_or(path)
}

/// The first letter in upper case, as the headings and states are shown.
pub fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn writes_numbers_and_folders() {
        assert_eq!([0.0, 999.0, 1000.0, 1_234_567.0, -1500.0].map(grouped), ["0", "999", "1,000", "1,234,567", "-1,500"]);
        assert_eq!([0.0123, 1.005, 12.5].map(money), ["$0.012", "$1.00", "$12.50"]);
        assert_eq!([r"C:\a\b\", "/x/y", "z"].map(folder_name), ["b", "y", "z"]);
        let minutes = |n: f64| n * 60_000.0;
        assert_eq!([-1.0, 5.0, 60.0, 135.0, 60.0 * 72.0].map(|n| until(minutes(n))), ["now", "in 5 min", "in 1 h", "in 2 h 15 min", "in 3 days"]);
        assert_eq!([0.2, 5.0, 150.0].map(|n| ago(0.0, minutes(n))), ["Just now", "5 min ago", "3 h ago"]);
        assert_eq!(["applied", "", "élan"].map(capitalized), ["Applied", "", "Élan"]);
    }
}
