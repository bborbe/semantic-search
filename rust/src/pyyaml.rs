//! Frontmatter parsing that follows PyYAML's `safe_load` and Python's `str()`.
//!
//! The embedded text contains YAML values the way Python prints them, so a
//! value such as `yes` or `1.10` has to become `True` or `1.1` here as well.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use regex::Regex;
use yaml_rust2::parser::{Event, Parser, Tag};
use yaml_rust2::scanner::TScalarStyle;

/// Deeper nesting is refused; Python gives up at a few hundred levels.
const MAX_DEPTH: usize = 100;
/// Aliases may repeat at most this many values, or a tiny note could fill the memory.
const MAX_REPEATED: usize = 100_000;

/// A constructed YAML value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// Integers keep their decimal text, because Python integers are unbounded.
    Int(String),
    Float(f64),
    /// A date or datetime: its `str()` and its `repr()`.
    Time(String, String),
    Str(String),
    List(Vec<Value>),
    Map(Vec<(Value, Value)>),
}

impl Value {
    /// Python truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => i != "0",
            Value::Float(f) => *f != 0.0,
            Value::Time(..) => true,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.is_empty(),
            Value::Map(m) => !m.is_empty(),
        }
    }

    /// Python `str(value)`.
    pub fn py_str(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::Time(s, _) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// Python `repr(value)`.
    fn py_repr(&self) -> String {
        match self {
            Value::Null => "None".into(),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Int(i) => i.clone(),
            Value::Float(f) => float_repr(*f),
            Value::Time(_, r) => r.clone(),
            Value::Str(s) => str_repr(s),
            Value::List(l) => {
                let items: Vec<String> = l.iter().map(Value::py_repr).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Map(m) => {
                let items: Vec<String> = m
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k.py_repr(), v.py_repr()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
        }
    }

    /// The number of values in it, itself included.
    fn size(&self) -> usize {
        1 + match self {
            Value::List(l) => l.iter().map(Value::size).sum(),
            Value::Map(m) => m.iter().map(|(k, v)| k.size() + v.size()).sum(),
            _ => 0,
        }
    }

    /// The value stored under a string key of a mapping.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(m) => m
                .iter()
                .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
                .map(|(_, v)| v),
            _ => None,
        }
    }
}

fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..16).contains(&exponent) {
        let plain = format!("{f}");
        if plain.contains('.') {
            plain
        } else {
            format!("{plain}.0")
        }
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    }
}

