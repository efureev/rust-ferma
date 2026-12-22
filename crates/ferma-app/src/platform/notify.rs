//! macOS notifications (FR-AG-5) and the Dock badge (FR-AG-6).
//!
//! Notifications need an app bundle with an identifier; started as a bare
//! binary (development) Ferma only logs them.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSBundle, NSObject, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNTextInputNotificationAction,
    UNTextInputNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::app;
use crate::state::Offer;

fn bundled() -> bool {
    static BUNDLED: OnceLock<bool> = OnceLock::new();
    *BUNDLED.get_or_init(|| NSBundle::mainBundle().bundleIdentifier().is_some())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[name = "FermaNotificationDelegate"]
    pub struct NotificationDelegate;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for NotificationDelegate {}

    // SAFETY: both methods have the selectors and argument types of the
    // UNUserNotificationCenterDelegate protocol and call each completion handler once.
    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            // The app decides when to notify; show it even when Ferma is in front.
            handler.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            let text = response.downcast_ref::<UNTextInputNotificationResponse>().map(|r| r.userText().to_string());
            respond(&id, &response.actionIdentifier().to_string(), &text.unwrap_or_default());
            handler.call(());
        }
    }
);

impl NotificationDelegate {
    fn new() -> Retained<NotificationDelegate> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// The buttons of a notification: what macOS gives back for one, and its title.
const REPLY: (&str, &str) = ("reply", "Reply");
const DECLINE: (&str, &str) = ("decline", "Decline");
const OPEN: (&str, &str) = ("open", "Open Tab");

/// FR-AG-14: the category of an offer, as macOS knows it, and its buttons.
fn category(offer: Offer) -> (&'static str, &'static [(&'static str, &'static str)]) {
    match offer {
        Offer::Open => ("open", &[OPEN]),
        Offer::Reply => ("reply", &[REPLY, OPEN]),
        Offer::Decline => ("decline", &[DECLINE, OPEN]),
    }
}

fn categories() -> Retained<NSSet<UNNotificationCategory>> {
    let s = NSString::from_str;
    let with_text =
        UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder;
    // An agent is not answered from the screen of a locked Mac.
    let unlocked = UNNotificationActionOptions::AuthenticationRequired;
    let action = |&(id, title): &(&str, &str)| {
        let (name, title) = (s(id), s(title));
        if id == REPLY.0 {
            return with_text(&name, &title, unlocked, &s("Send"), &s("To the agent")).into_super();
        }
        let options = if id == OPEN.0 { UNNotificationActionOptions::Foreground } else { unlocked };
        UNNotificationAction::actionWithIdentifier_title_options(&name, &title, options)
    };
    let all = [Offer::Open, Offer::Reply, Offer::Decline].map(|offer| {
        let (name, buttons) = category(offer);
        let actions: Vec<_> = buttons.iter().map(action).collect();
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &s(name),
            &NSArray::from_retained_slice(&actions),
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        )
    });
    NSSet::from_retained_slice(&all)
}

/// A press on a notification. Reply and Decline answer the agent (FR-AG-14); a click, Open Tab and
/// a Reply with nothing in it open the tab (FR-AG-5).
fn respond(id: &str, button: &str, text: &str) {
    let Some(About { session, wait, run }) = told_by(id) else { return };
    let run = run.to_string();
    let answer = match button {
        b if b == REPLY.0 && !text.trim().is_empty() => Some(Some(text.to_string())),
        b if b == DECLINE.0 => Some(None),
        _ => None,
    };
    dispatch2::DispatchQueue::main().exec_async(move || match answer {
        Some(reply) => app::answer_told(session, run, wait, reply),
        None => app::focus_told(session, &run),
    });
}

/// Asks for permission once and installs the delegate.
pub fn setup() {
    if !bundled() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    static DELEGATE: OnceLock<usize> = OnceLock::new();
    DELEGATE.get_or_init(|| {
        let d = NotificationDelegate::new();
        center.setDelegate(Some(ProtocolObject::from_ref(&*d)));
        // The center keeps a weak reference: keep the delegate for the app's life.
        Retained::into_raw(d) as usize
    });
    center.setNotificationCategories(&categories());
    let done = block2::RcBlock::new(|_granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {});
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
}

/// For the AppKit tests: how many notifications went out.
#[cfg(feature = "appkit-tests")]
pub static POSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// For the AppKit tests, which have no app bundle: what went out, with the buttons it had.
#[cfg(feature = "appkit-tests")]
#[derive(Clone, Debug)]
pub struct Posted {
    pub id: String,
    pub body: String,
    pub buttons: Vec<&'static str>,
}

