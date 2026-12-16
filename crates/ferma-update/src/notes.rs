//! What's New (FR-UPD-3): the part of CHANGELOG.md between two versions, as the window for text
//! shows it.

use crate::parse_version;

/// The languages Ferma's changelog is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

impl Lang {
    pub fn named(name: &str) -> Lang {
        if name == "ru" || name.starts_with("ru-") { Lang::Ru } else { Lang::En }
    }

    pub fn file(self) -> &'static str {
        match self {
            Lang::En => "CHANGELOG.md",
            Lang::Ru => "CHANGELOG.ru.md",
        }
    }

    /// "2026-12-16" as it is read; anything else as it is.
    fn date(self, iso: &str) -> String {
        const EN: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        const RU: [&str; 12] = [
            "января",
            "февраля",
            "марта",
            "апреля",
            "мая",
            "июня",
            "июля",
            "августа",
            "сентября",
            "октября",
            "ноября",
            "декабря",
        ];
        let parts: Vec<u32> = iso.split('-').filter_map(|p| p.parse().ok()).collect();
        match (&parts[..], self) {
            (&[y, m @ 1..=12, d], Lang::En) => format!("{} {d}, {y}", EN[m as usize - 1]),
            (&[y, m @ 1..=12, d], Lang::Ru) => format!("{d} {} {y}", RU[m as usize - 1]),
            _ => iso.to_string(),
        }
    }
}

/// Where the files a changelog names are read, at the version it is of.
const FILES: &str = "https://github.com/efureev/rust-ferma/blob";

/// The changes of every version after `from` up to `to`, the newest first as in the file. Empty
/// when there are none.
pub fn between(changelog: &str, from: &str, to: &str, lang: Lang) -> String {
    let (Some(from), Some(to)) = (parse_version(from), parse_version(to)) else { return String::new() };
    let mut out = String::new();
    let mut on = false;
    for line in changelog.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            let (name, date) = head.split_once(']').unwrap_or((head, ""));
            let name = name.trim_start_matches('[');
            on = parse_version(name).is_some_and(|v| v > from && v <= to);
            if on {
                let date = lang.date(date.trim_matches([' ', '—', '–', '-']));
                out.push_str(format!("## **Ferma {name}** {date}").trim_end());
                out.push('\n');
            }
            continue;
        }
        // The addresses of the versions at the end of the file.
        if line.starts_with('[') && line.contains("]: ") {
            break;
        }
        if on {
            out.push_str(line);
            out.push('\n');
        }
    }
    with_addresses(&without_numbers(out.trim_end()), to)
}

/// A link to a file of the repository, "[docs/settings.md](docs/settings.md#paths)", leads to it on
/// GitHub.
fn with_addresses(text: &str, (a, b, c): (u64, u64, u64)) -> String {
    let mut parts = text.split("](");
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        out.push_str("](");
        let inside = !p.contains("://") || p.find(')') < p.find("://");
        if inside && p.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            out.push_str(&format!("{FILES}/v{a}.{b}.{c}/"));
        }
        out.push_str(p);
    }
    out
}