fn str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..=0xa0).contains(&(c as u32)) || c as u32 == 0xad => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c if matches!(c as u32, 0x200b..=0x200f | 0x2028..=0x202f | 0x2060..=0x206f | 0xfeff | 0xe000..=0xf8ff) =>
            {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Parse one YAML document like `yaml.safe_load`.
pub fn safe_load(source: &str) -> Result<Value> {
    // PyYAML's reader refuses these characters before parsing starts.
    if let Some(c) = source.chars().find(|c| !is_printable(*c)) {
        bail!("unacceptable character #x{:04x}", c as u32);
    }
    let mut builder = Builder::default();
    // Not `Parser::load`, which recurses and overflows the stack on deep nesting.
    let mut parser = Parser::new_from_str(source);
    loop {
        let (event, _) = parser.next_token().context("invalid YAML")?;
        if event == Event::StreamEnd {
            break;
        }
        builder.on_event(event);
        if let Some(error) = builder.error {
            bail!(error);
        }
    }
    if builder.documents > 1 {
        bail!("expected a single document in the stream");
    }
    Ok(builder.root.unwrap_or(Value::Null))
}

fn is_printable(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{85}' | ' '..='~' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

enum Frame {
    List(usize, Vec<Value>),
    Map(usize, Vec<Value>, Vec<bool>),
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    anchors: HashMap<usize, Value>,
    root: Option<Value>,
    documents: usize,
    repeated: usize,
    error: Option<String>,
}

impl Builder {
    fn fail(&mut self, message: impl Into<String>) {
        self.error.get_or_insert(message.into());
    }

    fn add(&mut self, anchor: usize, value: Value, merge_key: bool) {
        if anchor > 0 {
            self.anchors.insert(anchor, value.clone());
        }
        match self.stack.last_mut() {
            Some(Frame::List(_, items)) => items.push(value),
            Some(Frame::Map(_, items, merges)) => {
                items.push(value);
                merges.push(merge_key);
            }
            None => self.root = Some(value),
        }
    }

    fn scalar(&mut self, text: String, style: TScalarStyle, anchor: usize, tag: Option<Tag>) {
        let plain = style == TScalarStyle::Plain;
        let value = match tag.map(|t| format!("{}{}", t.handle, t.suffix)) {
            None if plain => {
                if text == "<<" {
                    return self.add(anchor, Value::Str(text), true);
                }
                if text == "=" {
                    return self.fail("could not determine a constructor for the tag '='");
                }
                match resolve(&text) {
                    Ok(value) => value,
                    Err(e) => return self.fail(e.to_string()),
                }
            }
            None => Value::Str(text),
            Some(tag) if tag == "!" || tag.ends_with(":str") => Value::Str(text),
            Some(tag) if tag.starts_with("tag:yaml.org,2002:") => match resolve(&text) {
                Ok(value) => value,
                Err(e) => return self.fail(e.to_string()),
            },
            Some(tag) => {
                return self.fail(format!("could not determine a constructor for '{tag}'"))
            }
        };
        self.add(anchor, value, false);
    }

    fn end_map(&mut self, items: Vec<Value>, merges: Vec<bool>) -> Option<Value> {
        let mut merged: Vec<(Value, Value)> = Vec::new();
        let mut own: Vec<(Value, Value)> = Vec::new();
        let mut items = items.into_iter();
        let mut merges = merges.into_iter();
        while let (Some(key), Some(value)) = (items.next(), items.next()) {
            let is_merge = merges.next().unwrap_or(false);
            merges.next();
            if is_merge {
                let sources = match value {
                    Value::List(list) => list,
                    single => vec![single],
                };
                for source in sources {
                    let Value::Map(entries) = source else {
                        self.fail("expected a mapping for merging");
                        return None;
                    };
                    for (k, v) in entries {
                        if !merged.iter().any(|(known, _)| *known == k) {
                            merged.push((k, v));
                        }
                    }
                }
                continue;
            }
            if matches!(key, Value::List(_) | Value::Map(_)) {
                self.fail("found unhashable key");
                return None;
            }
            own.push((key, value));
        }
        for (key, value) in own {
            match merged.iter_mut().find(|(known, _)| *known == key) {
                Some(entry) => entry.1 = value,
                None => merged.push((key, value)),
            }
        }
        Some(Value::Map(merged))
    }
}

impl Builder {
    fn on_event(&mut self, event: Event) {
        match event {
            Event::DocumentStart => self.documents += 1,
            Event::Scalar(text, style, anchor, tag) => self.scalar(text, style, anchor, tag),
            Event::Alias(anchor) => match self.anchors.get(&anchor).cloned() {
                Some(value) => {
                    self.repeated += value.size();
                    if self.repeated > MAX_REPEATED {
                        return self.fail("aliases repeat too many values");
                    }
                    self.add(0, value, false);
                }
                None => self.fail("found undefined alias"),
            },
            Event::SequenceStart(_, Some(tag)) | Event::MappingStart(_, Some(tag)) => {
                self.fail(format!(
                    "unsupported collection tag '{}{}'",
                    tag.handle, tag.suffix
                ));
            }
            Event::SequenceStart(..) | Event::MappingStart(..) if self.stack.len() >= MAX_DEPTH => {
                self.fail("nested too deeply");
            }
            Event::SequenceStart(anchor, None) => self.stack.push(Frame::List(anchor, vec![])),
            Event::MappingStart(anchor, None) => {
                self.stack.push(Frame::Map(anchor, vec![], vec![]))
            }
            Event::SequenceEnd => {
                if let Some(Frame::List(anchor, items)) = self.stack.pop() {
                    self.add(anchor, Value::List(items), false);
                }
            }
            Event::MappingEnd => {
                if let Some(Frame::Map(anchor, items, merges)) = self.stack.pop() {
                    if let Some(map) = self.end_map(items, merges) {
                        self.add(anchor, map, false);
                    }
                }
            }
            _ => {}
        }
    }
}

fn pattern(source: &str) -> Regex {
    // Only called with the literals below, all covered by the tests.
    Regex::new(source).expect("literal pattern compiles")
}

static INT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:[-+]?0b[0-1_]+|[-+]?0[0-7_]+|[-+]?(?:0|[1-9][0-9_]*)|[-+]?0x[0-9a-fA-F_]+|[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+)$",
    )
});
static FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:[-+]?(?:[0-9][0-9_]*)\.[0-9_]*(?:[eE][-+][0-9]+)?|\.[0-9][0-9_]*(?:[eE][-+][0-9]+)?|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$",
    )
});
static DATE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})$"));
static DATETIME: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^([0-9]{4})-([0-9]{1,2})-([0-9]{1,2})(?:[Tt]|[ \t]+)([0-9]{1,2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]*))?(?:[ \t]*(Z|([-+])([0-9]{1,2})(?::([0-9]{2}))?))?$",
    )
});

