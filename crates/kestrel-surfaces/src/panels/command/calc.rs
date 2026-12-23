//! The calculator (`=`, or a sum typed bare and answered on top), as Spotlight's, Raycast's and
//! KRunner's: + - * / % ^ and brackets as people write them; functions (sqrt, cbrt, abs, sin,
//! cos, tan, asin, acos, atan, ln, log, log2, exp, floor, ceil, round, and n!) and the
//! constants pi (π) and e; a programmer's numbers (0x / 0b / 0o, `&`, `|`, `xor`, `<<`, `>>`,
//! "255 in hex|bin|oct|dec"); Unix time ("1734190000 in date", "now in unix"); and text
//! ("base64 …", "unbase64 …", "urlencode …", "urldecode …"). Conversions build on its numbers
//! (`convert`, "2*3 km in mi").
//!
//! Angles are degrees, as on a pocket calculator and in Spotlight: `sin 30` is 0.5, and the
//! inverse functions answer in degrees; the answer's line says "Angles in degrees". A value in
//! radians says so with `rad`, which takes everything before it in its brackets
//! (`sin(pi/2 rad)` is 1, `1 rad` is 57.2958). KRunner (libqalculate) reads radians; the
//! person typing `sin 30` into a launcher means degrees.
//!
//! Whole numbers stay exact while they fit 128 bits (a mask, a permission, 2^100); a fraction,
//! or a result past that, is 64-bit floating point. A sum with no answer (a division by zero,
//! the root of a negative, a number too big, a word it does not know, text that decodes to
//! bytes) has no row: nothing rather than a wrong number.

use super::convert::{Answer, Know};
use crate::placeholders::url_encode;

/// The functions, as typed (lowercase).
const FUNCTIONS: [&str; 16] = [
    "sqrt", "cbrt", "abs", "sin", "cos", "tan", "asin", "acos", "atan", "ln", "log", "log2", "exp",
    "floor", "ceil", "round",
];

/// What the text after the last "in" turns a number into.
const TARGETS: [&str; 10] = [
    "hex",
    "hexadecimal",
    "bin",
    "binary",
    "oct",
    "octal",
    "dec",
    "decimal",
    "date",
    "unix",
];

/// The words that turn the rest of the query into text: (word, the answer's line).
const TEXT: [(&str, &str); 4] = [
    ("base64", "Base64"),
    ("unbase64", "From base64"),
    ("urlencode", "URL-encoded"),
    ("urldecode", "URL-decoded"),
];

/// Brackets, signs and functions nested deeper than this have no answer (a pasted wall of
/// "(((" must not run the parser's recursion out of stack).
const MAX_DEPTH: usize = 100;

/// The answer to `q` as a calculation: a sum, a base or Unix time conversion, or a text
/// transform. None: no answer (a conversion may still be one: `convert`).
pub fn solve(q: &str, k: &Know<'_>) -> Option<Answer> {
    let q = q.trim();
    if let Some((word, rest)) = q.split_once(char::is_whitespace)
        && let Some((_, note)) = TEXT.iter().find(|(w, _)| word.eq_ignore_ascii_case(w))
    {
        return text(&word.to_ascii_lowercase(), rest.trim_start())
            .map(|t| Answer::new(t, (*note).to_string()));
    }
    if let Some((lhs, target)) = split_in(q) {
        let target = target.to_ascii_lowercase();
        let base = |radix| {
            Some(Answer::new(
                in_base(eval_num(lhs)?.0, radix)?,
                String::new(),
            ))
        };
        return match target.as_str() {
            "hex" | "hexadecimal" => base(16),
            "bin" | "binary" => base(2),
            "oct" | "octal" => base(8),
            "dec" | "decimal" => Some(Answer::new(number(eval_num(lhs)?.0), String::new())),
            "date" => unix_date(lhs, k),
            "unix" => unix_time(lhs, k),
            _ => None,
        };
    }
    let (v, angles) = eval_num(q)?;
    let note = if angles { "Angles in degrees" } else { "" };
    Some(Answer::new(number(v), note.to_string()))
}

