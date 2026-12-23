//! A small read-only reader of another program's SQLite database: the file format as
//! sqlite.org/fileformat2.html describes it (the header, table b-trees, records, overflow
//! pages) and its write-ahead log (the newest committed copy of each page, checksums checked),
//! enough to read a few columns of one table without linking SQLite (Zed's recent projects).
//!
//! It never writes and takes none of SQLite's locks: a page read while the owner checkpoints
//! may be torn, so every read is bounds-checked, each page is visited once, and a broken page
//! ends that part of the scan instead of panicking. Nothing here is for the UI thread.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::FileExt;
use std::path::Path;

/// A column's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// The write-ahead log's magic numbers: checksums in little- or big-endian words.
const WAL_LE: u32 = 0x377f_0682;
const WAL_BE: u32 = 0x377f_0683;
/// A record larger than this is taken as a broken page.
const MAX_PAYLOAD: u64 = 64 << 20;

pub struct Db {
    file: std::fs::File,
    page_size: usize,
    /// The page minus the bytes each page keeps for extensions.
    usable: usize,
    /// 1: UTF-8, 2: UTF-16le, 3: UTF-16be.
    encoding: u32,
    /// The log, and where each page's newest committed copy starts in it.
    wal: Vec<u8>,
    in_wal: HashMap<u32, usize>,
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A variable-length integer (1 to 9 bytes, big-endian 7 bits each, the ninth all 8) and its
/// length.
pub(crate) fn varint(b: &[u8]) -> Option<(i64, usize)> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let c = *b.get(i)?;
        if i == 8 {
            return Some((((v << 8) | c as u64) as i64, 9));
        }
        v = (v << 7) | (c & 0x7f) as u64;
        if c & 0x80 == 0 {
            return Some((v as i64, i + 1));
        }
    }
    None
}

/// The log's running checksum over `data` (pairs of 32-bit words), from `s`.
fn checksum(data: &[u8], big: bool, s: (u32, u32)) -> (u32, u32) {
    let (mut s0, mut s1) = s;
    for ch in data.as_chunks::<8>().0 {
        let word = |b: &[u8]| {
            let b: [u8; 4] = b.try_into().unwrap_or_default();
            if big {
                u32::from_be_bytes(b)
            } else {
                u32::from_le_bytes(b)
            }
        };
        s0 = s0.wrapping_add(word(&ch[..4])).wrapping_add(s1);
        s1 = s1.wrapping_add(word(&ch[4..])).wrapping_add(s0);
    }
    (s0, s1)
}

/// Each page's newest copy in a write-ahead log, as a reader recovering it finds them: the
/// frames after the header whose salts are the header's and whose checksums carry on from the
/// one before, up to the last commit frame among them.
fn wal_pages(wal: &[u8], page_size: usize) -> HashMap<u32, usize> {
    let mut pages = HashMap::new();
    let Some(magic) = be32(wal, 0) else {
        return pages;
    };
    if !(magic == WAL_LE || magic == WAL_BE) || be32(wal, 8) != Some(page_size as u32) {
        return pages;
    }
    let big = magic == WAL_BE;
    let (Some(salt1), Some(salt2)) = (be32(wal, 16), be32(wal, 20)) else {
        return pages;
    };
    let mut sum = checksum(&wal[..24], big, (0, 0));
    if Some(sum) != be32(wal, 24).zip(be32(wal, 28)) {
        return pages;
    }
    let mut pending: Vec<(u32, usize)> = Vec::new();
    let mut at = 32;
    while let Some(frame) = wal.get(at..at + 24 + page_size) {
        let (Some(page), Some(commit)) = (be32(frame, 0), be32(frame, 4)) else {
            break;
        };
        if be32(frame, 8) != Some(salt1) || be32(frame, 12) != Some(salt2) {
            break;
        }
        sum = checksum(&frame[..8], big, sum);
        sum = checksum(&frame[24..], big, sum);
        if Some(sum) != be32(frame, 16).zip(be32(frame, 20)) {
            break;
        }
        pending.push((page, at + 24));
        if commit != 0 {
            pages.extend(pending.drain(..));
        }
        at += 24 + page_size;
    }
    pages
}