/// Resolve a plain scalar to the type YAML 1.1 gives it.
fn resolve(text: &str) -> Result<Value> {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => {
            return Ok(Value::Bool(true))
        }
        "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => {
            return Ok(Value::Bool(false))
        }
        _ => {}
    }
    if FLOAT.is_match(text) {
        return float(text);
    }
    if INT.is_match(text) {
        return int(text);
    }
    if let Some(m) = DATE.captures(text) {
        let (y, mo, d) = (num(&m[1])?, num(&m[2])?, num(&m[3])?);
        check_date(y, mo, d)?;
        return Ok(Value::Time(
            format!("{y:04}-{mo:02}-{d:02}"),
            format!("datetime.date({y}, {mo}, {d})"),
        ));
    }
    if let Some(m) = DATETIME.captures(text) {
        return datetime(&m);
    }
    Ok(Value::Str(text.to_owned()))
}

fn num(text: &str) -> Result<u32> {
    text.parse()
        .with_context(|| format!("invalid number {text}"))
}

fn check_date(year: u32, month: u32, day: u32) -> Result<()> {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => bail!("month must be in 1..12"),
    };
    if year == 0 || day == 0 || day > days {
        bail!("day is out of range for month");
    }
    Ok(())
}

fn datetime(m: &regex::Captures) -> Result<Value> {
    let (y, mo, d) = (num(&m[1])?, num(&m[2])?, num(&m[3])?);
    let (h, mi, s) = (num(&m[4])?, num(&m[5])?, num(&m[6])?);
    check_date(y, mo, d)?;
    if h > 23 || mi > 59 || s > 59 {
        bail!("time is out of range");
    }
    let fraction: String = m
        .get(7)
        .map_or("", |f| f.as_str())
        .chars()
        .take(6)
        .collect();
    let micros = if fraction.is_empty() {
        0
    } else {
        num(&format!("{fraction:0<6}"))?
    };
    let mut text = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}");
    if micros > 0 {
        text.push_str(&format!(".{micros:06}"));
    }
    if m.get(8).is_some() {
        let (sign, hours, minutes) = match m.get(9) {
            None => ("+", 0, 0),
            Some(sign) => (
                sign.as_str(),
                num(&m[10])?,
                m.get(11).map_or(Ok(0), |v| num(v.as_str()))?,
            ),
        };
        if hours * 60 + minutes >= 24 * 60 {
            bail!("offset must be strictly between -24h and 24h");
        }
        let sign = if hours == 0 && minutes == 0 {
            "+"
        } else {
            sign
        };
        text.push_str(&format!("{sign}{hours:02}:{minutes:02}"));
    }
    // Only visible for datetimes nested in lists of lists, so kept short.
    let repr = format!("datetime.datetime({text})");
    Ok(Value::Time(text, repr))
}

fn split_sign(text: &str) -> (bool, &str) {
    match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    }
}

