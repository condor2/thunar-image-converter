// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal gettext `.po` reader: entries, the `Plural-Forms` header and its
//! C-like plural expression.
//!
//! Supported: `msgctxt`, `msgid`, `msgid_plural`, `msgstr`, `msgstr[N]`,
//! multi-line strings, the usual escapes, comments and the `fuzzy` flag
//! (fuzzy and empty translations are ignored, as gettext does).

use std::collections::HashMap;

/// One parsed `.po` entry.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entry {
    pub context: Option<String>,
    pub id: String,
    pub id_plural: Option<String>,
    /// `msgstr`, or `msgstr[0]`, `msgstr[1]`, ... for plural entries.
    pub translations: Vec<String>,
    pub fuzzy: bool,
    /// 1-based line of the `msgid` keyword, for error messages.
    pub line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    Context,
    Id,
    IdPlural,
    Translation(usize),
}

/// Parses every entry of a `.po` file, header included.
pub fn parse_entries(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    let mut current = Entry::default();
    let mut field = Field::None;
    let mut pending_fuzzy = false;
    let mut started = false;

    let mut finish = |entry: &mut Entry, started: &mut bool| {
        if *started {
            entries.push(std::mem::take(entry));
        }
        *started = false;
    };

    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        let error = |message: &str| format!("line {number}: {message}");
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            // A comment after a complete entry belongs to the next one.
            if started && matches!(field, Field::Translation(_)) {
                finish(&mut current, &mut started);
                field = Field::None;
            }
            if let Some(flags) = comment.strip_prefix(',') {
                pending_fuzzy |= flags.split(',').any(|flag| flag.trim() == "fuzzy");
            }
            continue;
        }
        if line.starts_with('"') {
            let value = unquote(line).map_err(|e| error(&e))?;
            match field {
                Field::None => return Err(error("string continuation without a keyword")),
                Field::Context => current.context.get_or_insert_with(String::new).push_str(&value),
                Field::Id => current.id.push_str(&value),
                Field::IdPlural => current.id_plural.get_or_insert_with(String::new).push_str(&value),
                Field::Translation(n) => current.translations[n].push_str(&value),
            }
            continue;
        }

        let (keyword, rest) = line.split_once(char::is_whitespace).ok_or_else(|| error("missing string"))?;
        let value = unquote(rest.trim()).map_err(|e| error(&e))?;
        match keyword {
            "msgctxt" | "msgid" => {
                let starts_entry = keyword == "msgctxt" || field != Field::Context;
                if starts_entry {
                    if started && !matches!(field, Field::Translation(_)) {
                        return Err(error("entry without msgstr"));
                    }
                    finish(&mut current, &mut started);
                    current.fuzzy = std::mem::take(&mut pending_fuzzy);
                    started = true;
                }
                if keyword == "msgctxt" {
                    current.context = Some(value);
                    field = Field::Context;
                } else {
                    current.id = value;
                    current.line = number;
                    field = Field::Id;
                }
            }
            "msgid_plural" if field == Field::Id => {
                current.id_plural = Some(value);
                field = Field::IdPlural;
            }
            "msgstr" if matches!(field, Field::Id) => {
                current.translations = vec![value];
                field = Field::Translation(0);
            }
            other => {
                let Some(form) = other.strip_prefix("msgstr[").and_then(|f| f.strip_suffix(']')) else {
                    return Err(error(&format!("unexpected keyword '{other}'")));
                };
                let form: usize = form.parse().map_err(|_| error("invalid plural index"))?;
                let expected = match field {
                    Field::IdPlural => 0,
                    Field::Translation(previous) if current.id_plural.is_some() => previous + 1,
                    _ => return Err(error("msgstr[N] without msgid_plural")),
                };
                if form != expected {
                    return Err(error(&format!("expected msgstr[{expected}]")));
                }
                current.translations.push(value);
                field = Field::Translation(form);
            }
        }
    }
    if started && !matches!(field, Field::Translation(_)) {
        return Err("entry without msgstr at end of file".to_owned());
    }
    finish(&mut current, &mut started);
    Ok(entries)
}

