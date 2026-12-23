//! QR codes, read and made, pure Rust (KDE Spectacle's and Omarchy's QR scan, Android's and
//! iOS's Wi-Fi sharing): `read` finds and decodes one in a picture of the screen (rqrr, quirc's
//! design), `make` lays one out as modules (qrcode) for kestrel to draw, and Wi-Fi's
//! `WIFI:T:…;S:…;P:…;;` payload (ZXing's format, which phones' cameras read) is parsed and
//! written here. Nothing touches the disk.

/// A QR code laid out: `width` modules square, row by row, `true` for a dark one. No quiet zone
/// (the drawing adds its own margin). `Debug` shows its size only: a shared network's code
/// carries its password.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    pub width: usize,
    pub dark: Vec<bool>,
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Code({0}×{0})", self.width)
    }
}

impl Code {
    /// Whether the module at column `x`, row `y` is dark (outside: light).
    pub fn at(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.width && self.dark[y * self.width + x]
    }
}

/// `text` as a QR code (the smallest version that holds it at error correction level M, the
/// encoder's default), or None when it is too long for any.
pub fn make(text: &str) -> Option<Code> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(Code {
        width: code.width(),
        dark: code
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect(),
    })
}

/// Screen QR codes are often a few pixels a module: pictures narrower than this are enlarged by
/// a whole factor (each pixel repeated, edges kept sharp) before looking.
const FINDABLE_W: usize = 480;

/// The text of the first QR code found in an opaque RGBA picture `w` × `h`, or why there is
/// none. Dark on light is tried first, then light on dark (a code shown on a dark page). Text
/// that is not UTF-8 is read as far as it is. Blocking: call off the UI thread.
pub fn read(rgba: &[u8], w: u32, h: u32) -> Result<String, String> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Err("a broken picture".into());
    }
    // Rec. 601 luma, as image's to_luma8.
    let luma: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            ((299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2])) / 1000) as u8
        })
        .collect();
    let k = (FINDABLE_W / w).clamp(1, 4);
    let mut found = false;
    for invert in [false, true] {
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(w * k, h * k, |x, y| {
            let v = luma[(y / k) * w + x / k];
            if invert { 255 - v } else { v }
        });
        for grid in img.detect_grids() {
            found = true;
            let mut out = Vec::new();
            if grid.decode_to(&mut out).is_ok() {
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
        }
    }
    Err(if found {
        "The code is damaged or only partly in view"
    } else {
        "No QR code in that part of the screen"
    }
    .into())
}

/// How a Wi-Fi network is secured, as its QR code says (`T:`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Security {
    /// Open (`nopass`, or no `T:`).
    #[default]
    Open,
    /// WPA or WPA2 Personal (`WPA`, `WPA2`).
    Wpa,
    /// WPA3 Personal (`SAE`).
    Sae,
    /// WEP (`WEP`).
    Wep,
    /// Anything else (WPA2-EAP, enterprise): a password alone does not join it.
    Other,
}

/// A Wi-Fi network as its QR code gives it. The password never shows in `Debug` (log lines).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String,
    pub security: Security,
    pub password: Option<String>,
    /// It does not announce its name (`H:true`).
    pub hidden: bool,
}

impl std::fmt::Debug for Wifi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wifi")
            .field("ssid", &self.ssid)
            .field("security", &self.security)
            .field("password", &self.password.as_ref().map(|_| "…"))
            .field("hidden", &self.hidden)
            .finish()
    }
}

/// The characters ZXing's Wi-Fi format escapes with a backslash.
const SPECIAL: &[char] = &['\\', ';', ',', ':', '"'];

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if SPECIAL.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A `WIFI:` payload's fields, unescaped: `T:WPA;S:name;P:pass;H:true;;` in any order, keys
/// in any case. A value in unescaped double quotes (older generators quote names that look like
/// hex) loses them.
pub fn parse_wifi(text: &str) -> Option<Wifi> {
    let text = text.trim();
    let body = text
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("WIFI:"))
        .map(|_| &text[5..])?;
    // Each field's key, and its value's characters with whether each was escaped.
    let mut fields: Vec<(String, Vec<(char, bool)>)> = Vec::new();
    let (mut key, mut value, mut in_value) = (String::new(), Vec::new(), false);
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        let (c, escaped) = match c {
            '\\' => match chars.next() {
                Some(n) => (n, true),
                None => break,
            },
            c => (c, false),
        };
        match (c, escaped, in_value) {
            (';', false, true) => {
                fields.push((
                    std::mem::take(&mut key).to_ascii_uppercase(),
                    std::mem::take(&mut value),
                ));
                in_value = false;
            }
            (';', false, false) => key.clear(),
            (':', false, false) => in_value = true,
            (c, e, true) => value.push((c, e)),
            (c, _, false) => key.push(c),
        }
    }
    if in_value {
        fields.push((key.to_ascii_uppercase(), value));
    }
    let get = |k: &str| {
        fields.iter().find(|(key, _)| key == k).map(|(_, v)| {
            let quoted = v.len() >= 2 && v[0] == ('"', false) && v[v.len() - 1] == ('"', false);
            let v = if quoted { &v[1..v.len() - 1] } else { &v[..] };
            v.iter().map(|(c, _)| *c).collect::<String>()
        })
    };
    let ssid = get("S").filter(|s| !s.is_empty())?;
    let security = match get("T").unwrap_or_default().to_ascii_uppercase().as_str() {
        "" | "NOPASS" => Security::Open,
        "WPA" | "WPA2" | "WPA/WPA2" => Security::Wpa,
        "SAE" | "WPA3" => Security::Sae,
        "WEP" => Security::Wep,
        _ => Security::Other,
    };
    Some(Wifi {
        ssid,
        security,
        password: get("P").filter(|p| !p.is_empty()),
        hidden: get("H").is_some_and(|h| h.eq_ignore_ascii_case("true")),
    })
}

