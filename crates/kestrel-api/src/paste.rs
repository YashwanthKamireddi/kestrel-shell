//! Paste transforms and the paste stack (docs/research/PRODUCTIVITY-2026-12-14.md, gap 8):
//! what `kestrel paste …`, the clipboard panel and the Command surface's clipboard actions put
//! on the clipboard before they paste (PowerToys' Advanced Paste, Maccy's plain paste, Paste's
//! and Raycast's "paste sequentially"). Pure: the texts' transforms, HTML read as Markdown and
//! the stack's arithmetic. Reading the history and pasting is `app::paste`; nothing here
//! spawns or reads anything.

/// How an entry is pasted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    /// Offered only as text/plain (no formatting carried along).
    Plain,
    /// Its HTML (a page's copy) written as Markdown.
    Markdown,
    /// JSON laid out with two-space indents, its keys and numbers as written.
    Json,
    /// A picture saved under `$XDG_RUNTIME_DIR` and pasted as its path (agents and terminals
    /// take paths; a pasted picture often fails there).
    Path,
}

impl Transform {
    /// Only those that solve a daily problem (DESIGN-v2 §11 B7: trimmed, upper and lower case
    /// were menu noise on every clip, and went).
    pub const ALL: [Transform; 4] = [
        Transform::Plain,
        Transform::Markdown,
        Transform::Json,
        Transform::Path,
    ];

    /// Its word in `kestrel paste <word>`.
    pub fn word(self) -> &'static str {
        match self {
            Transform::Plain => "plain",
            Transform::Markdown => "markdown",
            Transform::Json => "json",
            Transform::Path => "path",
        }
    }

    pub fn named(word: &str) -> Option<Transform> {
        Transform::ALL.into_iter().find(|t| t.word() == word)
    }

    /// The ways an entry is offered to be pasted: a picture as a path; a text as plain text,
    /// as Markdown when its copy still has its HTML (`html`), and as pretty JSON when it looks
    /// like JSON (`start`, its first characters; one that does not parse is refused when
    /// pasted, with why).
    pub fn offered(image: bool, start: &str, html: bool) -> Vec<Transform> {
        if image {
            return vec![Transform::Path];
        }
        let json = start.trim_start().starts_with(['{', '[']);
        Transform::ALL
            .into_iter()
            .filter(|t| match t {
                Transform::Markdown => html,
                Transform::Json => json,
                Transform::Path => false,
                _ => true,
            })
            .collect()
    }

    /// The same done to a text that is copied rather than pasted (the selection's actions).
    pub fn copy_title(self) -> &'static str {
        match self {
            Transform::Plain => "Copy as plain text",
            Transform::Markdown => "Copy as Markdown",
            Transform::Json => "Copy as pretty JSON",
            Transform::Path => "Copy as a file path",
        }
    }

    /// Whether it changes text `t` (the selection's copies: only those that do something).
    pub fn changes(self, t: &str) -> bool {
        match self {
            Transform::Plain | Transform::Markdown | Transform::Path => false,
            Transform::Json => pretty_json(t).is_ok_and(|p| p != t),
        }
    }

    /// Its action's words ("Paste as plain text").
    pub fn title(self) -> &'static str {
        match self {
            Transform::Plain => "Paste as plain text",
            Transform::Markdown => "Paste as Markdown",
            Transform::Json => "Paste as pretty JSON",
            Transform::Path => "Paste as a file path",
        }
    }
}

/// `t` transformed (Plain and Json: a text's own transforms; Markdown takes HTML). Err says why
/// it can't be (not JSON; a picture's path is not made from text).
pub fn text(how: Transform, t: &str) -> Result<String, String> {
    Ok(match how {
        Transform::Plain => t.to_string(),
        Transform::Markdown => markdown(t),
        Transform::Json => pretty_json(t)?,
        Transform::Path => return Err("only a picture is pasted as a file path".into()),
    })
}

