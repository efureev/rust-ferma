//! Ferma → About Ferma (FR-WIN-5): the standard macOS About panel with the
//! version, the commit it was built from (FermaCommit of the bundle) and the site.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion, NSAboutPanelOptionCredits,
    NSAboutPanelOptionVersion, NSApplication, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSLinkAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSTextAlignment,
};
use objc2_foundation::{NSBundle, NSDictionary, NSMutableAttributedString, NSRange, NSString, NSURL};

/// The project site, from the workspace manifest.
pub const SITE: &str = env!("CARGO_PKG_REPOSITORY");

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// A short description, the site as a link and the license, centred.
fn credits() -> Retained<NSMutableAttributedString> {
    let site = SITE.trim_start_matches("https://");
    let lead = "A terminal for long-running commands\nand AI agents.\n";
    let text = format!("{lead}{site}\nMIT or Apache-2.0");
    let s = NSMutableAttributedString::from_nsstring(&NSString::from_str(&text));
    let all = NSRange::new(0, utf16_len(&text));
    let link = NSRange::new(utf16_len(lead), utf16_len(site));
    let centred = NSMutableParagraphStyle::new();
    centred.setAlignment(NSTextAlignment::Center);
    let font = NSFont::systemFontOfSize(11.0);
    // Label colour follows dark and light appearance; the default black would vanish in dark.
    let color = NSColor::labelColor();
    // SAFETY: the attribute names are AppKit constants and every value has the type its
    // name expects (NSFont, NSColor, NSParagraphStyle, NSURL); the ranges lie within the text.
    unsafe {
        s.addAttribute_value_range(NSFontAttributeName, &font, all);
        s.addAttribute_value_range(NSForegroundColorAttributeName, &color, all);
        s.addAttribute_value_range(NSParagraphStyleAttributeName, &centred, all);
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(SITE)) {
            s.addAttribute_value_range(NSLinkAttributeName, &url, link);
        }
    }
    s
}

pub fn show(mtm: MainThreadMarker) {
    super::app::quick::chosen();
    let app = NSApplication::sharedApplication(mtm);
    let name = NSString::from_str("Ferma");
    let version = NSString::from_str(env!("CARGO_PKG_VERSION"));
    let credits = credits();
    // The commit from the bundle (scripts/bundle.sh); without a bundle, nothing in parentheses.
    let commit = NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&NSString::from_str("FermaCommit"))
        .and_then(|o| o.downcast::<NSString>().ok())
        .unwrap_or_default();
    let values: [&AnyObject; 4] = [name.as_ref(), version.as_ref(), commit.as_ref(), credits.as_ref()];
    // SAFETY: the option keys are AppKit constants; the values have the types the panel
    // expects (strings for the name and version, an attributed string for the credits).
    unsafe {
        let keys = [
            NSAboutPanelOptionApplicationName,
            NSAboutPanelOptionApplicationVersion,
            NSAboutPanelOptionVersion,
            NSAboutPanelOptionCredits,
        ];
        let options = NSDictionary::from_slices(&keys, &values);
        app.orderFrontStandardAboutPanelWithOptions(&options);
    }
    app.activate();
}