#[cfg(feature = "appkit-tests")]
pub static POSTED: std::sync::Mutex<Vec<Posted>> = std::sync::Mutex::new(Vec::new());

/// For the AppKit tests: the button with this title was pressed, with the text of a reply.
#[cfg(feature = "appkit-tests")]
pub fn press(id: &str, title: &str, text: &str) {
    let button = [REPLY, DECLINE, OPEN].into_iter().find(|b| b.1 == title).expect("no such button");
    respond(id, button.0, text);
}

/// What a notification tells of: its session, what the agent waits for there (FR-AG-14; 0 for
/// nothing), and the run of fermad the session is of: a notification stays in Notification Center
/// after Ferma quits, and the next fermad counts its sessions from 1 again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About<'a> {
    pub session: u32,
    pub wait: u64,
    pub run: &'a str,
}

/// The identifier of a notification: what it tells of, and when.
fn identifier(a: &About<'_>, stamp: u128) -> String {
    format!("session-{}-{stamp}.{}-{}", a.session, a.wait, a.run)
}

/// What the notification of that identifier tells of; one from before 0.1.36 waits for nothing, and
/// one from before 0.1.34 has no run ("").
fn told_by(id: &str) -> Option<About<'_>> {
    let mut parts = id.strip_prefix("session-")?.splitn(3, '-');
    let session = parts.next()?.parse().ok()?;
    let wait = parts.next().and_then(|p| p.split_once('.')).and_then(|p| p.1.parse().ok()).unwrap_or(0);
    Some(About { session, wait, run: parts.next().unwrap_or_default() })
}

pub fn post(about: &About<'_>, offer: Offer, title: &str, body: &str) {
    #[cfg(feature = "appkit-tests")]
    POSTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let id = identifier(about, stamp);
    #[cfg(feature = "appkit-tests")]
    POSTED.lock().unwrap().push(Posted {
        id: id.clone(),
        body: body.into(),
        buttons: category(offer).1.iter().map(|b| b.1).collect(),
    });
    if !bundled() {
        eprintln!("ferma: notification (no app bundle): {title}: {body}");
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setThreadIdentifier(&NSString::from_str(&format!("session-{}", about.session)));
    content.setCategoryIdentifier(&NSString::from_str(category(offer).0));
    let request =
        UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
}

/// Number of sessions waiting for input on the Dock icon (FR-AG-6).
pub fn set_badge(mtm: MainThreadMarker, waiting: usize) {
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    let label = (waiting > 0).then(|| NSString::from_str(&waiting.to_string()));
    tile.setBadgeLabel(label.as_deref());
}

#[cfg(test)]
mod tests {
    use super::{About, REPLY, categories};
    use objc2_user_notifications::{UNNotificationActionOptions as Options, UNTextInputNotificationAction};

    #[test]
    fn the_buttons_are_as_macos_is_told() {
        // FR-AG-14: the tests of the window have no app bundle and press none of these: the words,
        // the field of Reply, and that nobody answers an agent from a locked screen.
        let mut told: Vec<_> = categories()
            .iter()
            .map(|c| {
                let actions = c.actions().into_iter().map(|a| {
                    let field = a.downcast_ref::<UNTextInputNotificationAction>().is_some();
                    assert_eq!(field, a.identifier().to_string() == REPLY.0);
                    (a.title().to_string(), a.options())
                });
                (c.identifier().to_string(), actions.collect::<Vec<_>>())
            })
            .collect();
        told.sort_by(|a, b| a.0.cmp(&b.0));
        let (open, unlocked) = (("Open Tab".to_string(), Options::Foreground), Options::AuthenticationRequired);
        let want = [
            ("decline".to_string(), vec![("Decline".to_string(), unlocked), open.clone()]),
            ("open".to_string(), vec![open.clone()]),
            ("reply".to_string(), vec![("Reply".to_string(), unlocked), open]),
        ];
        assert_eq!(told, want);
    }

    #[test]
    fn a_notification_names_its_session_and_run() {
        // FR-AG-5, review: a click on yesterday's opened today's tab of the same number.
        // FR-AG-14: and what it can answer.
        let about = About { session: 3, wait: 1_797_881_640_007, run: "66328ced6e2ca-16052" };
        let id = super::identifier(&about, 1_797_881_649_123);
        assert_eq!(super::told_by(&id), Some(about));
        // Those of older versions, still in Notification Center, answer nothing.
        let old = super::told_by("session-3-1797881649123-66328ced6e2ca-16052");
        assert_eq!(old, Some(About { wait: 0, ..about }));
        assert_eq!(super::told_by("session-3-1797881649123"), Some(About { session: 3, wait: 0, run: "" }));
        assert_eq!(super::told_by("update"), None);
    }
}