/// JSON laid out with two-space indents. Checked by serde_json, then laid out from its own
/// characters, so its keys keep their order and its numbers their digits (a `Value` round trip
/// sorts the keys and rewrites `1.0` as `1.0`, `1e3` as `1000.0`).
pub fn pretty_json(t: &str) -> Result<String, String> {
    serde_json::from_str::<serde::de::IgnoredAny>(t).map_err(|e| format!("not JSON: {e}"))?;
    let mut out = String::with_capacity(t.len() * 2);
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    let mut chars = t.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                // An empty one stays on its line: `{}`, `[]`.
                while chars.peek().is_some_and(|n| n.is_whitespace()) {
                    chars.next();
                }
                let close = if c == '{' { '}' } else { ']' };
                if chars.peek() == Some(&close) {
                    out.push(close);
                    chars.next();
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Ok(out)
}

// --- HTML as Markdown ------------------------------------------------------------------------

/// Elements with no end tag.
const VOID: [&str; 12] = [
    "br", "img", "hr", "meta", "link", "input", "wbr", "col", "area", "base", "source", "track",
];
/// Elements whose content is never text to keep.
const SKIP: [&str; 6] = ["script", "style", "head", "title", "template", "noscript"];

enum Token<'a> {
    Text(&'a str),
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        closed: bool,
    },
    Close(String),
}

/// The tags and text of `html`, in order (comments, doctypes and processing instructions
/// left out). A `<` that starts no tag is text.
fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            out.push(Token::Text(rest));
            break;
        };
        if at > 0 {
            out.push(Token::Text(&rest[..at]));
        }
        let tag = &rest[at..];
        if let Some(c) = tag.strip_prefix("<!--") {
            rest = c.find("-->").map_or("", |e| &c[e + 3..]);
            continue;
        }
        if tag.starts_with("<!") || tag.starts_with("<?") {
            rest = tag.find('>').map_or("", |e| &tag[e + 1..]);
            continue;
        }
        let close = tag.starts_with("</");
        let body = &tag[if close { 2 } else { 1 }..];
        let name_len = body
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(body.len());
        if name_len == 0 || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
            out.push(Token::Text("<"));
            rest = &tag[1..];
            continue;
        }
        let name = body[..name_len].to_ascii_lowercase();
        let Some(end) = tag_end(&body[name_len..]) else {
            // Never closed: the rest is not markup.
            out.push(Token::Text(tag));
            break;
        };
        let inside = &body[name_len..name_len + end];
        rest = &body[name_len + end + 1..];
        if close {
            out.push(Token::Close(name));
            continue;
        }
        let closed = inside.trim_end().ends_with('/') || VOID.contains(&name.as_str());
        out.push(Token::Open {
            attrs: attributes(inside.trim_end().trim_end_matches('/')),
            name: name.clone(),
            closed,
        });
        // Their content is not markup: skipped whole up to their end tag.
        if SKIP.contains(&name.as_str()) {
            let lower = rest.to_ascii_lowercase();
            let end = format!("</{name}");
            match lower.find(&end) {
                Some(e) => rest = &rest[e..],
                None => break,
            }
        }
    }
    out
}

/// Where a tag's `>` is in `s` (quoted values may hold one).
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// A tag's attributes: `name="value"`, `name='value'`, `name=value`, `name`.
fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        let name_len = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let name = rest[..name_len].to_ascii_lowercase();
        rest = rest[name_len..].trim_start();
        let value = if let Some(v) = rest.strip_prefix('=') {
            let v = v.trim_start();
            let (value, next) = match v.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &v[1..];
                    let e = body.find(q).unwrap_or(body.len());
                    (&body[..e], body.get(e + 1..).unwrap_or(""))
                }
                _ => {
                    let e = v.find(char::is_whitespace).unwrap_or(v.len());
                    (&v[..e], &v[e..])
                }
            };
            rest = next.trim_start();
            entities(value)
        } else {
            String::new()
        };
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

