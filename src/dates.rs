//! Date arithmetic: "20 august 2027 + 768 days", "20 august - today", "8228 hours in weeks days hours".
use jiff::civil::{Date, DateTime, Time, time};
use jiff::{SignedDuration, Span};

const DAY: i64 = 86_400;
/// The average Gregorian month, for conversions that no date pins down.
const MONTH: i64 = 2_629_746;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unit {
    Year,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
}

impl Unit {
    fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "y" | "yr" | "yrs" | "year" | "years" => Self::Year,
            "mo" | "mos" | "month" | "months" => Self::Month,
            "w" | "wk" | "wks" | "week" | "weeks" => Self::Week,
            "d" | "day" | "days" => Self::Day,
            "h" | "hr" | "hrs" | "hour" | "hours" => Self::Hour,
            "min" | "mins" | "minute" | "minutes" => Self::Minute,
            "s" | "sec" | "secs" | "second" | "seconds" => Self::Second,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Year => "year",
            Self::Month => "month",
            Self::Week => "week",
            Self::Day => "day",
            Self::Hour => "hour",
            Self::Minute => "minute",
            Self::Second => "second",
        }
    }

    fn seconds(self) -> i64 {
        match self {
            Self::Year => 12 * MONTH,
            Self::Month => MONTH,
            Self::Week => 7 * DAY,
            Self::Day => DAY,
            Self::Hour => 3600,
            Self::Minute => 60,
            Self::Second => 1,
        }
    }

    /// In whole months, for the units whose length depends on the date.
    fn months(self) -> Option<i64> {
        match self {
            Self::Year => Some(12),
            Self::Month => Some(1),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Length {
    months: i64,
    seconds: i64,
    /// The dates it lies between, which make months and years exact.
    between: Option<(DateTime, DateTime)>,
}

impl Length {
    fn of(amount: f64, unit: Unit) -> Option<Self> {
        let whole = |value: f64| (value.abs() < 1e12).then(|| value.round() as i64);
        let Some(months) = unit.months() else {
            return Some(Self { seconds: whole(amount * unit.seconds() as f64)?, ..Self::default() });
        };
        let months = amount * months as f64;
        (months.fract() == 0.0).then_some(Self { months: whole(months)?, ..Self::default() })
    }

    fn plus(self, other: Self, sign: i64) -> Option<Self> {
        Some(Self {
            months: self.months.checked_add(other.months * sign)?,
            seconds: self.seconds.checked_add(other.seconds * sign)?,
            between: None,
        })
    }

    fn total(self) -> i64 {
        self.months * MONTH + self.seconds
    }

    /// Split over the units, largest first. The last one takes what is left, as a decimal if need be.
    fn split(self, units: &[Unit]) -> Option<String> {
        let mut units = units.to_vec();
        units.sort_unstable();
        units.dedup();
        let last = *units.last()?;
        let negative = self.total() < 0;
        let mut parts = Vec::new();
        let mut rest = self.total().abs();
        let mut months = self.months.abs();
        // Without dates, whole months stay exact as long as nothing smaller is asked for.
        let exact = self.between.is_some() || (self.seconds == 0 && last <= Unit::Month) || (self.months == 0 && units[0] > Unit::Month);
        let mut from = self.between.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        for unit in units {
            let value = if let (Some(size), Some((start, end))) = (unit.months(), &mut from) {
                let step = |count: i64| start.checked_add(Span::new().try_months(count * size).ok()?).ok();
                let mut count = rest / unit.seconds() + 1;
                while step(count)? > *end {
                    count -= 1;
                }
                let (low, high) = (step(count)?, step(count + 1)?);
                rest = seconds(low, *end);
                let part = if unit == last { rest as f64 / seconds(low, high) as f64 } else { 0.0 };
                *start = low;
                count as f64 + part
            } else if let (Some(size), true) = (unit.months(), exact) {
                let count = months / size;
                months %= size;
                rest = months * MONTH;
                count as f64 + if unit == last { months as f64 / size as f64 } else { 0.0 }
            } else {
                let size = unit.seconds();
                let count = rest / size;
                rest %= size;
                count as f64 + if unit == last { rest as f64 / size as f64 } else { 0.0 }
            };
            let text = format!("{value:.4}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            if text != "0" {
                parts.push(format!("{text} {}{}", unit.name(), if text == "1" { "" } else { "s" }));
            }
        }
        if parts.is_empty() {
            return Some(format!("0 {}s", last.name()));
        }
        let about = if exact { "" } else { "≈ " };
        Some(format!("{about}{}{}", if negative { "-" } else { "" }, parts.join(" ")))
    }

    fn rows(self) -> Option<Vec<(String, String)>> {
        use Unit::*;
        let size = self.total().abs();
        let first = match self.between {
            Some((from, to)) => format!("{} → {}", show(from), show(to)),
            None => "Copy result".into(),
        };
        let plain: &[Unit] = match (self.months, self.seconds) {
            (0, seconds) if seconds % DAY == 0 => &[Day],
            (0, _) => &[Day, Hour, Minute, Second],
            (_, 0) => &[Year, Month],
            _ => &[Day],
        };
        let mut rows = vec![(self.split(plain)?, first)];
        let mut add = |wanted: bool, units: &[Unit], label: &str| {
            if let Some(text) = wanted.then(|| self.split(units)).flatten()
                && rows.iter().all(|(title, _)| *title != text)
            {
                rows.push((text, label.into()));
            }
        };
        add(self.months != 0, &[Day], "In days");
        add(size >= 7 * DAY, &[Week, Day], "In weeks and days");
        add(size >= 28 * DAY && self.between.is_some(), &[Year, Month, Day], "In months and days");
        add(size >= 3600, &[Hour], "In hours");
        add(size < DAY, &[Minute], "In minutes");
        Some(rows)
    }
}

#[derive(Debug, Clone, Copy)]
enum Value {
    Moment(DateTime),
    Length(Length),
}

fn seconds(from: DateTime, to: DateTime) -> i64 {
    to.duration_since(from).as_secs()
}

fn between(from: DateTime, to: DateTime) -> Length {
    Length { months: 0, seconds: seconds(from, to), between: Some((from, to)) }
}

fn show(moment: DateTime) -> String {
    let format = match (moment.time() == Time::midnight(), moment.second()) {
        (true, _) => "%-d %B %Y",
        (_, 0) => "%-d %B %Y, %H:%M",
        _ => "%-d %B %Y, %H:%M:%S",
    };
    moment.strftime(format).to_string()
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(String),
    Word(String),
    Plus,
    Minus,
}

fn tokens(input: &str) -> Option<Vec<Token>> {
    let text: Vec<char> = input.to_lowercase().chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&c) = text.get(at) {
        let run = |keep: fn(char) -> bool| text[at..].iter().copied().take_while(|c| keep(*c)).collect::<String>();
        if c.is_ascii_digit() {
            let iso: String = text[at..].iter().take(10).collect();
            let shaped = iso.len() == 10 && iso.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
            let number = if shaped { iso } else { run(|c| c.is_ascii_digit() || ".,/:".contains(c)) };
            at += number.len();
            found.push(Token::Number(number.trim_end_matches(['.', ',', '/', ':']).to_owned()));
        } else if c.is_alphabetic() {
            let word = run(char::is_alphabetic);
            at += word.chars().count();
            let ordinal = matches!(word.as_str(), "st" | "nd" | "rd" | "th") && matches!(found.last(), Some(Token::Number(_)));
            if !ordinal {
                found.push(Token::Word(word));
            }
        } else {
            match c {
                '+' => found.push(Token::Plus),
                '-' | '–' | '−' => found.push(Token::Minus),
                ',' | '.' => {}
                c if c.is_whitespace() => {}
                _ => return None,
            }
            at += 1;
        }
    }
    Some(found)
}

fn month(word: &str) -> Option<i8> {
    const NAMES: [&str; 12] = [
        "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november",
        "december",
    ];
    let at = NAMES.iter().position(|name| word == *name || word == &name[..3] || (word == "sept" && *name == "september"))?;
    i8::try_from(at + 1).ok()
}

fn year(text: &str) -> Option<i16> {
    let year: i16 = text.parse().ok()?;
    match text.len() {
        2 => Some(2000 + year),
        4 => Some(year),
        _ => None,
    }
}

fn amount(text: &str) -> Option<f64> {
    let mut groups = text.split(',');
    groups.next();
    // "8,228" is a thousands separator; "1,5" could be meant either way.
    groups.all(|group| group.split('.').next().is_some_and(|digits| digits.len() == 3)).then(|| text.replace(',', "").parse().ok())?
}

fn clock(text: &str) -> Option<Time> {
    let parts: Vec<i8> = text.split(':').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [hour, minute] => Time::new(hour, minute, 0, 0).ok(),
        [hour, minute, second] => Time::new(hour, minute, second, 0).ok(),
        _ => None,
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    now: DateTime,
}

impl Parser<'_> {
    fn number(&self, at: usize) -> Option<&str> {
        match self.tokens.get(at)? {
            Token::Number(text) => Some(text),
            _ => None,
        }
    }

    fn word(&self, at: usize) -> Option<&str> {
        match self.tokens.get(at)? {
            Token::Word(text) => Some(text),
            _ => None,
        }
    }

    fn skip(&mut self, count: usize) {
        self.tokens = &self.tokens[count..];
    }

    /// A date without a year is the next one, or the last one before `past` when that is given.
    fn on(&self, day: i8, month: i8, year: Option<i16>, past: Option<Date>) -> Option<Date> {
        if let Some(year) = year {
            return Date::new(year, month, day).ok();
        }
        let start = past.unwrap_or(self.now.date());
        // Eight years always contain a 29 February.
        (0..=8).find_map(|step| {
            let year = if past.is_some() { start.year() - step } else { start.year() + step };
            let found = Date::new(year, month, day).ok()?;
            (if past.is_some() { found <= start } else { found >= start }).then_some(found)
        })
    }

    fn date(&mut self, past: Option<Date>) -> Option<Date> {
        if let Some(name) = self.word(0) {
            let today = self.now.date();
            let relative = match name {
                "today" => Some(today),
                "tomorrow" => today.tomorrow().ok(),
                "yesterday" => today.yesterday().ok(),
                _ => None,
            };
            if relative.is_some() {
                self.skip(1);
                return relative;
            }
            let month = month(name)?;
            let next = self.number(1)?.to_owned();
            if next.len() == 4 {
                self.skip(2);
                return self.on(1, month, year(&next), past);
            }
            let written = self.year_at(2);
            self.skip(2 + usize::from(written.is_some()));
            return self.on(next.parse().ok()?, month, written, past);
        }
        let text = self.number(0)?.to_owned();
        if let Some(month) = self.word(1).and_then(month) {
            let written = self.year_at(2);
            self.skip(2 + usize::from(written.is_some()));
            return self.on(text.parse().ok()?, month, written, past);
        }
        self.skip(1);
        if text.contains('-') {
            return text.parse().ok();
        }
        let slashes = text.contains('/');
        let parts: Vec<&str> = text.split(if slashes { '/' } else { '.' }).collect();
        let (first, second, written) = match parts[..] {
            [first, second] => (first, second, None),
            [first, second, last] => (first, second, Some(year(last)?)),
            _ => return None,
        };
        let (first, second) = (first.parse().ok()?, second.parse().ok()?);
        // Day first, unless only the American order makes sense.
        let (day, month) = if slashes && second > 12 { (second, first) } else { (first, second) };
        self.on(day, month, written, past)
    }

    fn year_at(&self, at: usize) -> Option<i16> {
        let amount = self.word(at + 1).is_some_and(|word| Unit::parse(word).is_some());
        self.number(at).filter(|_| !amount).and_then(year)
    }

    fn term(&mut self, past: Option<Date>) -> Option<Value> {
        let mut length = None::<Length>;
        while let Some(unit) = self.word(1).and_then(Unit::parse) {
            let Some(part) = self.number(0) else { break };
            let part = Length::of(amount(part)?, unit)?;
            length = Some(length.unwrap_or_default().plus(part, 1)?);
            let and = self.word(2) == Some("and") && self.number(3).is_some();
            self.skip(2 + usize::from(and));
        }
        if let Some(length) = length {
            return Some(Value::Length(length));
        }
        if self.word(0) == Some("now") {
            self.skip(1);
            return Some(Value::Moment(self.now));
        }
        if let Some(time) = self.number(0).filter(|text| text.contains(':')).map(clock) {
            self.skip(1);
            return Some(Value::Moment(self.now.date().to_datetime(time?)));
        }
        let date = self.date(past)?;
        let at = usize::from(self.word(0) == Some("at"));
        let time = match self.number(at).filter(|text| text.contains(':')).map(clock) {
            Some(time) => {
                self.skip(at + 1);
                time?
            }
            None => Time::midnight(),
        };
        Some(Value::Moment(date.to_datetime(time)))
    }
}