impl Db {
    /// The database at `path` with its log (`<path>-wal`) when there is one. Blocking.
    pub fn open(path: &Path) -> Option<Db> {
        let file = std::fs::File::open(path).ok()?;
        let mut head = [0u8; 100];
        file.read_exact_at(&mut head, 0).ok()?;
        if &head[..16] != b"SQLite format 3\0" {
            return None;
        }
        let page_size = match be16(&head, 16)? {
            1 => 65_536,
            n if n >= 512 && n.is_power_of_two() => n,
            _ => return None,
        };
        let usable = page_size.checked_sub(head[20] as usize)?;
        if usable < 480 {
            return None;
        }
        let mut wal_path = path.as_os_str().to_owned();
        wal_path.push("-wal");
        let wal = std::fs::read(&wal_path).unwrap_or_default();
        let in_wal = wal_pages(&wal, page_size);
        Some(Db {
            file,
            page_size,
            usable,
            encoding: be32(&head, 56).unwrap_or(1),
            wal,
            in_wal,
        })
    }

    /// Page `n` (from 1): its newest committed copy.
    fn page(&self, n: u32) -> Option<Vec<u8>> {
        if n == 0 {
            return None;
        }
        if let Some(&at) = self.in_wal.get(&n) {
            return self.wal.get(at..at + self.page_size).map(<[u8]>::to_vec);
        }
        let mut b = vec![0u8; self.page_size];
        self.file
            .read_exact_at(&mut b, (n as u64 - 1) * self.page_size as u64)
            .ok()?;
        Some(b)
    }