/// `&amp;`, `&#39;`, `&#x27;` and the common named ones decoded; an unknown one kept as it is.
fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end = after.find(';').filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let name = &after[..e];
            let c = if let Some(n) = name.strip_prefix('#') {
                let n = match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok()?,
                    None => n.parse().ok()?,
                };
                char::from_u32(n)?
            } else {
                match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => '\u{a0}',
                    "ndash" => '–',
                    "mdash" => '—',
                    "hellip" => '…',
                    "lsquo" => '‘',
                    "rsquo" => '’',
                    "ldquo" => '“',
                    "rdquo" => '”',
                    "copy" => '©',
                    "reg" => '®',
                    "trade" => '™',
                    "middot" => '·',
                    "bull" => '•',
                    "times" => '×',
                    "deg" => '°',
                    "euro" => '€',
                    _ => return None,
                }
            };
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &after[e + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A list being written: ordered (with its next number) or not.
struct List {
    ordered: bool,
    next: u32,
}

/// The Markdown being written: what each new line starts with (a quote's `> `, a list item's
/// indent) and how many line breaks are owed before the next text.
struct Writer {
    out: String,
    /// Line breaks owed before the next text (2: a new paragraph).
    owed: usize,
    quotes: usize,
    lists: Vec<List>,
    /// Inside `<pre>`: text as it is.
    pre: usize,
    /// Links and inline marks being written: where each began in `out`, and how it closes.
    open: Vec<(String, usize, String)>,
    /// A table's row being read: its cells so far.
    row: Option<Vec<String>>,
    /// Where the cell being read began in `out` (its text is taken out at its end).
    cell: Option<usize>,
    /// The rows of the table being written so far (the separator goes under the first).
    table_rows: usize,
    /// How many quotes the last line written was in (a blank line keeps the `>` of a quote it
    /// is inside, never of one that begins after it).
    last_quotes: usize,
}

impl Writer {
    /// What a line inside the current quotes and list items starts with.
    fn prefix(&self) -> String {
        let mut p = "> ".repeat(self.quotes);
        for l in self.lists.iter().skip(1) {
            p.push_str(if l.ordered { "   " } else { "  " });
        }
        if !self.lists.is_empty() {
            p.push_str("  ");
        }
        p
    }

    /// At least `n` line breaks before the next text (none at the very start).
    fn block(&mut self, n: usize) {
        if !self.out.is_empty() {
            self.owed = self.owed.max(n);
        }
    }

    /// The breaks owed, the new line started with the prefix.
    fn settle(&mut self) {
        if self.owed == 0 {
            return;
        }
        while self.out.ends_with([' ', '\t']) {
            self.out.pop();
        }
        let blank = "> ".repeat(self.quotes.min(self.last_quotes));
        for _ in 1..self.owed {
            self.out.push('\n');
            self.out.push_str(blank.trim_end());
        }
        self.out.push('\n');
        let p = self.prefix();
        self.out.push_str(&p);
        self.last_quotes = self.quotes;
        self.owed = 0;
    }

    fn text(&mut self, t: &str) {
        if self.pre > 0 {
            self.settle();
            let p = self.prefix();
            let mut first = true;
            for line in t.split('\n') {
                if !first {
                    self.out.push('\n');
                    self.out.push_str(&p);
                }
                self.out.push_str(line);
                first = false;
            }
            return;
        }
        let collapsed: String = {
            let mut s = String::with_capacity(t.len());
            let mut space = false;
            for c in t.chars() {
                if c.is_whitespace() && c != '\u{a0}' {
                    space = true;
                } else {
                    if space {
                        s.push(' ');
                    }
                    space = false;
                    s.push(if c == '\u{a0}' { ' ' } else { c });
                }
            }
            if space {
                s.push(' ');
            }
            s
        };
        // A table's cell: its words, taken out whole at its end.
        if self.in_cell() {
            self.out.push_str(&escape(&collapsed, true));
            return;
        }
        // A space at a line's start, or after a space, says nothing.
        let p = self.prefix();
        let at_line_start = self.owed > 0
            || self.out.is_empty()
            || self.out.ends_with('\n')
            || self.out.ends_with(' ')
            || (!p.is_empty() && self.out.ends_with(&p));
        let t = if at_line_start {
            collapsed.trim_start()
        } else {
            &collapsed
        };
        if t.is_empty() {
            return;
        }
        self.settle();
        self.out.push_str(&escape(t, false));
    }

    fn in_cell(&self) -> bool {
        self.cell.is_some()
    }
}

/// Markdown's own characters in `t` made plain (`*`, `` ` ``, `[`, `]`, `\`, `_` between word
/// edges, `|` in a table's cell).
fn escape(t: &str, cell: bool) -> String {
    let chars: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    for (i, &c) in chars.iter().enumerate() {
        let word = |j: Option<usize>| {
            j.and_then(|j| chars.get(j))
                .is_some_and(|c| c.is_alphanumeric())
        };
        let escape = match c {
            '\\' | '*' | '`' | '[' | ']' => true,
            '_' => !(word(i.checked_sub(1)) && word(Some(i + 1))),
            '|' => cell,
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// `html` (a page's copy, as browsers put it on the clipboard) written as Markdown: headings,
/// paragraphs, emphasis, code and code blocks, links, pictures, lists (nested, numbered),
/// quotes, rules and tables; anything else as its text.
pub fn markdown(html: &str) -> String {
    let mut w = Writer {
        out: String::new(),
        owed: 0,
        quotes: 0,
        lists: Vec::new(),
        pre: 0,
        open: Vec::new(),
        row: None,
        cell: None,
        table_rows: 0,
        last_quotes: 0,
    };
    let mut skip = 0usize;
    for tok in tokens(html) {
        match tok {
            Token::Text(t) if skip == 0 => w.text(&entities(t)),
            Token::Text(_) => {}
            Token::Open {
                name,
                attrs,
                closed,
            } => {
                if SKIP.contains(&name.as_str()) {
                    if !closed {
                        skip += 1;
                    }
                    continue;
                }
                if skip > 0 {
                    continue;
                }
                open(&mut w, &name, &attrs);
                if closed && !VOID.contains(&name.as_str()) {
                    close(&mut w, &name);
                }
            }
            Token::Close(name) => {
                if SKIP.contains(&name.as_str()) {
                    skip = skip.saturating_sub(1);
                    continue;
                }
                if skip == 0 {
                    close(&mut w, &name);
                }
            }
        }
    }
    // Marks never closed are closed at the end.
    while let Some((name, ..)) = w.open.last().cloned() {
        close(&mut w, &name);
    }
    let mut out = w.out.trim().to_string();
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out
}

/// An inline mark's text, from where it began.
fn mark(w: &mut Writer, name: &str, marker: &str) {
    w.settle();
    w.out.push_str(marker);
    let at = w.out.len();
    w.open.push((name.to_string(), at, marker.to_string()));
}

fn open(w: &mut Writer, name: &str, attrs: &[(String, String)]) {
    match name {
        "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "figure"
        | "figcaption" | "dl" | "dt" | "dd" | "nav" => {
            w.block(if name == "p" { 2 } else { 1 });
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            w.block(2);
            w.settle();
            let level = name[1..].parse::<usize>().unwrap_or(1);
            w.out.push_str(&"#".repeat(level));
            w.out.push(' ');
        }
        // A hard break: two spaces, then the next line at the prefix.
        "br" => {
            if w.in_cell() {
                w.out.push(' ');
            } else {
                w.settle();
                w.out.push_str("  \n");
                let p = w.prefix();
                w.out.push_str(&p);
            }
        }
        "hr" => {
            w.block(2);
            w.settle();
            w.out.push_str("---");
            w.block(2);
        }
        "strong" | "b" => mark(w, name, "**"),
        "em" | "i" => mark(w, name, "*"),
        "del" | "s" | "strike" => mark(w, name, "~~"),
        "code" if w.pre == 0 => mark(w, name, "`"),
        // The language of a code block, as the page marked it (`language-rust`): its fence's.
        "code" => {
            if let Some(lang) = attr(attrs, "class").and_then(|c| {
                c.split_whitespace()
                    .find_map(|k| k.strip_prefix("language-").or(k.strip_prefix("lang-")))
            }) && let Some(fence) = w.open.iter_mut().rev().find(|(n, ..)| n == "pre")
                && fence.2.is_empty()
            {
                fence.2 = lang.to_string();
            }
        }
        "pre" => {
            w.block(2);
            w.settle();
            w.out.push_str("```");
            w.pre += 1;
            // Its language and the newline after the fence come when it closes.
            w.open.push(("pre".into(), w.out.len(), String::new()));
        }
        "a" => {
            w.settle();
            let href = attr(attrs, "href").unwrap_or("").to_string();
            w.open.push(("a".into(), w.out.len(), href));
        }
        "img" => {
            let src = attr(attrs, "src").unwrap_or("");
            if !src.is_empty() && !src.starts_with("data:") {
                w.settle();
                let alt = attr(attrs, "alt").unwrap_or("");
                w.out.push_str(&format!("![{}]({src})", escape(alt, false)));
            }
        }
        "ul" | "ol" => {
            w.block(if w.lists.is_empty() { 2 } else { 1 });
            let start = attr(attrs, "start")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            w.lists.push(List {
                ordered: name == "ol",
                next: start,
            });
        }
        "li" => {
            w.block(1);
            // The item's marker, at its list's own indent (the prefix holds the item's).
            let marker = match w.lists.last_mut() {
                Some(l) if l.ordered => {
                    let m = format!("{}. ", l.next);
                    l.next += 1;
                    m
                }
                _ => "- ".to_string(),
            };
            w.settle();
            if !w.lists.is_empty() {
                // The settle above wrote the item's indent; the marker takes its last two.
                for _ in 0..2 {
                    if w.out.ends_with(' ') {
                        w.out.pop();
                    }
                }
            }
            w.out.push_str(&marker);
        }
        "blockquote" => {
            w.block(2);
            w.quotes += 1;
        }
        "table" => {
            w.block(2);
            w.table_rows = 0;
        }
        "tr" => {
            w.row = Some(Vec::new());
        }
        "td" | "th" => {
            w.cell = Some(w.out.len());
        }
        _ => {}
    }
}

fn close(w: &mut Writer, name: &str) {
    // An inline mark or a link: its text wrapped as written.
    if let Some(pos) = w.open.iter().rposition(|(n, ..)| n == name) {
        // Marks opened inside it and never closed close with it.
        while w.open.len() > pos + 1 {
            if let Some((inner, ..)) = w.open.last().cloned() {
                close(w, &inner);
            }
        }
        let Some((_, at, how)) = w.open.pop() else {
            return;
        };
        let inner = w.out.split_off(at);
        match name {
            "a" => {
                let text = inner.trim();
                if how.is_empty() || how.starts_with('#') || how.starts_with("javascript:") {
                    w.out.push_str(text);
                } else if text.is_empty() {
                    w.out.push_str(&format!("<{how}>"));
                } else {
                    w.out.push_str(&format!("[{text}]({how})"));
                }
            }
            "pre" => {
                // The fence's language (from its `<code class>`), then the text on its own
                // lines, then the closing fence.
                w.out.push_str(&how);
                w.out.push('\n');
                w.out.push_str(inner.trim_matches('\n'));
                w.out.push_str("\n```");
                w.pre = w.pre.saturating_sub(1);
                w.block(2);
            }
            _ => {
                let marker = how;
                let text = inner.trim();
                if text.is_empty() {
                    // Nothing inside: the opening marker goes too.
                    w.out.truncate(w.out.len() - marker.len());
                } else {
                    // Spaces inside the marks go outside them (`** a **` is no emphasis).
                    let lead = inner.len() - inner.trim_start().len();
                    let trail = inner.len() - inner.trim_end().len();
                    w.out.truncate(w.out.len() - marker.len());
                    w.out.push_str(&" ".repeat(lead.min(1)));
                    w.out.push_str(&marker);
                    w.out.push_str(text);
                    w.out.push_str(&marker);
                    w.out.push_str(&" ".repeat(trail.min(1)));
                }
            }
        }
        return;
    }
    match name {
        "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "figure"
        | "figcaption" | "dl" | "dt" | "dd" | "nav" => {
            w.block(if name == "p" { 2 } else { 1 });
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => w.block(2),
        "ul" | "ol" => {
            w.lists.pop();
            w.block(if w.lists.is_empty() { 2 } else { 1 });
        }
        "li" => w.block(1),
        "blockquote" => {
            w.quotes = w.quotes.saturating_sub(1);
            w.block(2);
        }
        "td" | "th" => {
            if let Some(at) = w.cell.take() {
                let text = w.out.split_off(at);
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if let Some(row) = &mut w.row {
                    row.push(text);
                }
            }
        }
        "tr" => {
            if let Some(cells) = w.row.take().filter(|c| !c.is_empty()) {
                w.block(1);
                w.settle();
                w.out.push_str(&format!("| {} |", cells.join(" | ")));
                // The separator under the first row (a table with no head row too: Markdown
                // has no table without one).
                if w.table_rows == 0 {
                    let rule = vec!["---"; cells.len()].join(" | ");
                    w.out.push('\n');
                    let p = w.prefix();
                    w.out.push_str(&p);
                    w.out.push_str(&format!("| {rule} |"));
                }
                w.table_rows += 1;
            }
        }
        "table" => {
            w.block(2);
            w.table_rows = 0;
        }
        _ => {}
    }
}

// --- the stack -------------------------------------------------------------------------------

/// Entries queued to paste one after another (`kestrel paste next`): Paste's paste stack,
/// Raycast's "paste sequentially". The history's ids, in the order queued.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    ids: Vec<u64>,
    /// How many of them were pasted.
    pasted: usize,
}

impl Stack {
    /// `id` queued last, or taken out when it is still to paste; true when it is queued now.
    /// One already pasted is queued again (it was taken out before, and the count went wrong).
    pub fn toggle(&mut self, id: u64) -> bool {
        match self.ids[self.pasted..].iter().position(|i| *i == id) {
            Some(at) => {
                self.ids.remove(self.pasted + at);
                if self.pasted >= self.ids.len() {
                    self.clear();
                }
                false
            }
            None => {
                self.ids.push(id);
                true
            }
        }
    }

    /// The next one to paste, left on the stack: its id, its number and how many there are
    /// ("2 of 5"). It counts as pasted only once its paste worked (`pasted`).
    pub fn next(&self) -> Option<(u64, usize, usize)> {
        let id = *self.ids.get(self.pasted)?;
        Some((id, self.pasted + 1, self.ids.len()))
    }

    /// `id`'s paste worked: counted, if it is still the next one (it may have been taken out
    /// meanwhile). After the last, the stack is empty again.
    pub fn pasted(&mut self, id: u64) {
        if self.ids.get(self.pasted) == Some(&id) {
            self.pasted += 1;
            if self.pasted >= self.ids.len() {
                self.clear();
            }
        }
    }

    /// `id` taken off what is still to paste, if it is there (its entry is gone).
    pub fn forget(&mut self, id: u64) {
        if self.place(id).is_some() {
            self.toggle(id);
        }
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.pasted = 0;
    }

    /// Where `id` stands among those still to paste (1: next), if it is queued and not pasted.
    pub fn place(&self, id: u64) -> Option<usize> {
        let at = self.ids[self.pasted..].iter().position(|i| *i == id)?;
        Some(at + 1)
    }

    /// How many are still to paste.
    pub fn left(&self) -> usize {
        self.ids.len().saturating_sub(self.pasted)
    }
}

/// A paste kestrel is making: one at a time (two quick presses pasted one entry twice and
/// dropped the other), until it ends. `stacked`: the paste stack's entry it is, counted as
/// pasted only when it worked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Making {
    pub stacked: Option<u64>,
}

/// Why a paste was not made, and whether its entry is gone from the history (a stack's entry
/// that is gone can never paste: it is taken off, not left next for ever).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotPasted {
    pub why: String,
    pub gone: bool,
}

impl From<String> for NotPasted {
    fn from(why: String) -> Self {
        NotPasted { why, gone: false }
    }
}

impl From<&str> for NotPasted {
    fn from(why: &str) -> Self {
        why.to_string().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_laid_out_with_its_keys_and_numbers_as_written() {
        let t = r#"{"z":1.0,"a":[1,2,{}],"s":"a, {b}: \"c\"","e":[] , "n":1e3}"#;
        assert_eq!(
            pretty_json(t).unwrap(),
            "{\n  \"z\": 1.0,\n  \"a\": [\n    1,\n    2,\n    {}\n  ],\n  \"s\": \"a, {b}: \\\"c\\\"\",\n  \"e\": [],\n  \"n\": 1e3\n}"
        );
        assert!(pretty_json("{nope}").unwrap_err().starts_with("not JSON"));
        assert_eq!(pretty_json(" 42 ").unwrap(), "42");
    }

    #[test]
    fn text_transforms() {
        assert_eq!(text(Transform::Plain, "  a b \n").unwrap(), "  a b \n");
        assert!(text(Transform::Path, "x").is_err());
        for t in Transform::ALL {
            assert_eq!(Transform::named(t.word()), Some(t));
        }
        assert!(Transform::Json.changes("{\"a\":1}"));
        assert!(!Transform::Json.changes("hello"));
    }

    /// The cut (DESIGN-v2 §11 B7): trimmed, upper and lower case are gone as words and as
    /// offers; plain always, Markdown only with HTML, JSON only when it looks like JSON, a
    /// picture only as its path.
    #[test]
    fn only_plain_markdown_json_and_path_are_offered() {
        for gone in ["trim", "upper", "lower"] {
            assert_eq!(Transform::named(gone), None, "{gone}");
        }
        assert_eq!(
            Transform::offered(false, "hello", false),
            [Transform::Plain]
        );
        assert_eq!(
            Transform::offered(false, "{\"a\": 1}", true),
            [Transform::Plain, Transform::Markdown, Transform::Json]
        );
        assert_eq!(Transform::offered(true, "", true), [Transform::Path]);
    }

    #[test]
    fn a_pages_copy_reads_as_markdown() {
        let html = "<meta charset='utf-8'><html><head><title>x</title><style>p{}</style></head>\
                    <body><!--StartFragment--><h2>Install</h2><p>Run <code>cargo build</code> \
                    with <strong>care</strong> and <em>joy</em>.<br>Next&nbsp;line &amp; more</p>\
                    <ul><li>one</li><li>two<ul><li>inner</li></ul></li></ul>\
                    <ol start=\"3\"><li>third</li><li>fourth</li></ol>\
                    <p>See <a href=\"https://example.org/a\">the docs</a>.</p>\
                    <!--EndFragment--></body></html>";
        assert_eq!(
            markdown(html),
            "## Install\n\nRun `cargo build` with **care** and *joy*.  \nNext line & more\n\n\
             - one\n- two\n  - inner\n\n3. third\n4. fourth\n\nSee [the docs](https://example.org/a)."
        );
    }

    #[test]
    fn code_blocks_quotes_rules_and_tables() {
        let html = "<pre><code class=\"language-rust\">fn main() {\n    a &lt; b;\n}</code></pre>\
                    <blockquote><p>quoted</p><p>twice</p></blockquote><hr>\
                    <table><tr><th>Name</th><th>Size</th></tr><tr><td>a|b</td><td>1</td></tr></table>";
        assert_eq!(
            markdown(html),
            "```rust\nfn main() {\n    a < b;\n}\n```\n\n> quoted\n>\n> twice\n\n---\n\n\
             | Name | Size |\n| --- | --- |\n| a\\|b | 1 |"
        );
    }

    #[test]
    fn markdowns_own_characters_and_odd_html_stay_text() {
        assert_eq!(
            markdown("<p>a * b [c] snake_case _x_ 1 < 2</p>"),
            "a \\* b \\[c\\] snake_case \\_x\\_ 1 < 2"
        );
        assert_eq!(markdown("plain text"), "plain text");
        assert_eq!(markdown("<b>never closed"), "**never closed**");
        assert_eq!(markdown("<b> spaced </b>x"), " **spaced** x".trim_start());
        assert_eq!(markdown("<a href=\"#top\">top</a>"), "top");
        assert_eq!(markdown("<img src=\"/a.png\" alt=\"A\">"), "![A](/a.png)");
        assert_eq!(markdown("<p>&#x27;q&#39; &unknown;</p>"), "'q' &unknown;");
    }

    #[test]
    fn the_stack_pastes_in_order_and_empties_after_the_last() {
        let mut s = Stack::default();
        assert!(s.toggle(10));
        assert!(s.toggle(20));
        assert!(s.toggle(30));
        assert_eq!(s.place(20), Some(2));
        assert_eq!(s.next(), Some((10, 1, 3)));
        s.pasted(10);
        assert_eq!(s.place(10), None, "pasted");
        assert_eq!(s.place(20), Some(1));
        // Taken out: the rest close up.
        assert!(!s.toggle(20));
        assert_eq!(s.next(), Some((30, 2, 2)));
        s.pasted(30);
        assert_eq!(s.left(), 0);
        assert_eq!(s.next(), None);
    }

    /// Critique A22: the next entry stays on the stack until its paste worked (a failed one is
    /// still next, the count right); one taken out while it pastes is not counted for the one
    /// after it; one already pasted, queued again, is queued, not taken out.
    #[test]
    fn the_stack_counts_a_paste_only_when_it_worked() {
        let mut s = Stack::default();
        s.toggle(10);
        s.toggle(20);
        // Peeked, the paste failed: nothing moved.
        assert_eq!(s.next(), Some((10, 1, 2)));
        assert_eq!((s.next(), s.left()), (Some((10, 1, 2)), 2));
        // Taken out while its paste was being made: the end of that paste counts nothing.
        let (id, ..) = s.next().unwrap();
        assert!(!s.toggle(id));
        s.pasted(id);
        assert_eq!(s.next(), Some((20, 1, 1)));
        // Pasted, then queued again: on the stack again, after the rest.
        let mut s = Stack::default();
        s.toggle(10);
        s.toggle(20);
        s.pasted(10);
        assert!(s.toggle(10), "queued again, not taken off");
        assert_eq!((s.left(), s.place(10), s.place(20)), (2, Some(2), Some(1)));
        s.pasted(20);
        assert_eq!(s.next(), Some((10, 3, 3)));
    }
}
