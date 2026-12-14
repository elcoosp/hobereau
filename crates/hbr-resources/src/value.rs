//! The plist value tree shared by every native compiler: the XML reader
//! builds it, the binary writer serializes it deterministically and the
//! binary reader rebuilds it for round-trip proofs (HM-72 A2).

use std::collections::BTreeMap;

/// A property-list value inside the supported XML subset (§: string,
/// integer, real, boolean, data, date, array, dictionary). Dictionary keys
/// are sorted everywhere, so serialization is deterministic and equal
/// inputs compile to equal bytes (HM-72 A2).
#[derive(Clone, Debug, PartialEq)]
pub enum PlistValue {
    /// An ordered array of values.
    Array(Vec<PlistValue>),
    /// A boolean (`<true/>` / `<false/>`).
    Bool(bool),
    /// Raw bytes (`<data>`, base64 in the XML form).
    Data(Vec<u8>),
    /// A timestamp (`<date>`): seconds since the Apple epoch
    /// (2001-01-01T00:00:00Z), the double the binary form stores.
    Date(f64),
    /// A dictionary with sorted string keys.
    Dictionary(BTreeMap<String, PlistValue>),
    /// A signed 64-bit integer.
    Integer(i64),
    /// A 64-bit IEEE-754 double.
    Real(f64),
    /// A Unicode string.
    String(String),
}

impl PlistValue {
    /// Renders the date as the canonical ISO-8601 UTC text
    /// (`YYYY-MM-DDTHH:MM:SS[.frac]Z`); `None` when the value is not a
    /// finite in-range date.
    #[must_use]
    pub fn date_text(&self) -> Option<String> {
        let Self::Date(seconds) = self else {
            return None;
        };
        if !seconds.is_finite() || seconds.abs() > 3_155_760_000.0 {
            return None;
        }
        let whole = seconds.trunc();
        // The whole part is an exact double in the date range; the textual
        // round-trip converts it without a narrowing cast (pedantic). The
        // stored value counts from the Apple epoch, so the render adds the
        // epoch offset back (the parse subtracts it; HM-81 surfaced the
        // one-sided round-trip this line fixes).
        let since: i64 = format!("{whole:.0}").parse().ok()?;
        let unix: i64 = since + APPLE_EPOCH_UNIX;
        let days = unix.div_euclid(86_400);
        let secs = unix.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let mut text = format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
            secs / 3_600,
            (secs % 3_600) / 60,
            secs % 60
        );
        let fraction = seconds - whole;
        if fraction > 0.0 {
            text.push_str(&format!("{fraction:.6}")[1..]);
        }
        text.push('Z');
        Some(text)
    }
}

/// The Apple epoch: 2001-01-01T00:00:00Z, the zero of the binary plist
/// `<date>` encoding.
const APPLE_EPOCH_UNIX: i64 = 978_307_200;

/// The days-from-civil algorithm (Howard Hinnant): converts a proleptic
/// Gregorian date to a day number without any calendar library.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = if shifted >= 0 { shifted } else { shifted - 399 } / 400;
    let year_of_era = shifted - era * 400;
    let month_pos = (month + 9) % 12;
    let day_of_year = (153 * month_pos + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`]: day number to `(year, month, day)`.
const fn civil_from_days(day_number: i64) -> (i64, i64, i64) {
    let shifted = day_number + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pos = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_pos + 2) / 5 + 1;
    let month = if month_pos < 10 {
        month_pos + 3
    } else {
        month_pos - 9
    };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Parses a canonical ISO-8601 UTC date (`YYYY-MM-DDTHH:MM:SS[.frac]Z`,
/// the only form the XML reader accepts) into seconds since the Apple
/// epoch. `None` when the text is outside the subset (leap seconds and
/// offsets are refused — the canonical form carries `Z` only).
#[must_use]
pub fn parse_apple_date(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let digit = |byte: u8| {
        u32::from(byte)
            .checked_sub(u32::from(b'0'))
            .filter(|value| *value < 10)
    };
    let num = |start: usize, len: usize| -> Option<i64> {
        let mut value = 0i64;
        for byte in bytes.get(start..start + len)? {
            value = value * 10 + i64::from(digit(*byte)?);
        }
        Some(value)
    };
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let (sep_date_time, sep_hour_min, sep_min_sec) =
        (bytes.get(10)?, bytes.get(13)?, bytes.get(16)?);
    if sep_date_time != &b'T' || sep_hour_min != &b':' || sep_min_sec != &b':' {
        return None;
    }
    let year = num(0, 4)?;
    let month = num(5, 2)?;
    let day = num(8, 2)?;
    let hour = num(11, 2)?;
    let minute = num(14, 2)?;
    let second = num(17, 2)?;
    let mut fraction = 0.0f64;
    let mut rest = text.get(19..)?;
    if !matches!(rest.as_bytes().first(), Some(b'Z' | b'z')) {
        // Optional fractional second (at most 9 digits), then the
        // mandatory `Z`. `rest` starts AT the dot (the whole-second form
        // was consumed by index 19); the fraction runs to the `Z`.
        let after_dot = rest.get(1..)?;
        let (frac_text, after) = after_dot.split_once('Z')?;
        let exponent = u32::try_from(frac_text.len())
            .ok()
            .filter(|len| (1..=9).contains(len))?;
        if !frac_text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let scaled = frac_text
            .bytes()
            .fold(0u64, |acc, byte| acc * 10 + u64::from(byte - b'0'));
        let scale = 10u64.checked_pow(exponent)?;
        fraction = f64::from(u32::try_from(scaled).ok()?) / f64::from(u32::try_from(scale).ok()?);
        rest = after;
    }
    if rest.len() > 1 {
        return None;
    }
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let unix = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    let since = unix - APPLE_EPOCH_UNIX;
    // The double the binary form stores: the day count and the
    // day-remainder are exact small integers, so this float arithmetic
    // is exact (no int-to-float cast, pedantic).
    let days = i32::try_from(since.div_euclid(86_400)).ok()?;
    let day_secs = i32::try_from(since.rem_euclid(86_400)).ok()?;
    Some(f64::from(days) * 86_400.0 + f64::from(day_secs) + fraction)
}
