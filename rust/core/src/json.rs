//! Reads and writes JSON the way the Electron app does, so both apps can use the same files.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::ops::{Add, AddAssign, Deref};

/// Parses JSON written by the Electron app.
///
/// JavaScript can cut an emoji in half when it shortens a text. `JSON.stringify` then writes the half as `\ud83d`,
/// which Rust's strings can't hold. Those halves become the replacement character, so the room still opens.
pub fn parse<T: DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    serde_json::from_str(&mend_halves(text))
}

fn mend_halves(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut fixed: Option<String> = None;
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let Some(unit) = escaped_unit(bytes, at) else {
            // Another escape, such as \\ or \n. Its second character can't start one.
            at += 2;
            continue;
        };
        let pair = (0xd800..0xdc00).contains(&unit)
            && escaped_unit(bytes, at + 6).is_some_and(|next| (0xdc00..0xe000).contains(&next));
        if pair {
            at += 12;
            continue;
        }
        if (0xd800..0xe000).contains(&unit) {
            let out = fixed.get_or_insert_with(|| String::with_capacity(text.len()));
            out.push_str(&text[copied..at]);
            out.push_str("\\ufffd");
            copied = at + 6;
        }
        at += 6;
    }
    match fixed {
        Some(mut out) => {
            out.push_str(&text[copied..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(text),
    }
}

/// The code unit of a `\uXXXX` escape at this position.
fn escaped_unit(bytes: &[u8], at: usize) -> Option<u16> {
    let escape = bytes.get(at..at + 6)?;
    if &escape[..2] != b"\\u" || !escape[2..].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u16::from_str_radix(std::str::from_utf8(&escape[2..]).ok()?, 16).ok()
}

/// A JavaScript number. Whole numbers are written without a decimal point, as JavaScript writes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Num(pub f64);

impl Deref for Num {
    type Target = f64;
    fn deref(&self) -> &f64 {
        &self.0
    }
}

impl From<f64> for Num {
    fn from(value: f64) -> Self {
        Num(value)
    }
}

impl From<i64> for Num {
    fn from(value: i64) -> Self {
        Num(value as f64)
    }
}

impl Add for Num {
    type Output = Num;
    fn add(self, other: Num) -> Num {
        Num(self.0 + other.0)
    }
}

impl AddAssign for Num {
    fn add_assign(&mut self, other: Num) {
        self.0 += other.0;
    }
}

/// Adds numbers up. Rust's own `sum` of nothing is -0, and a window would show that minus.
pub fn total(values: impl IntoIterator<Item = f64>) -> f64 {
    values.into_iter().fold(0.0, |sum, value| sum + value)
}

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const SAFE: f64 = 9_007_199_254_740_991.0;
        if self.0.fract() == 0.0 && self.0.abs() <= SAFE {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // JSON.stringify writes NaN and Infinity as null.
        Ok(Num(Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0)))
    }
}

/// For a plain number that is written the way [`Num`] is.
pub mod number {
    use super::*;

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        Num(*value).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        Num::deserialize(deserializer).map(|n| n.0)
    }
}

/// The same for one that can be missing.
pub mod maybe_number {
    use super::*;

    pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        value.map(Num).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
        Option::<f64>::deserialize(deserializer)
    }
}

/// For fields that can be missing, null or set, where the difference has to survive saving.
pub mod missing_or_null {
    use super::*;

    pub fn serialize<T: Serialize, S: Serializer>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error> {
        value.as_ref().and_then(Option::as_ref).serialize(serializer)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_text_with_half_an_emoji() {
        assert_eq!(parse::<String>(r#""cut \ud83d""#).unwrap(), "cut \u{fffd}");
        assert_eq!(parse::<String>(r#""\ude00 cut""#).unwrap(), "\u{fffd} cut");
        assert_eq!(parse::<String>(r#""\ud83d\ud83d\ude00""#).unwrap(), "\u{fffd}😀");
    }

    #[test]
    fn nothing_adds_up_to_a_plain_zero() {
        assert_eq!((total([]).to_string(), total([1.5, 2.0])), ("0".to_owned(), 3.5));
    }

    #[test]
    fn leaves_whole_text_alone() {
        assert_eq!(parse::<String>(r#""\ud83d\ude00 \\ud83d \n é""#).unwrap(), "😀 \\ud83d \n é");
        assert!(matches!(mend_halves(r#""\ud83d\ude00 \\ud83d é""#), Cow::Borrowed(_)));
        assert!(parse::<String>(r#""\u12"#).is_err());
        assert!(parse::<String>(r#""\"#).is_err());
    }

    #[test]
    fn writes_numbers_like_javascript() {
        let write = |n: f64| serde_json::to_string(&Num(n)).unwrap();
        assert_eq!(write(0.0), "0");
        assert_eq!(write(1_735_000_000_123.0), "1735000000123");
        assert_eq!(write(0.0123), "0.0123");
        assert_eq!(parse::<Num>("null").unwrap(), Num(0.0));
    }
}