fn apply(left: Value, right: Value, sign: i64) -> Option<Value> {
    use Value::{Length as L, Moment as M};
    Some(match (left, right) {
        (M(moment), L(length)) | (L(length), M(moment)) if sign == 1 || matches!(left, M(_)) => {
            let months = Span::new().try_months(length.months.checked_mul(sign)?).ok()?;
            let moved = moment.checked_add(months).ok()?;
            M(moved.checked_add(SignedDuration::from_secs(length.seconds.checked_mul(sign)?)).ok()?)
        }
        (M(to), M(from)) if sign == -1 => L(between(from, to)),
        (L(a), L(b)) => L(a.plus(b, sign)?),
        _ => return None,
    })
}

fn units(tokens: &[Token]) -> Option<Vec<Unit>> {
    let words = tokens.iter().filter(|token| !matches!(token, Token::Word(word) if word == "and"));
    let units = words.map(|token| match token {
        Token::Word(word) => Unit::parse(word),
        _ => None,
    });
    units.collect::<Option<Vec<_>>>().filter(|units| !units.is_empty())
}

/// Results as title and subtitle, the main one first. None if the input is not about dates.
pub fn calculate(input: &str, now: DateTime) -> Option<Vec<(String, String)>> {
    if input.len() > 200 {
        return None;
    }
    let all = tokens(input)?;
    let at = |names: &[&str]| all.iter().rposition(|token| matches!(token, Token::Word(word) if names.contains(&word.as_str())));

    // "days until 20 august", "weeks since 1 may"
    if let Some(split) = at(&["until", "till", "since"]) {
        let wanted = units(&all[..split])?;
        let since = all[split] == Token::Word("since".into());
        let mut parser = Parser { tokens: &all[split + 1..], now };
        let Value::Moment(moment) = parser.term(since.then_some(now.date()))? else { return None };
        if !parser.tokens.is_empty() {
            return None;
        }
        let today = if moment.time() == Time::midnight() { now.date().to_datetime(Time::midnight()) } else { now };
        let (from, to) = if since { (moment, today) } else { (today, moment) };
        return Some(vec![(between(from, to).split(&wanted)?, format!("{} → {}", show(from), show(to)))]);
    }

    let target = at(&["in", "to", "into", "as"]).and_then(|split| Some((split, units(&all[split + 1..])?)));
    let (expression, wanted) = match target {
        Some((split, wanted)) => (&all[..split], Some(wanted)),
        None => (&all[..], None),
    };
    let mut parser = Parser { tokens: expression, now };
    let first = parser.term(None)?;
    let mut value = first;
    let calculated = !parser.tokens.is_empty();
    while let Some(operator) = parser.tokens.first() {
        let sign = match operator {
            Token::Plus => 1,
            Token::Minus => -1,
            _ => return None,
        };
        parser.skip(1);
        let past = match value {
            Value::Moment(moment) if sign == -1 => Some(moment.date()),
            _ => None,
        };
        value = apply(value, parser.term(past)?, sign)?;
    }
    match (value, wanted) {
        (Value::Moment(moment), None) if calculated => {
            let from = match first {
                Value::Moment(first) => format!(" · from {}", show(first)),
                Value::Length(_) => String::new(),
            };
            Some(vec![(show(moment), format!("{}{from}", moment.strftime("%A")))])
        }
        (Value::Moment(_), None) => None,
        // "20 august in weeks" is how far away it is.
        (Value::Moment(moment), Some(wanted)) => {
            let today = now.date().to_datetime(Time::midnight());
            Some(vec![(between(today, moment).split(&wanted)?, format!("{} → {}", show(today), show(moment)))])
        }
        (Value::Length(length), Some(wanted)) => {
            let subtitle = match length.between {
                Some((from, to)) => format!("{} → {}", show(from), show(to)),
                None => "Copy result".into(),
            };
            Some(vec![(length.split(&wanted)?, subtitle)])
        }
        (Value::Length(length), None) => {
            // "2 min" alone may well be the name of something; "8228 hours" is worth converting.
            let converts = match expression {
                [Token::Number(_), Token::Word(unit)] => match Unit::parse(unit)? {
                    Unit::Second => length.seconds >= 60,
                    Unit::Minute => length.seconds >= 3600,
                    Unit::Hour => length.seconds >= DAY,
                    Unit::Day => length.seconds >= 7 * DAY,
                    Unit::Week | Unit::Month | Unit::Year => true,
                },
                _ => true,
            };
            let mut rows = length.rows().filter(|_| converts)?;
            let typed = input.trim().to_lowercase();
            rows.retain(|(title, _)| *title != typed);
            Some(rows).filter(|rows| !rows.is_empty())
        }
    }
}

