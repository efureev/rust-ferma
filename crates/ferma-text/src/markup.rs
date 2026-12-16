//! The markup of the window for text: headings, lists, bold, code and links, as CHANGELOG.md has
//! them. What is not known is shown as it is written. No HTML, no pictures.

/// What a line of the text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// `#` to `###`; deeper ones are as `###`.
    Heading(u8),
    /// `- ` with the depth of its list, from 0.
    Item(u8),
    Paragraph,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub code: bool,
    /// https only.
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub block: Block,
    pub spans: Vec<Span>,
}

/// How far the end of a mark is looked for, in bytes: a text full of marks with no end stays quick.
const REACH: usize = 2000;

pub fn parse(text: &str) -> Vec<Line> {
    let mut out: Vec<(Block, String)> = Vec::new();
    // A line goes on with the one before it until an empty one.
    let mut open = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            open = false;
            continue;
        }
        let marks = line.bytes().take_while(|&b| b == b'#').count();
        if marks > 0 && line[marks..].starts_with(' ') {
            out.push((Block::Heading(marks.min(3) as u8), line[marks..].trim().into()));
            open = false;
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            let depth = raw.bytes().take_while(|&b| b == b' ').count() / 2;
            out.push((Block::Item(depth.min(3) as u8), item.trim().into()));
            open = true;
        } else if let Some((_, last)) = out.last_mut().filter(|_| open) {
            last.push(' ');
            last.push_str(line);
        } else {
            out.push((Block::Paragraph, line.into()));
            open = true;
        }
    }
    out.into_iter().map(|(block, text)| Line { block, spans: spans(&text) }).collect()
}

/// The end of a mark opened at `from`: where `close` is, not too far and not at once.
fn end(s: &str, from: usize, close: &str) -> Option<usize> {
    let mut to = (from + REACH).min(s.len());
    while !s.is_char_boundary(to) {
        to -= 1;
    }
    s[from..to].find(close).filter(|&n| n > 0).map(|n| from + n)
}

fn spans(s: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut put = |text: &str, bold: bool, code: bool, link: Option<&str>| {
        if let Some(last) = out.last_mut().filter(|l| l.bold == bold && l.code == code && l.link.as_deref() == link) {
            last.text.push_str(text);
        } else if !text.is_empty() {
            out.push(Span { text: text.into(), bold, code, link: link.map(str::to_string) });
        }
    };
    let (mut at, mut plain, mut bold) = (0, 0, false);
    while at < s.len() {
        let rest = &s[at..];
        // Where the mark ends, and what it shows.
        let (next, span) = if rest.starts_with("**") && (bold || end(s, at + 2, "**").is_some()) {
            put(&s[plain..at], bold, false, None);
            bold = !bold;
            (at + 2, None)
        } else if rest.starts_with('`') {
            let Some(e) = end(s, at + 1, "`") else {
                at += 1;
                continue;
            };
            (e + 1, Some((&s[at + 1..e], true, None)))
        } else if rest.starts_with('[') {
            let link = end(s, at + 1, "](").and_then(|m| Some((m, end(s, m + 2, ")")?)));
            let Some((m, e)) = link.filter(|&(m, _)| !s[at + 1..m].contains('[')) else {
                at += 1;
                continue;
            };
            let url = &s[m + 2..e];
            (e + 1, Some((&s[at + 1..m], false, Some(url).filter(|u| crate::is_https(u)))))
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if let Some((text, code, link)) = span {
            put(&s[plain..at], bold, false, None);
            put(text, bold, code, link);
        }
        (at, plain) = (next, next);
    }
    put(&s[plain..], bold, false, None);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spans as one line: *bold*, `code`, <link>.
    fn shown(text: &str) -> Vec<String> {
        let one = |l: &Line| {
            let spans = l.spans.iter().map(|s| {
                let t = if s.code { format!("`{}`", s.text) } else { s.text.clone() };
                let t = s.link.as_ref().map_or(t.clone(), |u| format!("<{t} {u}>"));
                if s.bold { format!("*{t}*") } else { t }
            });
            format!("{:?} {}", l.block, spans.collect::<String>())
        };
        parse(text).iter().map(one).collect()
    }

    #[test]
    fn the_markup_of_a_changelog_is_read() {
        let text = "## **Ferma 0.1.24** December 16\n\n### Added\n\n- **Pinned tabs**: a tab you pin\n  comes back, see `fermactl\n  pin` and [the site](https://a.b/c).\n- Two\n  - inner\n\nA paragraph\nof two lines.\n";
        assert_eq!(
            shown(text),
            [
                "Heading(2) *Ferma 0.1.24* December 16",
                "Heading(3) Added",
                "Item(0) *Pinned tabs*: a tab you pin comes back, see `fermactl pin` and <the site https://a.b/c>.",
                "Item(0) Two",
                "Item(1) inner",
                "Paragraph A paragraph of two lines.",
            ]
        );
    }

    #[test]
    fn marks_without_an_end_stay_as_written() {
        for t in ["a ** b", "2 * 3 * 4", "`open", "[x] done", "[a](b", "a `` b", "#tag", "<b>no</b>", "**"] {
            assert_eq!(shown(t), [format!("Paragraph {t}")], "{t}");
        }
        // Links of other kinds do not open: only what they say is shown.
        assert_eq!(shown("[docs](docs/x.md) [f](file:///etc)"), ["Paragraph docs f"]);
        assert_eq!(shown("**see `a` and [b](https://c.d)**"), ["Paragraph *see **`a`** and **<b https://c.d>*"]);
        assert!(parse("").is_empty() && parse("\n\n  \n").is_empty());
    }

    #[test]
    fn the_largest_text_of_marks_is_quick() {
        // FR-WIN-10: marks with no end, in one line and in many; a quarter of the largest text, as the
        // time grows with its length only.
        let size = crate::MAX_TEXT / 4;
        let start = std::time::Instant::now();
        for mark in ["[", "`", "**", "*", "[a](", "- ", "я"] {
            parse(&mark.repeat(size / mark.len()));
            parse(&format!("{mark}\n").repeat(size / (mark.len() + 1)));
        }
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}