/// Decodes a quoted `.po` string.
fn unquote(text: &str) -> Result<String, String> {
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .filter(|_| text.len() >= 2)
        .ok_or("expected a quoted string")?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push(match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('"') => '"',
                Some('\\') => '\\',
                Some(other) => return Err(format!("unsupported escape '\\{other}'")),
                None => return Err("dangling backslash".to_owned()),
            }),
            '"' => return Err("unescaped quote inside a string".to_owned()),
            c => out.push(c),
        }
    }
    Ok(out)
}

/// Encodes a string as one or more quoted `.po` lines (after `keyword `).
#[cfg(test)]
pub fn quote(keyword: &str, value: &str) -> String {
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\t', "\\t").replace('\n', "\\n");
    let pieces: Vec<&str> = value.split_inclusive('\n').collect();
    if pieces.len() <= 1 {
        return format!("{keyword} \"{}\"\n", escape(value));
    }
    let mut out = format!("{keyword} \"\"\n");
    for piece in pieces {
        out.push_str(&format!("\"{}\"\n", escape(piece)));
    }
    out
}

/// A translation catalog for one language.
#[derive(Debug)]
pub struct Catalog {
    messages: HashMap<String, Vec<String>>,
    nplurals: usize,
    plural: Expr,
}

impl Catalog {
    pub fn parse(text: &str) -> Result<Catalog, String> {
        let entries = parse_entries(text)?;
        let header = entries.iter().find(|e| e.id.is_empty() && e.context.is_none());
        let plural_forms = header
            .and_then(|h| h.translations.first())
            .and_then(|h| h.lines().find_map(|l| l.trim().strip_prefix("Plural-Forms:").map(str::to_owned)));
        let (nplurals, plural) = match plural_forms {
            Some(spec) => parse_plural_forms(&spec)?,
            None => (2, Expr::parse("n != 1").expect("valid default")),
        };

        let messages = entries
            .into_iter()
            .filter(|e| !e.id.is_empty() && !e.fuzzy && e.context.is_none())
            .filter(|e| !e.translations.is_empty() && e.translations.iter().all(|t| !t.is_empty()))
            .map(|e| (e.id, e.translations))
            .collect();
        Ok(Catalog { messages, nplurals, plural })
    }

    /// The translation of a plain message.
    pub fn get(&self, id: &str) -> Option<&str> {
        self.messages.get(id).and_then(|forms| forms.first()).map(String::as_str)
    }

    /// The plural form of `id` (the singular English text) for `n`.
    pub fn get_plural(&self, id: &str, n: u64) -> Option<&str> {
        let forms = self.messages.get(id)?;
        forms.get(self.plural_index(n)?).map(String::as_str)
    }

    /// Index selected by the `Plural-Forms` expression; None when the
    /// expression yields an index outside `0..nplurals`.
    pub fn plural_index(&self, n: u64) -> Option<usize> {
        usize::try_from(self.plural.eval(n as i64)).ok().filter(|&index| index < self.nplurals)
    }

