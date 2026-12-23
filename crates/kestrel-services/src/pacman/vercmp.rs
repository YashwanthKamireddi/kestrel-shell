//! pacman's version comparison (`alpm_pkg_vercmp`), ported line for line from
//! lib/libalpm/version.c: `[epoch:]version[-release]`, each part compared by RPM's segment
//! rules (`rpmvercmp`). Bytes are classified as C's `isdigit` / `isalpha` do in the C locale
//! (ASCII only).

use std::cmp::Ordering;

/// `[epoch:]version[-release]` (version.c's parseEVR): the epoch is the leading digits before
/// a `:` ("0" when absent or empty), the release what follows the last `-` after them.
fn parse_evr(evr: &str) -> (&str, &str, Option<&str>) {
    let b = evr.as_bytes();
    let s = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let (epoch, rest_at) = if b.get(s) == Some(&b':') {
        (if s == 0 { "0" } else { &evr[..s] }, s + 1)
    } else {
        ("0", 0)
    };
    // The last '-' at or after the epoch's digits (strrchr from there).
    let se = evr[s..].rfind('-').map(|i| s + i);
    match se {
        Some(i) if i >= rest_at => (epoch, &evr[rest_at..i], Some(&evr[i + 1..])),
        // A '-' before the version's start cannot occur: s ends on ':' or on a non-digit.
        _ => (epoch, &evr[rest_at..], None),
    }
}