/// `w` as a `WIFI:` payload, every value escaped; what a phone's camera reads to join it.
pub fn wifi_payload(w: &Wifi) -> String {
    let t = match w.security {
        Security::Open | Security::Other => "nopass",
        Security::Wpa => "WPA",
        Security::Sae => "SAE",
        Security::Wep => "WEP",
    };
    let mut out = format!("WIFI:T:{t};S:{};", escape(&w.ssid));
    if let Some(p) = w
        .password
        .as_deref()
        .filter(|_| w.security != Security::Open)
    {
        out.push_str(&format!("P:{};", escape(p)));
    }
    if w.hidden {
        out.push_str("H:true;");
    }
    out.push(';');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `code` drawn as a screen would show it: `px` pixels a module, a 4-module quiet zone,
    /// dark modules `ink` on `paper`.
    fn draw(code: &Code, px: usize, ink: u8, paper: u8) -> (Vec<u8>, u32) {
        let side = (code.width + 8) * px;
        let mut rgba = Vec::with_capacity(side * side * 4);
        for y in 0..side {
            for x in 0..side {
                let (mx, my) = ((x / px).wrapping_sub(4), (y / px).wrapping_sub(4));
                let v = if code.at(mx, my) { ink } else { paper };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        (rgba, side as u32)
    }

    #[test]
    fn a_code_made_here_reads_back() {
        let text = "https://example.org/a?b=c&d=é";
        let code = make(text).unwrap();
        for px in [2, 5] {
            let (rgba, side) = draw(&code, px, 20, 240);
            assert_eq!(
                read(&rgba, side, side).as_deref(),
                Ok(text),
                "{px} px a module"
            );
        }
    }

    #[test]
    fn a_light_code_on_dark_reads_too() {
        let code = make("light on dark").unwrap();
        let (rgba, side) = draw(&code, 4, 235, 10);
        assert_eq!(read(&rgba, side, side).as_deref(), Ok("light on dark"));
    }

    #[test]
    fn no_code_says_so() {
        let rgba = vec![128u8; 64 * 64 * 4];
        assert!(read(&rgba, 64, 64).is_err());
    }

    #[test]
    fn a_wifi_payload_with_escapes_parses() {
        let w = parse_wifi(r#"WIFI:S:Caf\;e \"Lune\:2\";T:WPA;P:pa\\ss\,word;H:true;;"#).unwrap();
        assert_eq!(w.ssid, r#"Caf;e "Lune:2""#);
        assert_eq!(w.security, Security::Wpa);
        assert_eq!(w.password.as_deref(), Some(r"pa\ss,word"));
        assert!(w.hidden);
    }

    #[test]
    fn wifi_fields_in_any_case_and_open_networks() {
        let w = parse_wifi("wifi:t:nopass;s:Library;;").unwrap();
        assert_eq!(w.ssid, "Library");
        assert_eq!(w.security, Security::Open);
        assert_eq!(w.password, None);
        assert!(!w.hidden);
        assert_eq!(
            parse_wifi("WIFI:T:SAE;S:\"Home\";P:x;;").unwrap().ssid,
            "Home"
        );
        assert_eq!(
            parse_wifi("WIFI:T:WPA2-EAP;S:Corp;E:PEAP;;")
                .unwrap()
                .security,
            Security::Other
        );
        assert!(parse_wifi("WIFI:T:WPA;P:nameless;;").is_none());
        assert!(parse_wifi("https://example.org").is_none());
    }

    #[test]
    fn a_shared_network_round_trips_through_a_code() {
        let w = Wifi {
            ssid: "Orchard: 5G; \"guest\"".into(),
            security: Security::Wpa,
            password: Some(r"a,b;c\d".into()),
            hidden: false,
        };
        let payload = wifi_payload(&w);
        assert_eq!(
            payload,
            r#"WIFI:T:WPA;S:Orchard\: 5G\; \"guest\";P:a\,b\;c\\d;;"#
        );
        let code = make(&payload).unwrap();
        let (rgba, side) = draw(&code, 3, 0, 255);
        let read_back = read(&rgba, side, side).unwrap();
        assert_eq!(parse_wifi(&read_back), Some(w));
    }

    #[test]
    fn the_password_stays_out_of_log_lines() {
        let w = Wifi {
            ssid: "Net".into(),
            security: Security::Wpa,
            password: Some("hunter2".into()),
            hidden: false,
        };
        assert!(!format!("{w:?}").contains("hunter2"));
    }
}
