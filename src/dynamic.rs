//! Generated values, like `{{$guid}}` and `{{$timestamp}}`, as REST Client
//! and JetBrains' HTTP Client write them in `.http` files. Each use makes a
//! new value.
//!
//! REST Client: `$guid`, `$timestamp [offset unit]`, `$datetime
//! rfc1123|iso8601|"format" [offset unit]`, `$randomInt min max`,
//! `$processEnv [%]NAME`, `$dotenv [%]NAME`. JetBrains: `$uuid`,
//! `$random.uuid`, `$timestamp`, `$isoTimestamp`, `$randomInt`,
//! `$random.integer(from, to)`. Bruno's `$randomUUID` and `$isoTimestamp`
//! are the same.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::vars::{PROCESS_ENV, Vars};

/// `{{$...}}`: something that may be a generated value (checked when used).
pub fn looks_dynamic(name: &str) -> bool {
    name.strip_prefix('$')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()))
        && !name.contains(['{', '}', '\n'])
}

/// A generated value Hermetic makes, so a placeholder using it is set.
pub fn is_known(name: &str) -> bool {
    let head = head(name).0;
    matches!(
        head,
        "$guid"
            | "$uuid"
            | "$random.uuid"
            | "$randomUUID"
            | "$timestamp"
            | "$isoTimestamp"
            | "$datetime"
            | "$randomInt"
            | "$processEnv"
            | "$dotenv"
    ) || head.starts_with("$random.integer(")
}

/// The name, then what follows it: `$randomInt 1 10` -> (`$randomInt`, `1 10`).
fn head(name: &str) -> (&str, &str) {
    let name = name.trim();
    match name.split_once(char::is_whitespace) {
        Some((head, args)) => (head, args.trim()),
        None => (name, ""),
    }
}

/// The value of a generated variable, or None if `name` isn't one.
pub fn value(name: &str, vars: &Vars) -> Option<Result<Value>> {
    if !looks_dynamic(name) {
        return None;
    }
    let (head, args) = head(name);
    let made = match head {
        "$guid" | "$uuid" | "$random.uuid" | "$randomUUID" => Ok(Value::from(uuid())),
        "$timestamp" => shifted(args).map(|ms| Value::from((ms.div_euclid(1000)).to_string())),
        "$isoTimestamp" => Ok(Value::from(iso8601(now_ms()))),
        "$datetime" => datetime(args),
        "$randomInt" => random_int(args),
        "$processEnv" => Ok(env_value(args, |n| std::env::var(n).ok())),
        "$dotenv" => match vars.get(&format!("{PROCESS_ENV}{}", args.trim_start_matches('%'))) {
            Some(_) => Ok(env_value(args, |n| {
                vars.get(&format!("{PROCESS_ENV}{n}"))
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
            })),
            None => Err(anyhow::anyhow!(
                "{{{{{name}}}}}: {} is not in the .env file next to the requests",
                args.trim_start_matches('%')
            )),
        },
        _ if head.starts_with("$random.integer(") => {
            let inner = name
                .trim()
                .trim_start_matches("$random.integer(")
                .trim_end_matches(')');
            random_int(&inner.replace(',', " "))
        }
        _ => Err(anyhow::anyhow!(
            "{{{{{name}}}}} is not a generated value Hermetic knows (it knows $guid, $uuid, \
             $timestamp, $isoTimestamp, $datetime, $randomInt, $random.integer, $processEnv \
             and $dotenv)"
        )),
    };
    Some(made.with_context(|| format!("in {{{{{name}}}}}")))
}

/// `NAME` or `%NAME` (URL-encoded), REST Client's `$processEnv` and
/// `$dotenv`; unset is empty, as in REST Client.
fn env_value(args: &str, get: impl Fn(&str) -> Option<String>) -> Value {
    let (encode, name) = match args.strip_prefix('%') {
        Some(name) => (true, name),
        None => (false, args),
    };
    let text = get(name.trim()).unwrap_or_default();
    Value::from(if encode {
        encode_component(&text)
    } else {
        text
    })
}