/// RPM's segment comparison (version.c's rpmvercmp).
fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (s1, s2) = (a.as_bytes(), b.as_bytes());
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let (mut one, mut two) = (0usize, 0usize);
    let (mut ptr1, mut ptr2) = (0usize, 0usize);
    while at(s1, one) != 0 && at(s2, two) != 0 {
        while at(s1, one) != 0 && !at(s1, one).is_ascii_alphanumeric() {
            one += 1;
        }
        while at(s2, two) != 0 && !at(s2, two).is_ascii_alphanumeric() {
            two += 1;
        }
        // The end of either: done with the loop.
        if at(s1, one) == 0 || at(s2, two) == 0 {
            break;
        }
        // Separators of different lengths decide.
        if one - ptr1 != two - ptr2 {
            return (one - ptr1).cmp(&(two - ptr2));
        }
        ptr1 = one;
        ptr2 = two;
        // The first completely numeric or completely alphabetic segment.
        let isnum = at(s1, ptr1).is_ascii_digit();
        if isnum {
            while at(s1, ptr1).is_ascii_digit() {
                ptr1 += 1;
            }
            while at(s2, ptr2).is_ascii_digit() {
                ptr2 += 1;
            }
        } else {
            while at(s1, ptr1).is_ascii_alphabetic() {
                ptr1 += 1;
            }
            while at(s2, ptr2).is_ascii_alphabetic() {
                ptr2 += 1;
            }
        }
        // Cannot happen (the first string has a segment here); version.c answers -1.
        if one == ptr1 {
            return Ordering::Less;
        }
        // Segments of different types: numeric is newer than alphabetic.
        if two == ptr2 {
            return if isnum {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let (mut x, mut y) = (&s1[one..ptr1], &s2[two..ptr2]);
        if isnum {
            // Leading zeros dropped; the longer number wins.
            while x.first() == Some(&b'0') {
                x = &x[1..];
            }
            while y.first() == Some(&b'0') {
                y = &y[1..];
            }
            match x.len().cmp(&y.len()) {
                Ordering::Equal => {}
                o => return o,
            }
        }
        match x.cmp(y) {
            Ordering::Equal => {}
            o => return o,
        }
        one = ptr1;
        two = ptr2;
    }
    let (c1, c2) = (at(s1, one), at(s2, two));
    // Every segment equal, only the separators differed.
    if c1 == 0 && c2 == 0 {
        return Ordering::Equal;
    }
    // The final showdown: a remaining alphabetic part never beats an empty one.
    if (c1 == 0 && !c2.is_ascii_alphabetic()) || c1.is_ascii_alphabetic() {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// `alpm_pkg_vercmp`: epochs first, then versions, then releases when both have one.
pub fn vercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (e1, v1, r1) = parse_evr(a);
    let (e2, v2, r2) = parse_evr(b);
    rpmvercmp(e1, e2)
        .then_with(|| rpmvercmp(v1, v2))
        .then_with(|| match (r1, r2) {
            (Some(r1), Some(r2)) => rpmvercmp(r1, r2),
            _ => Ordering::Equal,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// pacman's test/util/vercmptest.sh, every case, each also checked reversed.
    #[test]
    fn same_answers_as_vercmptest() {
        let cases: &[(&str, &str, i32)] = &[
            // all similar length, no pkgrel
            ("1.5.0", "1.5.0", 0),
            ("1.5.1", "1.5.0", 1),
            // mixed length
            ("1.5.1", "1.5", 1),
            // with pkgrel, simple
            ("1.5.0-1", "1.5.0-1", 0),
            ("1.5.0-1", "1.5.0-2", -1),
            ("1.5.0-1", "1.5.1-1", -1),
            ("1.5.0-2", "1.5.1-1", -1),
            // with pkgrel, mixed lengths
            ("1.5-1", "1.5.1-1", -1),
            ("1.5-2", "1.5.1-1", -1),
            ("1.5-2", "1.5.1-2", -1),
            // mixed pkgrel inclusion
            ("1.5", "1.5-1", 0),
            ("1.5-1", "1.5", 0),
            ("1.1-1", "1.1", 0),
            ("1.0-1", "1.1", -1),
            ("1.1-1", "1.0", 1),
            // alphanumeric versions
            ("1.5b-1", "1.5-1", -1),
            ("1.5b", "1.5", -1),
            ("1.5b-1", "1.5", -1),
            ("1.5b", "1.5.1", -1),
            // from the manpage
            ("1.0a", "1.0alpha", -1),
            ("1.0alpha", "1.0b", -1),
            ("1.0b", "1.0beta", -1),
            ("1.0beta", "1.0rc", -1),
            ("1.0rc", "1.0", -1),
            // going crazy? alpha-dotted versions
            ("1.5.a", "1.5", 1),
            ("1.5.b", "1.5.a", 1),
            ("1.5.1", "1.5.b", 1),
            // alpha dots and dashes
            ("1.5.b-1", "1.5.b", 0),
            ("1.5-1", "1.5.b", -1),
            // same/similar content, differing separators
            ("2.0", "2_0", 0),
            ("2.0_a", "2_0.a", 0),
            ("2.0a", "2.0.a", -1),
            ("2___a", "2_a", 1),
            // epoch included version comparisons
            ("0:1.0", "0:1.0", 0),
            ("0:1.0", "0:1.1", -1),
            ("1:1.0", "0:1.0", 1),
            ("1:1.0", "0:1.1", 1),
            ("1:1.0", "2:1.1", -1),
            // epoch + sometimes present pkgrel
            ("1:1.0", "0:1.0-1", 1),
            ("1:1.0-1", "0:1.1-1", 1),
            // epoch included on one version
            ("0:1.0", "1.0", 0),
            ("0:1.0", "1.1", -1),
            ("0:1.1", "1.0", 1),
            ("1:1.0", "1.0", 1),
            ("1:1.0", "1.1", 1),
            ("1:1.1", "1.1", 1),
        ];
        let ord = |n: i32| n.cmp(&0);
        for &(a, b, want) in cases {
            assert_eq!(vercmp(a, b), ord(want), "{a} vs {b}");
            assert_eq!(vercmp(b, a), ord(-want), "{b} vs {a}");
        }
    }

    #[test]
    fn epoch_version_release() {
        assert_eq!(parse_evr("1:2.3-4"), ("1", "2.3", Some("4")));
        assert_eq!(parse_evr("2.3-4"), ("0", "2.3", Some("4")));
        assert_eq!(parse_evr(":2.3"), ("0", "2.3", None));
        assert_eq!(parse_evr("2.3-r1-4"), ("0", "2.3-r1", Some("4")));
        assert_eq!(parse_evr("12"), ("0", "12", None));
    }
}