/// Numbers of requirements at the start of brackets, "(FR-TAB-15, AT-12)", also over two lines, are
/// for the developers of Ferma: they go, and brackets with nothing else in them with them.
fn without_numbers(text: &str) -> String {
    let number = |s: &str| {
        let mut parts = s.trim().split('-');
        let kind = parts.next().unwrap_or("");
        let last = parts.next_back().unwrap_or("");
        matches!(kind, "FR" | "NFR" | "AT" | "ADR")
            && !last.is_empty()
            && last.bytes().all(|b| b.is_ascii_digit())
            && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_uppercase()))
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('(') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let mut closed = false;
        // A number is short: a file of brackets only stays quick.
        while let Some(n) = rest.bytes().take(40).position(|b| b == b',' || b == b')').filter(|&n| number(&rest[..n])) {
            closed = rest.as_bytes()[n] == b')';
            rest = &rest[n + 1..];
            if closed {
                break;
            }
            rest = rest.trim_start();
        }
        if closed {
            out.truncate(out.trim_end_matches([' ', '\n']).len());
        } else {
            out.push('(');
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: &str = include_str!("../../../CHANGELOG.md");
    const RU: &str = include_str!("../../../CHANGELOG.ru.md");

    fn versions(notes: &str) -> Vec<String> {
        let name = |l: &str| l.strip_prefix("## **Ferma ")?.split_once("**").map(|(v, _)| v.to_string());
        notes.lines().filter_map(name).collect()
    }

    #[test]
    fn every_version_after_the_installed_one_is_there() {
        // FR-UPD-3, on the changelogs of Ferma as they are.
        for (file, lang) in [(EN, Lang::En), (RU, Lang::Ru)] {
            let of = |from, to| versions(&between(file, from, to, lang));
            assert_eq!(of("0.1.23", "0.1.24"), ["0.1.24"]);
            assert_eq!(of("0.1.21", "0.1.24"), ["0.1.24", "0.1.23", "0.1.22"]);
            // Not up to the newest of the file, and with a "v".
            assert_eq!(of("v0.1.21", "v0.1.23"), ["0.1.23", "0.1.22"]);
            // Neither of the two is in the file: what is between them.
            assert_eq!(of("0.0.1", "0.1.1"), versions(&between(file, "0.0.0", "0.1.1", lang)));
            assert_eq!(of("0.1.23", "9.0.0"), versions(&between(file, "0.1.23", "8.9.9", lang)));
            for none in [("0.1.24", "0.1.24"), ("0.1.24", "0.1.20"), ("9.0.0", "9.0.1"), ("new", "0.1.24")] {
                assert_eq!(between(file, none.0, none.1, lang), "", "{none:?}");
            }
        }
        assert!(between(EN, "0.1.23", "0.1.24", Lang::En).starts_with("## **Ferma 0.1.24** December 16, 2026\n\n### "));
        assert!(between(RU, "0.1.23", "0.1.24", Lang::Ru).starts_with("## **Ferma 0.1.24** 16 декабря 2026\n\n### "));
    }

    #[test]
    fn what_is_for_developers_is_left_out() {
        for (file, lang) in [(EN, Lang::En), (RU, Lang::Ru)] {
            let all = between(file, "0.0.0", "99.0.0", lang);
            assert!(versions(&all).len() > 15, "{}", versions(&all).len());
            for mark in ["(FR-", "(NFR-", "(ADR-", "(AT-", "Unreleased", "]: http", " :", " .\n", "()"] {
                let found = all.find(mark).map(|i| all[..i].lines().last().unwrap_or("").to_string());
                assert_eq!(found, None, "{mark}");
            }
        }
        let one =
            "- **Pins** (FR-TAB-15,\n  FR-SES-12): a tab (of yours) stays (NFR-MEM-5, AT-9).\n- b (FR-)(FR-X) (3)";
        assert_eq!(without_numbers(one), "- **Pins**: a tab (of yours) stays.\n- b (FR-)(FR-X) (3)");
        assert_eq!(without_numbers("open ( and (FR-A-1"), "open ( and (FR-A-1");
        // Review: 1 MB of brackets took minutes.
        let start = std::time::Instant::now();
        let many = "(".repeat(1 << 20);
        assert!(without_numbers(&many) == many && start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!(without_numbers("x (FR-IN-11,\n  [a](b)), (ADR-0016, why)"), "x ([a](b)), (why)");
    }

    #[test]
    fn the_files_it_names_open_on_github() {
        let all = between(EN, "0.0.0", "0.1.24", Lang::En);
        assert!(all.contains("](https://github.com/efureev/rust-ferma/blob/v0.1.24/docs/settings.md#links-and-paths)"));
        assert!(all.split("](").skip(1).all(|l| l.starts_with("https://")), "every link opens");
        let two = "[a](README.md) and [b](https://b.c/d) and [e](#f)";
        let want = format!("[a]({FILES}/v1.2.3/README.md) and [b](https://b.c/d) and [e](#f)");
        assert_eq!(with_addresses(two, (1, 2, 3)), want);
    }

    #[test]
    fn a_file_of_another_kind_gives_nothing() {
        for file in ["", "<html>404</html>", "## [Unreleased]\n\n- soon\n", "## Notes\n- x"] {
            assert_eq!(between(file, "0.1.0", "9.9.9", Lang::En), "");
        }
        let odd = "## [1.0.0]\n- a\n## 0.9.0 — someday\n- b\n## [0.8.0] - 2026-13-01\n- c\n";
        let want = "## **Ferma 1.0.0**\n- a\n## **Ferma 0.9.0 — someday**\n";
        assert!(!between(odd, "0.1.0", "9.9.9", Lang::En).starts_with(want), "a heading of another kind is no version");
        assert_eq!(versions(&between(odd, "0.1.0", "9.9.9", Lang::En)), ["1.0.0", "0.8.0"]);
        assert!(between(odd, "0.1.0", "9.9.9", Lang::En).contains("**Ferma 0.8.0** 2026-13-01"));
    }
}