/// JavaScript's `encodeURIComponent`.
pub fn encode_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A random (version 4) UUID.
fn uuid() -> String {
    let mut n: u128 = rand::random();
    n = (n & !(0xf << 76)) | (0x4 << 76); // version 4
    n = (n & !(0x3 << 62)) | (0x2 << 62); // the RFC 4122 variant
    let hex = format!("{n:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// `min max` (max not included), or 0 to 1000 with nothing given
/// (JetBrains' `$randomInt`).
fn random_int(args: &str) -> Result<Value> {
    let numbers: Vec<&str> = args.split_whitespace().collect();
    let (min, max) = match numbers.as_slice() {
        [] => (0, 1000),
        [min, max] => (
            min.parse::<i64>().context("the smallest number")?,
            max.parse::<i64>().context("the largest number")?,
        ),
        _ => bail!("give two numbers, like {{{{$randomInt 1 100}}}}"),
    };
    if min >= max {
        bail!("{min} must be less than {max}");
    }
    Ok(Value::from(rand::random_range(min..max)))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Now, moved by an offset like `-3 d` (y, Q, M, w, d, h, m, s, ms), in
/// milliseconds since 1970.
fn shifted(offset: &str) -> Result<i64> {
    let now = now_ms();
    let words: Vec<&str> = offset.split_whitespace().collect();
    let (amount, unit) = match words.as_slice() {
        [] => return Ok(now),
        [amount, unit] => (amount.parse::<i64>().context("the offset")?, *unit),
        _ => bail!("an offset is a number and a unit, like 3 d"),
    };
    let ms = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 7 * 86_400_000,
        "M" => return Ok(add_months(now, amount)),
        "Q" => return Ok(add_months(now, amount * 3)),
        "y" => return Ok(add_months(now, amount * 12)),
        _ => bail!("unknown unit {unit:?}: use y, Q, M, w, d, h, m, s or ms"),
    };
    Ok(now + amount * ms)
}

/// Calendar months, keeping the day where it can (Jan 31 + 1 month is the
/// last day of February).
fn add_months(ms: i64, months: i64) -> i64 {
    let day_ms = ms.rem_euclid(86_400_000);
    let (y, m, d) = civil(ms.div_euclid(86_400_000));
    let total = y * 12 + (m as i64 - 1) + months;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    let d = d.min(days_in_month(y, m));
    days_from_civil(y, m, d) * 86_400_000 + day_ms
}

fn days_in_month(y: i64, m: u32) -> u32 {
    let next = if m == 12 {
        days_from_civil(y + 1, 1, 1)
    } else {
        days_from_civil(y, m + 1, 1)
    };
    (next - days_from_civil(y, m, 1)) as u32
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The parts of a moment: year, month, day, hour, minute, second, ms, weekday (0 = Sunday).
struct Parts {
    y: i64,
    mo: u32,
    d: u32,
    h: i64,
    mi: i64,
    s: i64,
    ms: i64,
    wd: usize,
}

/// A moment (milliseconds since 1970) as ISO 8601 in UTC, like
/// `2027-01-01T06:09:09Z`.
pub fn iso_utc(ms: i64) -> String {
    let p = parts(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        p.y, p.mo, p.d, p.h, p.mi, p.s
    )
}

fn parts(ms: i64) -> Parts {
    let days = ms.div_euclid(86_400_000);
    let rest = ms.rem_euclid(86_400_000);
    let (y, mo, d) = civil(days);
    Parts {
        y,
        mo,
        d,
        h: rest / 3_600_000,
        mi: rest / 60_000 % 60,
        s: rest / 1000 % 60,
        ms: rest % 1000,
        wd: (days + 4).rem_euclid(7) as usize,
    }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Like JavaScript's `toISOString`: 2027-01-01T09:30:00.000Z.
fn iso8601(ms: i64) -> String {
    let p = parts(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        p.y, p.mo, p.d, p.h, p.mi, p.s, p.ms
    )
}

/// Like JavaScript's `toUTCString`: Fri, 01 Jan 2027 09:30:00 GMT.
fn rfc1123(ms: i64) -> String {
    let p = parts(ms);
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[p.wd],
        p.d,
        MONTHS[p.mo as usize - 1],
        p.y,
        p.h,
        p.mi,
        p.s
    )
}

/// `$datetime rfc1123|iso8601|"format" [offset unit]`, in UTC.
fn datetime(args: &str) -> Result<Value> {
    let (format, offset) =
        if let Some(quote) = args.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let end = args[1..]
                .find(quote)
                .context("the format's closing quote is missing")?;
            (&args[..end + 2], args[end + 2..].trim())
        } else {
            head(args)
        };
    let ms = shifted(offset)?;
    Ok(Value::from(match format {
        "iso8601" => iso8601(ms),
        "rfc1123" => rfc1123(ms),
        "" => bail!("give a format: rfc1123, iso8601 or one in quotes like \"YYYY-MM-DD\""),
        quoted if quoted.len() >= 2 && (quoted.starts_with('"') || quoted.starts_with('\'')) => {
            custom(&quoted[1..quoted.len() - 1], ms)
        }
        other => bail!("unknown format {other:?}: use rfc1123, iso8601 or one in quotes"),
    }))
}

/// A Day.js format, with its common tokens: YYYY YY MMMM MMM MM M DD D dddd
/// ddd HH H hh h mm m ss s SSS A a, and `[text]` kept as it is.
fn custom(format: &str, ms: i64) -> String {
    const TOKENS: [&str; 22] = [
        "YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "D", "dddd", "ddd", "HH", "H", "hh", "h",
        "mm", "m", "ss", "s", "SSS", "A", "a", "Z",
    ];
    const LONG_MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const LONG_DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let p = parts(ms);
    let h12 = if p.h % 12 == 0 { 12 } else { p.h % 12 };
    let mut out = String::new();
    let mut rest = format;
    while !rest.is_empty() {
        if let Some(inner) = rest.strip_prefix('[')
            && let Some(end) = inner.find(']')
        {
            out.push_str(&inner[..end]);
            rest = &inner[end + 1..];
            continue;
        }
        let Some(token) = TOKENS.iter().find(|t| rest.starts_with(**t)) else {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        out.push_str(&match *token {
            "YYYY" => format!("{:04}", p.y),
            "YY" => format!("{:02}", p.y.rem_euclid(100)),
            "MMMM" => LONG_MONTHS[p.mo as usize - 1].to_string(),
            "MMM" => MONTHS[p.mo as usize - 1].to_string(),
            "MM" => format!("{:02}", p.mo),
            "M" => p.mo.to_string(),
            "DD" => format!("{:02}", p.d),
            "D" => p.d.to_string(),
            "dddd" => LONG_DAYS[p.wd].to_string(),
            "ddd" => DAYS[p.wd].to_string(),
            "HH" => format!("{:02}", p.h),
            "H" => p.h.to_string(),
            "hh" => format!("{h12:02}"),
            "h" => h12.to_string(),
            "mm" => format!("{:02}", p.mi),
            "m" => p.mi.to_string(),
            "ss" => format!("{:02}", p.s),
            "s" => p.s.to_string(),
            "SSS" => format!("{:03}", p.ms),
            "A" => (if p.h < 12 { "AM" } else { "PM" }).to_string(),
            "a" => (if p.h < 12 { "am" } else { "pm" }).to_string(),
            _ => "+00:00".to_string(),
        });
        rest = &rest[token.len()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(name: &str) -> String {
        let v = value(name, &Vars::new()).unwrap().unwrap();
        v.as_str().map_or_else(|| v.to_string(), str::to_string)
    }

    #[test]
    fn makes_uuids() {
        let a = get("$guid");
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]), "{a}");
        assert_ne!(a, get("$uuid"));
    }

    #[test]
    fn makes_numbers_in_range() {
        for _ in 0..50 {
            let n: i64 = get("$randomInt 5 8").parse().unwrap();
            assert!((5..8).contains(&n));
            let n: i64 = get("$random.integer(1, 3)").parse().unwrap();
            assert!((1..3).contains(&n));
        }
        assert!(value("$randomInt 9 1", &Vars::new()).unwrap().is_err());
    }

    #[test]
    fn dates() {
        // 2024-02-29 12:34:56.789 UTC, a Thursday.
        let ms = 1_709_210_096_789;
        assert_eq!(iso8601(ms), "2024-02-29T12:34:56.789Z");
        assert_eq!(rfc1123(ms), "Thu, 29 Feb 2024 12:34:56 GMT");
        assert_eq!(
            custom("YYYY-MM-DD [at] h:mm A, dddd", ms),
            "2024-02-29 at 12:34 PM, Thursday"
        );
        assert_eq!(iso8601(add_months(ms, 12)), "2025-02-28T12:34:56.789Z");
        assert_eq!(iso8601(add_months(ms, -1)), "2024-01-29T12:34:56.789Z");
        let ts: i64 = get("$timestamp").parse().unwrap();
        let yesterday: i64 = get("$timestamp -1 d").parse().unwrap();
        assert!((86_399..=86_401).contains(&(ts - yesterday)));
        assert!(get("$datetime iso8601").ends_with('Z'));
        assert!(get("$datetime 'YYYY' 1 y").parse::<i64>().unwrap() > 2025);
    }

    #[test]
    fn environment_and_encoding() {
        let path = std::env::var("PATH").unwrap();
        assert_eq!(get("$processEnv PATH"), path);
        assert_eq!(get("$processEnv HERMETIC_SURELY_UNSET"), "");
        assert_eq!(encode_component("a b&c/é"), "a%20b%26c%2F%C3%A9");
        let mut vars = Vars::new();
        vars.insert("process.env.TOKEN".into(), Value::from("a b"));
        let v = value("$dotenv %TOKEN", &vars).unwrap().unwrap();
        assert_eq!(v, "a%20b");
        assert!(value("$dotenv MISSING", &vars).unwrap().is_err());
        assert!(value("$aadToken", &vars).unwrap().is_err());
        assert!(value("plain", &vars).is_none());
    }
}