    pub fn nplurals(&self) -> usize {
        self.nplurals
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

/// `nplurals=3; plural=(n==1 ? 0 : 1);`
fn parse_plural_forms(spec: &str) -> Result<(usize, Expr), String> {
    let mut nplurals = None;
    let mut plural = None;
    for part in spec.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        match key.trim() {
            "nplurals" => nplurals = value.trim().parse::<usize>().ok().filter(|&n| (1..=6).contains(&n)),
            "plural" => plural = Some(Expr::parse(value.trim())?),
            _ => {}
        }
    }
    match (nplurals, plural) {
        (Some(n), Some(expr)) => Ok((n, expr)),
        _ => Err(format!("invalid Plural-Forms header: {spec}")),
    }
}

/// Plural-form expression: the C subset gettext allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    N,
    Number(i64),
    Not(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    N,
    Number(i64),
    Op(Op),
    Not,
    Question,
    Colon,
    Open,
    Close,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let two = bytes.get(i..i + 2);
        let (token, width) = match bytes[i] {
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            b'n' => (Token::N, 1),
            b'0'..=b'9' => {
                let end = bytes[i..].iter().position(|b| !b.is_ascii_digit()).map_or(bytes.len(), |p| i + p);
                let value = text[i..end].parse().map_err(|_| "number too large".to_owned())?;
                (Token::Number(value), end - i)
            }
            _ if two == Some(b"||") => (Token::Op(Op::Or), 2),
            _ if two == Some(b"&&") => (Token::Op(Op::And), 2),
            _ if two == Some(b"==") => (Token::Op(Op::Eq), 2),
            _ if two == Some(b"!=") => (Token::Op(Op::Ne), 2),
            _ if two == Some(b"<=") => (Token::Op(Op::Le), 2),
            _ if two == Some(b">=") => (Token::Op(Op::Ge), 2),
            b'<' => (Token::Op(Op::Lt), 1),
            b'>' => (Token::Op(Op::Gt), 1),
            b'+' => (Token::Op(Op::Add), 1),
            b'-' => (Token::Op(Op::Sub), 1),
            b'*' => (Token::Op(Op::Mul), 1),
            b'/' => (Token::Op(Op::Div), 1),
            b'%' => (Token::Op(Op::Rem), 1),
            b'!' => (Token::Not, 1),
            b'?' => (Token::Question, 1),
            b':' => (Token::Colon, 1),
            b'(' => (Token::Open, 1),
            b')' => (Token::Close, 1),
            other => return Err(format!("unexpected character '{}' in plural expression", other as char)),
        };
        tokens.push(token);
        i += width;
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.position).copied()
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.peek();
        self.position += 1;
        token
    }

    fn conditional(&mut self) -> Result<Expr, String> {
        let condition = self.binary(0)?;
        if self.peek() != Some(Token::Question) {
            return Ok(condition);
        }
        self.next();
        let then = self.conditional()?;
        if self.next() != Some(Token::Colon) {
            return Err("expected ':' in plural expression".to_owned());
        }
        let otherwise = self.conditional()?;
        Ok(Expr::Conditional(Box::new(condition), Box::new(then), Box::new(otherwise)))
    }

    /// Precedence climbing over the binary operators, loosest first.
    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[Op]; 6] = [
            &[Op::Or],
            &[Op::And],
            &[Op::Eq, Op::Ne],
            &[Op::Lt, Op::Le, Op::Gt, Op::Ge],
            &[Op::Add, Op::Sub],
            &[Op::Mul, Op::Div, Op::Rem],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some(Token::Op(op)) = self.peek() {
            if !LEVELS[level].contains(&op) {
                break;
            }
            self.next();
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Not) => Ok(Expr::Not(Box::new(self.unary()?))),
            Some(Token::N) => Ok(Expr::N),
            Some(Token::Number(value)) => Ok(Expr::Number(value)),
            Some(Token::Open) => {
                let inner = self.conditional()?;
                if self.next() != Some(Token::Close) {
                    return Err("expected ')' in plural expression".to_owned());
                }
                Ok(inner)
            }
            _ => Err("incomplete plural expression".to_owned()),
        }
    }
}

impl Expr {
    pub fn parse(text: &str) -> Result<Expr, String> {
        let mut parser = Parser { tokens: tokenize(text)?, position: 0 };
        let expr = parser.conditional()?;
        if parser.position != parser.tokens.len() {
            return Err(format!("unexpected trailing input in plural expression: {text}"));
        }
        Ok(expr)
    }

