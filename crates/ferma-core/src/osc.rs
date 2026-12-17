//! Helpers for OSC payloads.

use crate::Progress;

/// Joins OSC parameters back with ';' (titles and URIs may contain it).
pub(crate) fn join(parts: &[&[u8]]) -> String {
    let mut s = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            s.push(';');
        }
        s.push_str(&String::from_utf8_lossy(p));
    }
    s
}

/// Standard base64 with optional padding. `None` on an invalid byte.
pub(crate) fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3 + 3);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &b in input {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Host and path of a `file://host/path` URL (OSC 7), percent-decoded.
pub(crate) fn file_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("file://")?;
    let at = rest.find('/')?;
    Some((percent_decode(&rest[..at]), percent_decode(&rest[at..])))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// OSC 9;4;state;share (ConEmu, Windows Terminal; FR-TAB-17): `params` from the state on. None
/// for what is no progress.
pub(crate) fn progress(params: &[&[u8]]) -> Option<Progress> {
    // A share left out or empty is None; anything but digits makes the whole sequence void.
    let share = match params.get(1) {
        None | Some([]) => None,
        Some(p) if p.iter().all(u8::is_ascii_digit) => {
            // Over 100 is 100, however many digits it has.
            Some(p.iter().fold(0u32, |n, &d| (n * 10 + u32::from(d - b'0')).min(100)) as u8)
        }
        Some(_) => return None,
    };
    Some(match *params.first()? {
        b"0" => Progress::None,
        b"1" => Progress::Share(share.unwrap_or(0)),
        b"2" => Progress::Error(share),
        b"3" => Progress::Busy,
        b"4" => Progress::Paused(share),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(base64_decode(b"aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode(b"aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64_decode(b"").unwrap(), b"");
        assert!(base64_decode(b"a$b").is_none());
    }

    #[test]
    fn file_url() {
        let url = super::file_url;
        assert_eq!(url("file://mac.local/Users/me/My%20Dir").unwrap(), ("mac.local".into(), "/Users/me/My Dir".into()));
        assert_eq!(url("file:///tmp").unwrap(), (String::new(), "/tmp".into()));
        assert!(url("http://x/y").is_none());
        assert_eq!(url("file://h/a%2").unwrap(), ("h".into(), "/a%2".into()));
    }
}
