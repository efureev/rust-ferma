//! NFR-SEC-3, FR-VT-7: how the window tells that a program wrote to the clipboard (OSC 52).
//! Only the tab in front may write. A copy right after the user's own key, click or paste in
//! that tab is what they asked for (Claude Code copies a selection this way): it is told
//! quietly in the session line. One with no such action may be a planted command: a card names
//! the program and the tab, and goes by itself. The setting `clipboard_notice` picks.

use ferma_config::ClipboardNotice;
use std::time::Duration;

/// A copy this soon after the user's action in the tab counts as theirs.
pub const OWN: Duration = Duration::from_secs(2);
/// How long the quiet word stays in the session line.
pub const QUIET: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tell {
    /// A word in the session line.
    Quiet,
    /// A card that names the program and the tab.
    Card,
    Nothing,
}

/// What to say of a copy `since` the user's last action in the same tab (None: none yet).
pub fn tell(setting: ClipboardNotice, since: Option<Duration>) -> Tell {
    match setting {
        ClipboardNotice::Never => Tell::Nothing,
        ClipboardNotice::Always => Tell::Card,
        ClipboardNotice::Unexpected if since.is_some_and(|d| d <= OWN) => Tell::Quiet,
        ClipboardNotice::Unexpected => Tell::Card,
    }
}

/// How much was copied: lines, or characters for a part of one line.
pub fn amount(text: &str) -> String {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines = body.split('\n').count();
    if lines > 1 {
        return format!("{lines} lines");
    }
    match body.chars().count() {
        1 => "1 character".into(),
        n => format!("{n} characters"),
    }
}

/// Who wrote: the program running in the tab and the tab by its number and name, e.g.
/// "claude in tab 2 (api agent)". The name is left out when it is the program's own.
pub fn who(program: &str, tab_name: &str, number: usize) -> String {
    // Short enough for the card's title (draw::split_message keeps one of up to 60 characters).
    let program = short(program.trim(), 14);
    let name = short(tab_name.trim(), 16);
    let prog = if program.is_empty() { "A program".to_string() } else { program.clone() };
    if name.is_empty() || name == program {
        format!("{prog} in tab {number}")
    } else {
        format!("{prog} in tab {number} ({name})")
    }
}

/// The card: what happened (the title, up to ": ") and what it means.
pub fn card(who: &str, amount: &str, times: u32) -> String {
    if times > 1 {
        format!(
            "{who} copied {times} times: the last time {amount}, now on the clipboard. Paste only if you expected it."
        )
    } else {
        format!("{who} copied {amount}: now on the clipboard. Paste only if you expected it.")
    }
}

/// The quiet word in the session line.
pub fn quiet(amount: &str) -> String {
    format!("Copied {amount}")
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_copy_is_quiet_and_a_copy_out_of_the_blue_gets_a_card() {
        let u = ClipboardNotice::Unexpected;
        assert_eq!(tell(u, Some(Duration::from_millis(300))), Tell::Quiet);
        assert_eq!(tell(u, Some(OWN)), Tell::Quiet);
        assert_eq!(tell(u, Some(OWN + Duration::from_millis(1))), Tell::Card);
        assert_eq!(tell(u, None), Tell::Card);
        assert_eq!(tell(ClipboardNotice::Always, Some(Duration::ZERO)), Tell::Card);
        assert_eq!(tell(ClipboardNotice::Never, None), Tell::Nothing);
    }

    #[test]
    fn the_amount_is_lines_or_characters() {
        assert_eq!(amount("hi"), "2 characters");
        assert_eq!(amount("x"), "1 character");
        assert_eq!(amount("a\nb\nc"), "3 lines");
        assert_eq!(amount("a\nb\n"), "2 lines");
        assert_eq!(amount("one line\n"), "8 characters");
        assert_eq!(amount("ёж"), "2 characters");
    }

    #[test]
    fn the_card_names_the_program_and_the_tab() {
        assert_eq!(who("claude", "api agent", 2), "claude in tab 2 (api agent)");
        assert_eq!(who("vim", "vim", 1), "vim in tab 1");
        assert_eq!(who("", "shell", 3), "A program in tab 3 (shell)");
        assert_eq!(who("", "", 3), "A program in tab 3");
        assert_eq!(who("claude", &"x".repeat(40), 1), format!("claude in tab 1 ({}…)", "x".repeat(15)));
        let c = card("claude in tab 2 (api agent)", "3 lines", 1);
        let (title, text, _) = crate::draw::split_message(&c);
        assert_eq!(title, "claude in tab 2 (api agent) copied 3 lines");
        assert_eq!(text, "now on the clipboard. Paste only if you expected it.");
        let (title, text, _) = crate::draw::split_message(&card("vim in tab 1", "4 characters", 3));
        assert_eq!(title, "vim in tab 1 copied 3 times");
        assert!(text.starts_with("the last time 4 characters"), "{text}");
        // The longest names still make a title of its own.
        let long = who(&"p".repeat(30), &"n".repeat(30), 12);
        let (title, text, _) = crate::draw::split_message(&card(&long, "999 lines", 1));
        assert!(title.chars().count() <= 60 && !text.is_empty(), "{title}");
        assert_eq!(quiet("3 lines"), "Copied 3 lines");
    }
}