/// Whether `q`, typed with no `=`, is meant as a calculation: it starts with a number, a
/// bracket or a sign and is not a plain number (answered "7" on top, Enter copied 7 instead of
/// starting "7-Zip"); or it starts with a function ("sqrt 2", "sin(30)") or a text word
/// ("base64 hi"); or it asks for a base or Unix time ("now in unix"). A constant alone ("e",
/// "pi") is someone finding an app.
pub fn bare(q: &str) -> bool {
    let q = q.trim();
    let first = q.chars().next();
    let word: String = q
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    (first.is_some_and(|c| c.is_ascii_digit() || matches!(c, '(' | '.' | '-'))
        && q.parse::<f64>().is_err())
        || (FUNCTIONS.contains(&word.as_str())
            && q[word.len()..].starts_with(|c: char| c == '(' || c.is_whitespace()))
        || (TEXT.iter().any(|(w, _)| *w == word)
            && q[word.len()..].starts_with(char::is_whitespace))
        || split_in(q).is_some_and(|(_, t)| TARGETS.contains(&t.to_ascii_lowercase().as_str()))
}

/// The value of a sum (the amount of a conversion, too).
pub fn eval(expr: &str) -> Option<f64> {
    eval_num(expr).map(|(v, _)| v.real())
}

/// A sum's answer as text (`solve` without what needs the clock): for tests.
#[cfg(test)]
pub fn calc(expr: &str) -> Option<String> {
    eval_num(expr).map(|(v, _)| number(v))
}

/// "255 in hex" → ("255", "hex"): split at the last " in ", " to " or " as ".
fn split_in(q: &str) -> Option<(&str, &str)> {
    // ASCII lowercase keeps every byte where it was.
    let l = q.to_ascii_lowercase();
    [" in ", " to ", " as "]
        .iter()
        .filter_map(|w| l.rfind(w).map(|i| (i, w.len())))
        .max_by_key(|(i, _)| *i)
        .map(|(i, n)| (q[..i].trim(), q[i + n..].trim()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
}

// --- Numbers ---------------------------------------------------------------------------------

/// A whole number, exact, or anything else as floating point.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Num {
    Int(i128),
    Real(f64),
}

impl Num {
    fn real(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Real(r) => r,
        }
    }

    /// Its whole value (a real with no fraction too, within 2^63), for bits and bases.
    fn int(self) -> Option<i128> {
        match self {
            Num::Int(i) => Some(i),
            Num::Real(r) if r.fract() == 0.0 && r.abs() < 9.2e18 => Some(r as i128),
            Num::Real(_) => None,
        }
    }
}

/// `a op b`: exact on whole numbers while the answer is whole and fits, else floating point.
fn arith(a: Num, b: Num, op: &str) -> Option<Num> {
    if let (Num::Int(x), Num::Int(y)) = (a, b) {
        if y == 0 && matches!(op, "/" | "%") {
            return None;
        }
        let exact = match op {
            "+" => x.checked_add(y),
            "-" => x.checked_sub(y),
            "*" => x.checked_mul(y),
            "/" => (x.checked_rem(y) == Some(0))
                .then(|| x.checked_div(y))
                .flatten(),
            "%" => x.checked_rem(y),
            "^" => u32::try_from(y).ok().and_then(|e| x.checked_pow(e)),
            _ => None,
        };
        if let Some(v) = exact {
            return Some(Num::Int(v));
        }
    }
    let (x, y) = (a.real(), b.real());
    let v = match op {
        "+" => x + y,
        "-" => x - y,
        "*" => x * y,
        "/" if y != 0.0 => x / y,
        "%" if y != 0.0 => x % y,
        "^" => x.powf(y),
        _ => return None,
    };
    v.is_finite().then_some(Num::Real(v))
}

/// A whole number's bits, `a op b`.
fn bits(a: Num, b: Num, op: &str) -> Option<Num> {
    let (x, y) = (a.int()?, b.int()?);
    Some(Num::Int(match op {
        "&" => x & y,
        "|" => x | y,
        "xor" => x ^ y,
        // Shifted past 127 bits, or a bit pushed off the top: no answer.
        "<<" => x.checked_mul(1i128.checked_shl(u32::try_from(y).ok().filter(|n| *n < 127)?)?)?,
        ">>" => x >> u32::try_from(y).ok().filter(|n| *n < 128)?,
        _ => return None,
    }))
}