    /// Every row of the table b-tree rooted at page `root`, each as its rowid and its values,
    /// in no particular order.
    pub fn rows(&self, root: u32, mut each: impl FnMut(i64, Vec<Value>)) {
        let mut stack = vec![root];
        let mut seen = HashSet::new();
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            let Some(page) = self.page(n) else {
                continue;
            };
            let h = if n == 1 { 100 } else { 0 };
            let Some((&kind, cells)) = page.get(h).zip(be16(&page, h + 3)) else {
                continue;
            };
            match kind {
                // Interior: a child per cell, and the right-most one.
                0x05 => {
                    stack.extend(be32(&page, h + 8));
                    for i in 0..cells {
                        if let Some(at) = be16(&page, h + 12 + 2 * i) {
                            stack.extend(be32(&page, at));
                        }
                    }
                }
                // Leaf: the rows.
                0x0d => {
                    for i in 0..cells {
                        let Some(at) = be16(&page, h + 8 + 2 * i) else {
                            break;
                        };
                        if let Some((rowid, payload)) = self.cell(&page, at) {
                            each(rowid, self.record(&payload));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// A table leaf cell at `at`: its rowid and whole payload (its overflow pages followed).
    fn cell(&self, page: &[u8], at: usize) -> Option<(i64, Vec<u8>)> {
        let (size, a) = varint(page.get(at..)?)?;
        let (rowid, b) = varint(page.get(at + a..)?)?;
        let size = u64::try_from(size).ok().filter(|s| *s <= MAX_PAYLOAD)? as usize;
        let start = at + a + b;
        let u = self.usable;
        let x = u - 35;
        let local = if size <= x {
            size
        } else {
            let m = (u - 12) * 32 / 255 - 23;
            let k = m + (size - m) % (u - 4);
            if k <= x { k } else { m }
        };
        let mut out = page.get(start..start + local)?.to_vec();
        let mut next = if size > local {
            be32(page, start + local)?
        } else {
            0
        };
        let mut hops = 0;
        while out.len() < size {
            hops += 1;
            if next == 0 || hops > 100_000 {
                return None;
            }
            let p = self.page(next)?;
            let take = (size - out.len()).min(u - 4);
            out.extend_from_slice(p.get(4..4 + take)?);
            next = be32(&p, 0)?;
        }
        Some((rowid, out))
    }

    /// A record's values (fewer than the table's columns when columns were added after it was
    /// written: those are NULL).
    fn record(&self, b: &[u8]) -> Vec<Value> {
        let mut out = Vec::new();
        let Some((head, mut at)) = varint(b) else {
            return out;
        };
        let head = head.max(0) as usize;
        let mut body = head;
        while at < head {
            let Some((t, n)) = b.get(at..).and_then(varint) else {
                break;
            };
            at += n;
            let (v, len) = self.value(t, b.get(body..).unwrap_or_default());
            body += len;
            out.push(v);
        }
        out
    }

    /// The value of serial type `t` at the start of `b`, and its length.
    fn value(&self, t: i64, b: &[u8]) -> (Value, usize) {
        let int = |n: usize| {
            b.get(..n).map_or(Value::Null, |x| {
                let mut v: i64 = if x[0] & 0x80 != 0 { -1 } else { 0 };
                for &c in x {
                    v = (v << 8) | c as i64;
                }
                Value::Int(v)
            })
        };
        match t {
            0 => (Value::Null, 0),
            1..=4 => (int(t as usize), t as usize),
            5 => (int(6), 6),
            6 => (int(8), 8),
            7 => (
                b.get(..8)
                    .and_then(|x| x.try_into().ok())
                    .map_or(Value::Null, |x| Value::Real(f64::from_be_bytes(x))),
                8,
            ),
            8 => (Value::Int(0), 0),
            9 => (Value::Int(1), 0),
            t if t >= 12 && t % 2 == 0 => {
                let n = ((t - 12) / 2) as usize;
                (
                    b.get(..n).map_or(Value::Null, |x| Value::Blob(x.to_vec())),
                    n,
                )
            }
            t if t >= 13 => {
                let n = ((t - 13) / 2) as usize;
                let v = b
                    .get(..n)
                    .map_or(Value::Null, |x| Value::Text(self.decode(x)));
                (v, n)
            }
            _ => (Value::Null, 0),
        }
    }

    fn decode(&self, x: &[u8]) -> String {
        match self.encoding {
            2 | 3 => {
                let words: Vec<u16> = x
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| {
                        if self.encoding == 2 {
                            u16::from_le_bytes([c[0], c[1]])
                        } else {
                            u16::from_be_bytes([c[0], c[1]])
                        }
                    })
                    .collect();
                String::from_utf16_lossy(&words)
            }
            _ => String::from_utf8_lossy(x).into_owned(),
        }
    }

    /// Table `name`'s columns (from its CREATE TABLE statement) and root page.
    pub fn table(&self, name: &str) -> Option<(Vec<String>, u32)> {
        let mut found = None;
        // sqlite_schema: type, name, tbl_name, rootpage, sql.
        self.rows(1, |_, v| {
            if found.is_none()
                && v.first().and_then(Value::text) == Some("table")
                && v.get(1).and_then(Value::text) == Some(name)
                && let (Some(Value::Int(root)), Some(Value::Text(sql))) = (v.get(3), v.get(4))
            {
                found = Some((columns(sql), *root as u32));
            }
        });
        found
    }
}

/// The column names in a CREATE TABLE statement, in order (table constraints left out).
pub(crate) fn columns(sql: &str) -> Vec<String> {
    let Some(open) = sql.find('(') else {
        return Vec::new();
    };
    // The definitions between the outer brackets, split at the commas at depth one.
    let mut defs = vec![String::new()];
    let mut depth = 0;
    let mut quote: Option<char> = None;
    for c in sql[open + 1..].chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '[') => quote = Some(']'),
            (None, '(') => depth += 1,
            (None, ')') if depth == 0 => break,
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                defs.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(d) = defs.last_mut() {
            d.push(c);
        }
    }
    defs.iter()
        .filter_map(|d| {
            let d = d.trim();
            let name = match d.chars().next()? {
                q @ ('"' | '`') => d[1..].split(q).next()?.to_string(),
                '[' => d[1..].split(']').next()?.to_string(),
                _ => d.split_whitespace().next()?.to_string(),
            };
            let constraint = matches!(
                name.to_ascii_lowercase().as_str(),
                "constraint" | "primary" | "unique" | "check" | "foreign"
            ) && !d.starts_with(['"', '`', '[']);
            (!constraint).then_some(name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_are_read() {
        assert_eq!(varint(&[0x05]), Some((5, 1)));
        assert_eq!(varint(&[0x81, 0x00]), Some((128, 2)));
        assert_eq!(varint(&[0xff; 9]), Some((-1, 9)));
        assert_eq!(varint(&[0x81]), None);
    }

    #[test]
    fn columns_come_from_the_create_statement() {
        let sql = r#"CREATE TABLE "workspaces" (
  workspace_id INTEGER PRIMARY KEY,
  paths TEXT,
  remote_connection_id INTEGER REFERENCES remote_connections (id),
  timestamp TEXT DEFAULT CURRENT_TIMESTAMP NOT NULL,
  "odd, name" REAL,
  CHECK (x > 0),
  PRIMARY KEY (a, b)
, identity_paths TEXT) STRICT"#;
        assert_eq!(
            columns(sql),
            [
                "workspace_id",
                "paths",
                "remote_connection_id",
                "timestamp",
                "odd, name",
                "identity_paths"
            ]
        );
    }
}