fn int(text: &str) -> Result<Value> {
    let clean = text.replace('_', "");
    let (negative, digits) = split_sign(&clean);
    let magnitude = if digits == "0" {
        "0".to_owned()
    } else if let Some(bits) = digits.strip_prefix("0b") {
        u128::from_str_radix(bits, 2)
            .context("invalid integer")?
            .to_string()
    } else if let Some(hex) = digits.strip_prefix("0x") {
        u128::from_str_radix(hex, 16)
            .context("invalid integer")?
            .to_string()
    } else if digits.starts_with('0') {
        u128::from_str_radix(digits, 8)
            .context("invalid integer")?
            .to_string()
    } else if digits.contains(':') {
        let mut total: u128 = 0;
        for part in digits.split(':') {
            let part: u128 = part.parse().context("invalid integer")?;
            total = total
                .checked_mul(60)
                .and_then(|t| t.checked_add(part))
                .context("integer too large")?;
        }
        total.to_string()
    } else {
        digits.to_owned()
    };
    let sign = if negative && magnitude != "0" {
        "-"
    } else {
        ""
    };
    Ok(Value::Int(format!("{sign}{magnitude}")))
}

fn float(text: &str) -> Result<Value> {
    let clean = text.replace('_', "").to_lowercase();
    let (negative, digits) = split_sign(&clean);
    let magnitude = match digits {
        ".inf" => f64::INFINITY,
        ".nan" => f64::NAN,
        _ if digits.contains(':') => {
            let mut total = 0.0;
            for part in digits.split(':') {
                total = total * 60.0 + part.parse::<f64>().context("invalid float")?;
            }
            total
        }
        _ => digits.parse().context("invalid float")?,
    };
    Ok(Value::Float(if negative { -magnitude } else { magnitude }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(yaml: &str) -> String {
        safe_load(yaml).unwrap().get("v").unwrap().py_str()
    }

    #[test]
    fn scalars_print_like_python() {
        for (yaml, expected) in [
            ("v: yes", "True"),
            ("v: 'yes'", "yes"),
            ("v: Off", "False"),
            ("v: 1.10", "1.1"),
            ("v: 1.0", "1.0"),
            ("v: 1e5", "1e5"),
            ("v: 1.5e+20", "1.5e+20"),
            ("v: 0.00001", "1e-05"),
            ("v: 010", "8"),
            ("v: 09", "09"),
            ("v: 0x1F", "31"),
            ("v: 1_000", "1000"),
            ("v: 12:30", "750"),
            ("v: 2026-01-02", "2026-01-02"),
            ("v: 2026-01-02T03:04:05Z", "2026-01-02 03:04:05+00:00"),
            (
                "v: 2026-01-02T03:04:05.5+01:00",
                "2026-01-02 03:04:05.500000+01:00",
            ),
            ("v: ~", "None"),
            ("v: [[a]]", "[['a']]"),
            ("v: [1, x, null, \"it's\"]", "[1, 'x', None, \"it's\"]"),
            ("v: {a: 1}", "{'a': 1}"),
            ("a: &x hi\nv: *x", "hi"),
            ("b: &b {v: 1}\n<<: *b", "1"),
        ] {
            assert_eq!(text(yaml), expected, "{yaml}");
        }
    }

    #[test]
    fn rejects_what_pyyaml_rejects() {
        for yaml in [
            "v: 2026-02-31",
            "v: !custom x",
            "? [a]\n: b",
            "v: [a",
            "v: @x",
            "a: b: c",
        ] {
            assert!(safe_load(yaml).is_err(), "{yaml}");
        }
    }

    #[test]
    fn last_duplicate_key_wins() {
        assert_eq!(text("v: a\nv: b"), "b");
    }

    #[test]
    fn hostile_input_is_refused() {
        for deep in [
            "- ".repeat(50_000),
            "[".repeat(50_000),
            "{a: ".repeat(50_000),
        ] {
            assert!(safe_load(&deep).is_err());
        }
        assert!(safe_load(&format!("{}x", "- ".repeat(50))).is_ok());
        let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x]\n");
        for n in 1..12 {
            let links = vec![format!("*a{}", n - 1); 9].join(", ");
            bomb.push_str(&format!("a{n}: &a{n} [{links}]\n"));
        }
        assert!(safe_load(&bomb).is_err());
    }
}
