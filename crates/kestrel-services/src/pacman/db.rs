//! pacman's databases, read as libalpm reads them: the local one is a folder per installed
//! package (`<dbpath>/local/<name>-<version>/desc`, be_local.c), a sync one a tarball of the
//! same folders (`<repo>.db`, be_sync.c), gzip (Arch) or zstd (CachyOS) compressed. Only what
//! the update check needs is kept: name, version and groups.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

/// One package as a `desc` file describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pkg {
    pub name: String,
    pub version: String,
    pub groups: Vec<String>,
}

/// A `desc` file: `%KEY%` lines, each followed by its values one per line up to a blank line
/// (libalpm's sync_db_read / local_db_read).
pub fn parse_desc(text: &str) -> Pkg {
    let mut p = Pkg::default();
    let mut key = "";
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            key = "";
        } else if line.len() > 2 && line.starts_with('%') && line.ends_with('%') && key.is_empty() {
            key = line;
        } else {
            match key {
                "%NAME%" => p.name = line.to_string(),
                "%VERSION%" => p.version = line.to_string(),
                "%GROUPS%" => p.groups.push(line.to_string()),
                _ => {}
            }
        }
    }
    p
}

/// Every installed package (name, version), by name.
pub fn local(dbpath: &Path) -> io::Result<Vec<(String, String)>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dbpath.join("local"))? {
        let e = e?;
        // ALPM_DB_VERSION and anything else that is not a package's folder.
        if !e.file_type()?.is_dir() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path().join("desc")) else {
            continue;
        };
        let p = parse_desc(&text);
        if !p.name.is_empty() && !p.version.is_empty() {
            v.push((p.name, p.version));
        }
    }
    v.sort();
    Ok(v)
}

/// A database tarball's contents, decompressed by its magic number as libarchive does.
fn tarball(path: &Path) -> io::Result<Box<dyn Read>> {
    let mut f = BufReader::new(std::fs::File::open(path)?);
    let head = f.fill_buf()?;
    if head.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(flate2::read::MultiGzDecoder::new(f)))
    } else if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let z = ruzstd::decoding::StreamingDecoder::new(f)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Box::new(z))
    } else if head.get(257..262) == Some(b"ustar") || head.is_empty() {
        Ok(Box::new(f))
    } else {
        Err(io::Error::other(
            "compressed in a format not read here (gzip, zstd or plain tar are)",
        ))
    }
}

/// A sync database's packages whose names are in `wanted`, by name.
pub fn sync(path: &Path, wanted: &HashSet<&str>) -> io::Result<HashMap<String, Pkg>> {
    let mut out = HashMap::new();
    let mut archive = tar::Archive::new(tarball(path)?);
    for e in archive.entries()? {
        let mut e = e?;
        if !e.header().entry_type().is_file() || e.path()?.file_name() != Some("desc".as_ref()) {
            continue;
        }
        let mut text = String::new();
        e.read_to_string(&mut text)?;
        let p = parse_desc(&text);
        if wanted.contains(p.name.as_str()) && !p.version.is_empty() {
            out.insert(p.name.clone(), p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = "%FILENAME%\nfoo-1.0-1-x86_64.pkg.tar.zst\n\n%NAME%\nfoo\n\n%BASE%\nfoo\n\n\
        %VERSION%\n1:1.0-1\n\n%GROUPS%\nbase-devel\nxorg\n\n%DEPENDS%\nglibc\n\n";

    #[test]
    fn desc_fields() {
        assert_eq!(
            parse_desc(DESC),
            Pkg {
                name: "foo".into(),
                version: "1:1.0-1".into(),
                groups: vec!["base-devel".into(), "xorg".into()],
            }
        );
    }

    /// A tarball as repo-add makes it (gzip-compressed folders of desc files), read back.
    #[test]
    fn sync_tarball() {
        let d = std::env::temp_dir().join(format!("kestrel-syncdb-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (dir, body) in [
            ("foo-1:1.0-1/desc", DESC.to_string()),
            (
                "bar-2-1/desc",
                "%NAME%\nbar\n\n%VERSION%\n2-1\n".to_string(),
            ),
        ] {
            let mut h = tar::Header::new_ustar();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, dir, body.as_bytes()).unwrap();
        }
        let gz = b.into_inner().unwrap().finish().unwrap();
        let path = d.join("test.db");
        std::fs::write(&path, gz).unwrap();
        let got = sync(&path, &HashSet::from(["foo", "baz"])).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got["foo"].version, "1:1.0-1");
        let _ = std::fs::remove_dir_all(&d);
    }
}