    pub fn eval(&self, n: i64) -> i64 {
        match self {
            Expr::N => n,
            Expr::Number(value) => *value,
            Expr::Not(inner) => i64::from(inner.eval(n) == 0),
            Expr::Conditional(condition, then, otherwise) => {
                if condition.eval(n) != 0 {
                    then.eval(n)
                } else {
                    otherwise.eval(n)
                }
            }
            Expr::Binary(op, left, right) => {
                let (a, b) = (left.eval(n), right.eval(n));
                match op {
                    Op::Or => i64::from(a != 0 || b != 0),
                    Op::And => i64::from(a != 0 && b != 0),
                    Op::Eq => i64::from(a == b),
                    Op::Ne => i64::from(a != b),
                    Op::Lt => i64::from(a < b),
                    Op::Le => i64::from(a <= b),
                    Op::Gt => i64::from(a > b),
                    Op::Ge => i64::from(a >= b),
                    Op::Add => a.wrapping_add(b),
                    Op::Sub => a.wrapping_sub(b),
                    Op::Mul => a.wrapping_mul(b),
                    Op::Div => a.checked_div(b).unwrap_or(0),
                    Op::Rem => a.checked_rem(b).unwrap_or(0),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"# Comment
msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : (n==0 || (n%100 > 0 && n%100 < 20)) ? 1 : 2);\n"

#: src/a.rs
msgid "Hello"
msgstr "Salut"

msgid ""
"Line one\n"
"Line \"two\""
msgstr "Rândul unu\nRândul \"doi\""

#, fuzzy
msgid "Unsure"
msgstr "Nesigur"

msgid "Untranslated"
msgstr ""

msgid "%n image"
msgid_plural "%n images"
msgstr[0] "%n imagine"
msgstr[1] "%n imagini"
msgstr[2] "%n de imagini"

#~ msgid "Obsolete"
#~ msgstr "Învechit"
"#;

    #[test]
    fn parses_entries_and_lookups() {
        let entries = parse_entries(SAMPLE).unwrap();
        assert_eq!(entries.len(), 6);
        assert!(entries[3].fuzzy);
        assert_eq!(entries[2].id, "Line one\nLine \"two\"");

        let catalog = Catalog::parse(SAMPLE).unwrap();
        assert_eq!(catalog.get("Hello"), Some("Salut"));
        assert_eq!(catalog.get("Line one\nLine \"two\""), Some("Rândul unu\nRândul \"doi\""));
        assert_eq!(catalog.get("Unsure"), None, "fuzzy entries are ignored");
        assert_eq!(catalog.get("Untranslated"), None);
        assert_eq!(catalog.get("Obsolete"), None);
        assert_eq!(catalog.nplurals(), 3);
        let forms: Vec<_> = [1, 0, 2, 19, 20, 101, 120].iter().map(|&n| catalog.get_plural("%n image", n)).collect();
        assert_eq!(
            forms,
            [
                Some("%n imagine"),
                Some("%n imagini"),
                Some("%n imagini"),
                Some("%n imagini"),
                Some("%n de imagini"),
                Some("%n imagini"),
                Some("%n de imagini")
            ]
        );
    }

    #[test]
    fn plural_expressions_follow_c_semantics() {
        let french = Expr::parse("(n > 1)").unwrap();
        assert_eq!([0, 1, 2].map(|n| french.eval(n)), [0, 0, 1]);
        // Russian-style rule: precedence of %, &&, || and nested ?:.
        let russian =
            Expr::parse("n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2").unwrap();
        assert_eq!([1, 2, 5, 11, 21, 22, 25, 111].map(|n| russian.eval(n)), [0, 1, 2, 2, 0, 1, 2, 2]);
        assert_eq!(Expr::parse("!(n == 0) + 2 * 3").unwrap().eval(5), 7);
        assert_eq!(Expr::parse("n / 0 + n % 0").unwrap().eval(5), 0);
        for bad in ["", "n ==", "(n", "n ? 1", "n $ 2", "1 2"] {
            assert!(Expr::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_malformed_files() {
        for bad in [
            "msgid \"a\"\n",
            "msgid \"a\"\nmsgstr[0] \"b\"\n",
            "msgid \"a\"\nmsgid_plural \"b\"\nmsgstr[1] \"c\"\n",
            "msgstr \"a\"\n",
            "\"orphan\"\n",
            "msgid \"bad \\q escape\"\nmsgstr \"\"\n",
            "msgid \"a\nmsgstr \"\"\n",
        ] {
            assert!(parse_entries(bad).is_err(), "{bad:?}");
        }
        assert!(Catalog::parse("msgid \"\"\nmsgstr \"Plural-Forms: nplurals=x; plural=n;\\n\"\n").is_err());
    }

    #[test]
    fn quote_round_trips() {
        for value in ["plain", "with \"quotes\" and \\", "two\nlines\n", "tab\there"] {
            let text = format!("{}{}", quote("msgid", value), quote("msgstr", "x"));
            assert_eq!(parse_entries(&text).unwrap()[0].id, value);
        }
        assert_eq!(quote("msgid", "a\nb"), "msgid \"\"\n\"a\\n\"\n\"b\"\n");
    }
}
