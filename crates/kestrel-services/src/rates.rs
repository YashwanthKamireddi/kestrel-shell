//! Exchange rates: the European Central Bank's daily reference rates (about 30 currencies
//! against the euro, published once each working day around 16:00 CET; no account, no key).
//! Read at most once a day, when a currency is converted, and kept on disk, so a conversion
//! works offline with the last rates (shown with their date).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";

/// How long rates are used before they are read again.
pub const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rates {
    /// The day the bank published them ("2026-11-24").
    pub date: String,
    /// When they were read, in seconds since 1970.
    pub fetched: u64,
    /// Units of each currency for one euro (the euro itself included, at 1).
    pub per_euro: Vec<(String, f64)>,
}

impl Rates {
    /// Units of `code` for one euro.
    pub fn rate(&self, code: &str) -> Option<f64> {
        self.per_euro
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(code))
            .map(|(_, r)| *r)
    }

    /// `amount` of `from` in `to`.
    pub fn convert(&self, amount: f64, from: &str, to: &str) -> Option<f64> {
        Some(amount / self.rate(from)? * self.rate(to)?)
    }

    /// Whether they were read longer ago than `FRESH` (or in the future: a clock set back).
    pub fn stale(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now < self.fetched || now - self.fetched > FRESH.as_secs()
    }
}

fn cache_file() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| std::path::PathBuf::from(p).join(".cache")))?;
    Some(base.join("kestrel").join("rates.json"))
}

/// The rates kept on disk, if any. Blocking: for a background thread.
pub fn cached() -> Option<Rates> {
    serde_json::from_slice(&std::fs::read(cache_file()?).ok()?).ok()
}

/// Keeps `r` for the next start (replaced whole: never half a file). Blocking.
pub fn keep(r: &Rates) {
    let (Some(f), Ok(bytes)) = (cache_file(), serde_json::to_vec(r)) else {
        return;
    };
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// Today's rates from the bank, kept on disk once read. The error says why in words.
pub async fn fetch() -> Result<Rates, String> {
    let text = crate::web::client()
        .get(URL)
        .send()
        .await
        .map_err(|_| "No connection to the European Central Bank".to_string())?
        .error_for_status()
        .map_err(|e| {
            format!(
                "The European Central Bank answered {}",
                e.status().map_or(0, |s| s.as_u16())
            )
        })?
        .text()
        .await
        .map_err(|_| "No connection to the European Central Bank".to_string())?;
    let mut r = parse(&text)
        .ok_or_else(|| "The European Central Bank's rates were unreadable".to_string())?;
    r.fetched = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let kept = r.clone();
    let _ = tokio::task::spawn_blocking(move || keep(&kept)).await;
    Ok(r)
}

/// The bank's XML: `<Cube time='2026-11-24'>` and a `<Cube currency='USD' rate='1.0963'/>`
/// for each currency.
fn parse(xml: &str) -> Option<Rates> {
    let attr = |s: &str, name: &str| -> Option<String> {
        let rest = s.split(&format!("{name}=")).nth(1)?;
        let q = rest.chars().next()?;
        Some(rest[1..].split(q).next()?.to_string())
    };
    let date = xml.split("<Cube ").find_map(|c| attr(c, "time"))?;
    let mut per_euro: Vec<(String, f64)> = xml
        .split("<Cube ")
        .filter_map(|c| {
            let code = attr(c, "currency")?;
            let rate: f64 = attr(c, "rate")?.parse().ok()?;
            (code.len() == 3 && rate > 0.0 && rate.is_finite()).then_some((code, rate))
        })
        .collect();
    if per_euro.is_empty() {
        return None;
    }
    per_euro.push(("EUR".into(), 1.0));
    Some(Rates {
        date,
        fetched: 0,
        per_euro,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_banks_daily_file_is_read() {
        let xml = "<?xml version=\"1.0\"?><gesmes:Envelope><Cube>\n\
                   <Cube time='2026-11-24'>\n\
                   <Cube currency='USD' rate='1.0963'/>\n\
                   <Cube currency='INR' rate='92.5'/>\n\
                   <Cube currency='JPY' rate='174.39'/></Cube></Cube></gesmes:Envelope>";
        let r = super::parse(xml).unwrap();
        assert_eq!(r.date, "2026-11-24");
        assert_eq!(r.rate("usd"), Some(1.0963));
        assert_eq!(r.rate("EUR"), Some(1.0));
        let v = r.convert(100.0, "USD", "INR").unwrap();
        assert!((v - 100.0 / 1.0963 * 92.5).abs() < 1e-9);
        assert!(r.convert(1.0, "USD", "XYZ").is_none());
        assert!(super::parse("<html>nothing</html>").is_none());
    }
}