pub fn now() -> DateTime {
    let now = jiff::Zoned::now().datetime();
    now.date().to_datetime(time(now.hour(), now.minute(), 0, 0))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn rows(input: &str) -> Vec<String> {
        // A Friday.
        let now = date(2026, 12, 25).at(14, 30, 0, 0);
        calculate(input, now).unwrap_or_default().into_iter().map(|(title, _)| title).collect()
    }

    #[test]
    fn dates_and_lengths() {
        for (input, expected) in [
            ("20 august 2027 + 768 days", "26 September 2029"),
            ("20.08.27 + 8228 hours", "27 July 2028, 20:00"),
            ("20 august - today", "238 days"),
            ("August 20th, 2027 - 1 week", "13 August 2027"),
            ("2027-08-20 - 2027-08-01", "19 days"),
            ("8/20/2027 + 1 day", "21 August 2027"),
            ("31 jan 2027 + 1 month", "28 February 2027"),
            ("today + 2 weeks 3 days", "11 January 2027"),
            ("today - 1 december", "24 days"),
            ("1 march - 20 august", "193 days"),
            ("29 feb - today", "431 days"),
            ("today - 20.08.2027", "-238 days"),
            ("now + 90 min", "25 December 2026, 16:00"),
            ("17:30 - 9:00", "8 hours 30 minutes"),
            ("20 aug 2027 10:00 - 19 aug 2027", "1 day 10 hours"),
            ("1.5 hours + 45 min", "2 hours 15 minutes"),
            ("today - today", "0 days"),
        ] {
            assert_eq!(rows(input).first().map(String::as_str), Some(expected), "{input}");
        }
        assert_eq!(rows("20 august - today"), ["238 days", "34 weeks", "7 months 26 days", "5712 hours"]);
    }

    #[test]
    fn conversions() {
        for (input, expected) in [
            ("8228 hours in days", "342.8333 days"),
            ("8,228 hours to weeks days hours", "48 weeks 6 days 20 hours"),
            ("20 august - today in weeks", "34 weeks"),
            ("20 august - today in months and days", "7 months 26 days"),
            ("20 august in hours", "5712 hours"),
            ("days until 20 august", "238 days"),
            ("weeks days since 1 december", "3 weeks 3 days"),
            ("18 months in years", "1.5 years"),
            ("3 months in days", "≈ 91.3106 days"),
            ("400 days in years", "≈ 1.0952 years"),
            ("8228 hours", "342 days 20 hours"),
        ] {
            assert_eq!(rows(input).first().map(String::as_str), Some(expected), "{input}");
        }
    }

    #[test]
    fn everything_else_is_left_alone() {
        for input in [
            "", "2 min", "2min", "today", "august", "20 august", "20.08.27", "31.02.27 + 1 day", "20 august +", "in days",
            "20 august + 5", "notes to self", "days", "99999999999999 days in weeks", "today + 9999999 years",
            "20 august + 21 august", "3 days - today", "1,5 hours in days", "25:00 - now", "café – 5",
        ] {
            assert_eq!(rows(input), Vec::<String>::new(), "{input}");
        }
    }
}