/// n! for a whole n up to 170 (171! is past floating point).
fn factorial(v: Num) -> Option<Num> {
    let n = v.int()?;
    if !(0..=170).contains(&n) {
        return None;
    }
    let mut acc: i128 = 1;
    for k in 2..=n {
        match acc.checked_mul(k) {
            Some(a) => acc = a,
            None => {
                return Some(Num::Real((k..=n).fold(acc as f64, |a, k| a * k as f64)));
            }
        }
    }
    Some(Num::Int(acc))
}

/// sin of `x` degrees, exact on the axes (sin 180 is 0, not 1.2e-16).
fn sin_deg(x: f64) -> f64 {
    let r = x.rem_euclid(360.0);
    let quarter = r / 90.0;
    if (quarter - quarter.round()).abs() < 1e-9 {
        return [0.0, 1.0, 0.0, -1.0][quarter.round() as usize % 4];
    }
    r.to_radians().sin()
}

fn cos_deg(x: f64) -> f64 {
    sin_deg(x + 90.0)
}

/// `name(v)`; None where it has no value (the root of a negative, tan 90, log 0).
fn apply(name: &str, v: Num) -> Option<Num> {
    let whole = |f: fn(f64) -> f64| match v {
        Num::Int(_) => Some(v),
        Num::Real(r) => Some(Num::Real(f(r))),
    };
    let x = v.real();
    let r = match name {
        "abs" => {
            return match v {
                Num::Int(i) => i.checked_abs().map(Num::Int),
                Num::Real(r) => Some(Num::Real(r.abs())),
            };
        }
        "floor" => return whole(f64::floor),
        "ceil" => return whole(f64::ceil),
        "round" => return whole(f64::round),
        "sqrt" if x >= 0.0 => x.sqrt(),
        "cbrt" => x.cbrt(),
        "sin" => sin_deg(x),
        "cos" => cos_deg(x),
        "tan" => {
            let c = cos_deg(x);
            if c == 0.0 {
                return None;
            }
            sin_deg(x) / c
        }
        "asin" => x.asin().to_degrees(),
        "acos" => x.acos().to_degrees(),
        "atan" => x.atan().to_degrees(),
        "ln" if x > 0.0 => x.ln(),
        "log" if x > 0.0 => x.log10(),
        "log2" if x > 0.0 => x.log2(),
        "exp" => x.exp(),
        _ => return None,
    };
    r.is_finite().then_some(Num::Real(r))
}

/// A number as people read it: a whole one in full, a fraction to ten places with no trailing
/// zeros, a huge one in scientific notation.
fn number(v: Num) -> String {
    let r = match v {
        Num::Int(i) => return i.to_string(),
        Num::Real(r) => r,
    };
    if r.abs() >= 1e21 {
        let s = format!("{r:.10e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = if m.contains('.') {
            m.trim_end_matches('0').trim_end_matches('.')
        } else {
            m
        };
        return format!("{m}e{e}");
    }
    if (r - r.round()).abs() < 1e-9 && r.abs() < 1e15 {
        return format!("{}", r.round() as i64);
    }
    let s = format!("{r:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// A whole number in base 16, 2 or 8, with its prefix ("0xFF"); a negative one with its sign.
fn in_base(v: Num, radix: u32) -> Option<String> {
    let n = v.int()?;
    let sign = if n < 0 { "-" } else { "" };
    let m = n.unsigned_abs();
    Some(match radix {
        16 => format!("{sign}0x{m:X}"),
        2 => format!("{sign}0b{m:b}"),
        _ => format!("{sign}0o{m:o}"),
    })
}

// --- Reading a sum ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(Num),
    /// A function, a constant or `rad` (lowercase).
    Word(String),
    Sym(&'static str),
}

/// `expr` as numbers, words and symbols; None at anything else.
fn tokens(expr: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = expr.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || ch == '.' {
            let (n, next) = literal(&c, i)?;
            out.push(Tok::Num(n));
            i = next;
        } else if ch.is_alphabetic() {
            let start = i;
            while c.get(i).is_some_and(|c| c.is_alphabetic()) {
                i += 1;
            }
            let mut w: String = c[start..i].iter().collect::<String>().to_lowercase();
            // A name that ends in digits (log2) is one word; "x2" is times 2.
            let mut end = i;
            while c.get(end).is_some_and(char::is_ascii_digit) {
                end += 1;
            }
            let longer = format!("{w}{}", c[i..end].iter().collect::<String>());
            if end > i && FUNCTIONS.contains(&longer.as_str()) {
                w = longer;
                i = end;
            }
            out.push(match w.as_str() {
                "x" => Tok::Sym("*"),
                "xor" => Tok::Sym("xor"),
                _ => Tok::Word(w),
            });
        } else if c.get(i + 1) == Some(&ch) && matches!(ch, '<' | '>') {
            out.push(Tok::Sym(if ch == '<' { "<<" } else { ">>" }));
            i += 2;
        } else {
            out.push(Tok::Sym(match ch {
                '+' => "+",
                '-' | '−' => "-",
                '*' | '×' => "*",
                '/' | '÷' => "/",
                '%' => "%",
                '^' => "^",
                '(' => "(",
                ')' => ")",
                '!' => "!",
                '&' => "&",
                '|' => "|",
                '°' => "°",
                _ => return None,
            }));
            i += 1;
        }
    }
    Some(out)
}

/// The number written at `c[i..]` and where it ends: 0x / 0b / 0o whole numbers (with `_`
/// between digits), or decimals ("1.5", ".5", digits grouped with spaces: "1 000").
fn literal(c: &[char], i: usize) -> Option<(Num, usize)> {
    let radix = match (c[i], c.get(i + 1).map(char::to_ascii_lowercase)) {
        ('0', Some('x')) => 16,
        ('0', Some('b')) => 2,
        ('0', Some('o')) => 8,
        _ => 10,
    };
    if radix != 10 && c.get(i + 2).is_some_and(|d| d.is_digit(radix)) {
        let mut j = i + 2;
        while c.get(j).is_some_and(|d| d.is_digit(radix) || *d == '_') {
            j += 1;
        }
        // "0x1g", "0b102": no number.
        if c.get(j).is_some_and(|d| d.is_alphanumeric()) {
            return None;
        }
        let digits: String = c[i + 2..j].iter().filter(|d| **d != '_').collect();
        return Some((Num::Int(i128::from_str_radix(&digits, radix).ok()?), j));
    }
    let mut j = i;
    let mut text = String::new();
    loop {
        while c.get(j).is_some_and(|d| d.is_ascii_digit() || *d == '.') {
            text.push(c[j]);
            j += 1;
        }
        let mut k = j;
        while c.get(k) == Some(&' ') {
            k += 1;
        }
        if k > j && c.get(k).is_some_and(char::is_ascii_digit) {
            j = k;
            continue;
        }
        break;
    }
    let n = match text.parse::<i128>() {
        Ok(v) => Num::Int(v),
        Err(_) => Num::Real(text.parse().ok()?),
    };
    Some((n, j))
}

/// A sum's value, and whether it used angles (its answer says they are degrees).
fn eval_num(expr: &str) -> Option<(Num, bool)> {
    let t = tokens(expr)?;
    if t.is_empty() {
        return None;
    }
    let mut p = Parser {
        t,
        i: 0,
        depth: 0,
        angles: false,
    };
    let v = p.group()?;
    (p.i == p.t.len() && v.real().is_finite()).then_some((v, p.angles))
}

/// Precedence, lowest first: `rad` (on everything before it in its brackets), `|`, `xor`,
/// `&`, `<<` `>>`, `+` `-`, `*` `/` `%`, `^` (right to left), a sign, `!` and `°`; a function
/// takes the bracket or the signed number right after it.
struct Parser {
    t: Vec<Tok>,
    i: usize,
    depth: usize,
    angles: bool,
}

impl Parser {
    fn eat(&mut self, s: &str) -> bool {
        let hit = matches!(self.t.get(self.i), Some(Tok::Sym(x)) if *x == s);
        self.i += usize::from(hit);
        hit
    }

    fn eat_word(&mut self, w: &str) -> bool {
        let hit = matches!(self.t.get(self.i), Some(Tok::Word(x)) if x == w);
        self.i += usize::from(hit);
        hit
    }

    /// One level deeper; None past `MAX_DEPTH`.
    fn deeper(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())
    }

    /// A whole expression (at the top or in brackets), in radians when it ends in `rad`.
    fn group(&mut self) -> Option<Num> {
        let v = self.or()?;
        Some(self.radians(v))
    }

    /// `v` read as radians if `rad` follows: its value in degrees.
    fn radians(&mut self, v: Num) -> Num {
        if self.eat_word("rad") {
            self.angles = true;
            return Num::Real(v.real().to_degrees());
        }
        v
    }

    fn or(&mut self) -> Option<Num> {
        let mut v = self.xor()?;
        while self.eat("|") {
            v = bits(v, self.xor()?, "|")?;
        }
        Some(v)
    }

    fn xor(&mut self) -> Option<Num> {
        let mut v = self.and()?;
        while self.eat("xor") {
            v = bits(v, self.and()?, "xor")?;
        }
        Some(v)
    }

    fn and(&mut self) -> Option<Num> {
        let mut v = self.shift()?;
        while self.eat("&") {
            v = bits(v, self.shift()?, "&")?;
        }
        Some(v)
    }

    fn shift(&mut self) -> Option<Num> {
        let mut v = self.sum()?;
        loop {
            if self.eat("<<") {
                v = bits(v, self.sum()?, "<<")?;
            } else if self.eat(">>") {
                v = bits(v, self.sum()?, ">>")?;
            } else {
                return Some(v);
            }
        }
    }

    fn sum(&mut self) -> Option<Num> {
        let mut v = self.product()?;
        loop {
            if self.eat("+") {
                v = arith(v, self.product()?, "+")?;
            } else if self.eat("-") {
                v = arith(v, self.product()?, "-")?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<Num> {
        let mut v = self.power()?;
        loop {
            let op = ["*", "/", "%"].into_iter().find(|op| self.eat(op));
            match op {
                Some(op) => v = arith(v, self.power()?, op)?,
                None => return Some(v),
            }
        }
    }

    fn power(&mut self) -> Option<Num> {
        let b = self.unary()?;
        if self.eat("^") {
            self.deeper()?;
            let e = self.power()?;
            self.depth -= 1;
            return arith(b, e, "^");
        }
        Some(b)
    }

    fn unary(&mut self) -> Option<Num> {
        if self.eat("-") {
            self.deeper()?;
            let v = match self.unary()? {
                Num::Int(i) => Num::Int(i.checked_neg()?),
                Num::Real(r) => Num::Real(-r),
            };
            self.depth -= 1;
            return Some(v);
        }
        let mut v = self.atom()?;
        loop {
            if self.eat("!") {
                v = factorial(v)?;
            } else if self.eat("°") {
                self.angles = true;
            } else {
                return Some(v);
            }
        }
    }

    fn atom(&mut self) -> Option<Num> {
        if self.eat("(") {
            self.deeper()?;
            let v = self.group()?;
            self.depth -= 1;
            return self.eat(")").then_some(v);
        }
        match self.t.get(self.i).cloned()? {
            Tok::Num(n) => {
                self.i += 1;
                Some(n)
            }
            Tok::Word(w) => {
                self.i += 1;
                match w.as_str() {
                    "pi" | "π" => Some(Num::Real(std::f64::consts::PI)),
                    "e" => Some(Num::Real(std::f64::consts::E)),
                    f if FUNCTIONS.contains(&f) => {
                        self.deeper()?;
                        // Its bracket (`rad` inside it), or the signed number after it
                        // (`sin 1.2 rad`).
                        let arg = if matches!(self.t.get(self.i), Some(Tok::Sym("("))) {
                            self.atom()?
                        } else {
                            let v = self.unary()?;
                            self.radians(v)
                        };
                        self.depth -= 1;
                        if matches!(f, "sin" | "cos" | "tan" | "asin" | "acos" | "atan") {
                            self.angles = true;
                        }
                        apply(f, arg)
                    }
                    _ => None,
                }
            }
            Tok::Sym(_) => None,
        }
    }
}

// --- Unix time -------------------------------------------------------------------------------

/// "1734190000 in date": the moment a Unix time is, here. Thirteen digits and more (1e11 and
/// up, past the year 5138 in seconds) are milliseconds, as JavaScript's and Java's clocks give
/// them.
fn unix_date(lhs: &str, k: &Know<'_>) -> Option<Answer> {
    let n = i64::try_from(eval_num(lhs)?.0.int()?).ok()?;
    let ms = n.unsigned_abs() >= 100_000_000_000;
    let t = if ms {
        jiff::Timestamp::from_millisecond(n)
    } else {
        jiff::Timestamp::from_second(n)
    }
    .ok()?;
    let here = t.to_zoned_datetime(k.zones.local.clone()?);
    let time = if k.h12 { "%-I:%M:%S %p" } else { "%H:%M:%S" };
    Some(Answer::new(
        here.strftime(&format!("%a %-d %b %Y {time}")).to_string(),
        format!(
            "{} \u{b7} {}",
            if ms { "Milliseconds" } else { "Seconds" },
            here.strftime("UTC%:z")
        ),
    ))
}

/// "now in unix", "2026-12-25 in unix", "dec 25 10:30 in unix", "2026-12-25T10:00:00Z in
/// unix": the Unix time of a moment (a day and a time without a zone are here).
fn unix_time(lhs: &str, k: &Know<'_>) -> Option<Answer> {
    let l = lhs.to_lowercase();
    let t = if l == "now" {
        k.now
    } else if let Ok(t) = lhs.parse::<jiff::Timestamp>() {
        t
    } else {
        let zone = k.zones.local.clone()?;
        let today = k.now.to_zoned_datetime(zone.clone()).date();
        let clock = |s: &str| {
            ["%H:%M:%S", "%H:%M"]
                .iter()
                .find_map(|f| jiff::civil::Time::strptime(f, s).ok())
        };
        let (day, time) = match l.rsplit_once(' ').and_then(|(d, t)| Some((d, clock(t)?))) {
            Some(dt) => dt,
            None => (l.as_str(), jiff::civil::Time::midnight()),
        };
        let date = super::convert::day(day, today, true)?;
        zone.to_zoned_datetime(date.to_datetime(time))
            .ok()?
            .timestamp()
    };
    Some(Answer::new(t.as_second().to_string(), "Unix time".into()))
}

// --- Text --------------------------------------------------------------------------------------

/// A text word's answer for `rest`: None where it has none (not base64, not UTF-8 text, a
/// broken %-escape).
fn text(word: &str, rest: &str) -> Option<String> {
    use base64::Engine;
    if rest.is_empty() {
        return None;
    }
    let t = match word {
        "base64" => base64::engine::general_purpose::STANDARD.encode(rest),
        "unbase64" => unbase64(rest)?,
        "urlencode" => url_encode(rest),
        "urldecode" => url_decode(rest)?,
        _ => return None,
    };
    // Bytes that are not text (a picture, a key) have no row: shown, they were garbage.
    (!t.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r')))
    .then_some(t)
}

/// Base64 to text: padded or not, the URL-safe alphabet (JWTs) read as the same letters.
fn unbase64(s: &str) -> Option<String> {
    use base64::Engine;
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    const ANY_PADDING: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let s: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    String::from_utf8(ANY_PADDING.decode(s).ok()?).ok()
}

/// Percent-encoded text back; None at a broken escape or bytes that are no UTF-8. A `+` stays
/// a `+` (RFC 3986; only forms write a space so).
fn url_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::super::convert::{Know, Zones};
    use super::{bare, calc, solve};

    fn is(expr: &str, want: &str) {
        assert_eq!(calc(expr).as_deref(), Some(want), "{expr}");
    }

    fn zones() -> Zones {
        Zones {
            local: jiff::tz::TimeZone::get("Asia/Kolkata").ok(),
            ..Zones::default()
        }
    }

    /// 2026-12-14 12:00 UTC.
    fn know(z: &Zones) -> Know<'_> {
        Know {
            zones: z,
            rates: None,
            rates_error: None,
            h12: false,
            now: jiff::Timestamp::from_second(1_797_249_600).unwrap(),
        }
    }

    fn says(q: &str) -> Option<(String, String)> {
        let z = zones();
        solve(q, &know(&z)).map(|a| (a.text, a.note))
    }

    fn answer(q: &str) -> Option<String> {
        says(q).map(|(t, _)| t)
    }

    #[test]
    fn the_same_level_goes_left_to_right() {
        is("10-3-2", "5");
        is("100/10/2", "5");
        is("2*3/4", "1.5");
        is("17%5*2", "4");
    }

    #[test]
    fn powers_go_right_to_left_and_may_be_negative() {
        is("2^3^2", "512");
        is("2^-1", "0.5");
        is("4^0.5", "2");
        is("(2^3)^2", "64");
    }

    #[test]
    fn signs() {
        is("--3", "3");
        is("-(2+3)", "-5");
        is("2*-3", "-6");
        is("3--1", "4");
    }

    #[test]
    fn every_way_of_writing_times_and_divide() {
        is("3x4", "12");
        is("3 x 4", "12");
        is("3×4", "12");
        is("8÷2", "4");
        is("10%3", "1");
        is("7.5%2", "1.5");
    }

    #[test]
    fn decimals_read_as_people_write_them() {
        is("0.1+0.2", "0.3");
        is(".5*2", "1");
        is("1/3", "0.3333333333");
        is("  1 +  2 ", "3");
        is("1 000 + 1", "1001");
        is("10^20", "100000000000000000000");
    }

    #[test]
    fn whole_numbers_stay_exact_and_huge_ones_read_in_powers_of_ten() {
        is("2^100", "1267650600228229401496703205376");
        is("99999999999999999 + 1", "100000000000000000");
        is("2^1000", "1.0715086072e301");
        is("7/2", "3.5");
        is("-7%3", "-1");
    }

    #[test]
    fn functions_and_constants() {
        is("sqrt 16", "4");
        is("sqrt(2)", "1.4142135624");
        is("cbrt(-27)", "-3");
        is("abs(-4.5)", "4.5");
        is("ln(e)", "1");
        is("log 1000", "3");
        is("log2(1024)", "10");
        is("exp(0)", "1");
        is("floor(2.7) + ceil(2.1) + round(2.5)", "8");
        is("2*pi", "6.2831853072");
        is("π", "3.1415926536");
        is("sqrt 16 + 9", "13");
        is("SQRT(16)", "4");
    }

    #[test]
    fn angles_are_degrees_unless_said_radians() {
        is("sin 30", "0.5");
        is("sin(180)", "0");
        is("cos(90)", "0");
        is("tan 45", "1");
        is("cos(60)^2", "0.25");
        is("asin(1)", "90");
        is("atan(1)", "45");
        is("sin(pi/2 rad)", "1");
        is("sin 1.5707963268 rad", "1");
        is("1 rad", "57.2957795131");
        is("sin(30°)", "0.5");
        assert_eq!(
            says("sin 30"),
            Some(("0.5".into(), "Angles in degrees".into()))
        );
        assert_eq!(says("2+2"), Some(("4".into(), String::new())));
    }

    #[test]
    fn factorials() {
        is("5!", "120");
        is("0!", "1");
        is("3!^2", "36");
        is("2^3!", "64");
        is("-3!", "-6");
        is("33!", "8683317618811886495518194401280000000");
        assert!(calc("34!").unwrap().contains('e'));
    }

    #[test]
    fn programmer_numbers() {
        is("0xFF", "255");
        is("0b1010 + 0o17", "25");
        is("0xdead_beef", "3735928559");
        is("0xF0 | 0x0F", "255");
        is("0xFF & 0b1010", "10");
        is("6 xor 3", "5");
        is("1 << 10", "1024");
        is("1024 >> 3", "128");
        // Shifts below sums, and the bit operators below them (as C and Python).
        is("1 << 2 + 1", "8");
        is("1 | 2 & 3", "3");
        assert_eq!(answer("255 in hex").as_deref(), Some("0xFF"));
        assert_eq!(answer("0xff in dec").as_deref(), Some("255"));
        assert_eq!(answer("10 in bin").as_deref(), Some("0b1010"));
        assert_eq!(answer("64 to oct").as_deref(), Some("0o100"));
        assert_eq!(answer("-255 in hex").as_deref(), Some("-0xFF"));
        assert_eq!(answer("0b1111 * 2 in hex").as_deref(), Some("0x1E"));
    }

    #[test]
    fn unix_time_both_ways() {
        assert_eq!(
            says("1734190000 in date"),
            Some((
                "Sat 14 Dec 2024 20:56:40".into(),
                "Seconds \u{b7} UTC+05:30".into()
            ))
        );
        assert_eq!(
            answer("1734190000000 in date").as_deref(),
            Some("Sat 14 Dec 2024 20:56:40")
        );
        assert_eq!(answer("now in unix").as_deref(), Some("1797249600"));
        assert_eq!(
            answer("2024-12-14 20:56:40 in unix").as_deref(),
            Some("1734190000")
        );
        assert_eq!(
            answer("2024-12-14T15:26:40Z in unix").as_deref(),
            Some("1734190000")
        );
        assert_eq!(answer("2026-12-15 in unix").as_deref(), Some("1797273000"));
    }

    #[test]
    fn text_both_ways() {
        assert_eq!(
            answer("base64 hello world").as_deref(),
            Some("aGVsbG8gd29ybGQ=")
        );
        assert_eq!(
            answer("unbase64 aGVsbG8gd29ybGQ=").as_deref(),
            Some("hello world")
        );
        assert_eq!(
            answer("unbase64 aGVsbG8gd29ybGQ").as_deref(),
            Some("hello world")
        );
        assert_eq!(
            answer("urlencode a b&c/é").as_deref(),
            Some("a%20b%26c%2F%C3%A9")
        );
        assert_eq!(
            answer("urldecode a%20b%26c%2F%C3%A9").as_deref(),
            Some("a b&c/é")
        );
        assert_eq!(answer("Base64 Kestrel").as_deref(), Some("S2VzdHJlbA=="));
    }

    #[test]
    fn nonsense_has_no_answer() {
        for bad in [
            "",
            "   ",
            "1/0",
            "0/0",
            "5%0",
            "(1+2",
            "1+2)",
            "()",
            "1..2",
            "1e3",
            "2(3)",
            "*2",
            "1+",
            "2^",
            "-",
            "sqrt(-1)",
            "ln 0",
            "log(-2)",
            "tan 90",
            "asin 2",
            "2^99999",
            "171!",
            "(-1)!",
            "2.5!",
            "1.5 & 1",
            "1 << 200",
            "1 << -1",
            "0x",
            "0x1g",
            "0b102",
            "foo",
            "sqrt",
            "sin",
            "pi pi",
            "0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
        ] {
            assert_eq!(calc(bad), None, "{bad:?}");
        }
        for bad in [
            "1.5 in hex",
            "unbase64 !!!",
            "unbase64 AAEC",
            "urldecode %zz",
            "urldecode %FF",
            "base64",
            "99999999999999999999 in date",
            "nonsense in unix",
            "5 km in mi",
        ] {
            assert_eq!(answer(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn deep_brackets() {
        let deep = format!("{}1{}", "(".repeat(50), ")".repeat(50));
        is(&deep, "1");
        // Past the limit: no answer, and no stack run out.
        let wall = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(calc(&wall), None);
        assert_eq!(calc(&"-".repeat(100_000)), None);
    }

    #[test]
    fn what_is_answered_without_an_equals_sign() {
        for yes in [
            "2+2",
            "(1+2)",
            "-3*2",
            "0xff",
            "sqrt 2",
            "sin(30)",
            "base64 hi",
            "now in unix",
            "255 in hex",
        ] {
            assert!(bare(yes), "{yes:?}");
        }
        for no in [
            "7", "e", "pi", "firefox", "sinister", "base64", "logseq", "now",
        ] {
            assert!(!bare(no), "{no:?}");
        }
    }
}
