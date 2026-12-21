//! macOS notifications (FR-AG-5) and the Dock badge (FR-AG-6).
//!
//! Notifications need an app bundle with an identifier; started as a bare
//! binary (development) Ferma only logs them.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSBundle, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::app;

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
            // A click opens the tab of the session (FR-AG-5).
            let id = response.notification().request().identifier().to_string();
            if let Some((session, run)) = told_by(&id) {
                let run = run.to_string();
                dispatch2::DispatchQueue::main().exec_async(move || app::focus_told(session, &run));
            }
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
    let done = block2::RcBlock::new(|_granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {});
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
}

/// For the AppKit tests: how many notifications went out.
#[cfg(feature = "appkit-tests")]
pub static POSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The identifier of a notification: its session, when, and the run of fermad the session is of:
/// a notification stays in Notification Center after Ferma quits, and the next fermad counts its
/// sessions from 1 again.
fn identifier(session: u32, stamp: u128, run: &str) -> String {
    format!("session-{session}-{stamp}-{run}")
}

/// The session and the run of that identifier ("" in one from before 0.1.34).
fn told_by(id: &str) -> Option<(u32, &str)> {
    let mut parts = id.strip_prefix("session-")?.splitn(3, '-');
    let session = parts.next()?.parse().ok()?;
    Some((session, parts.nth(1).unwrap_or_default()))
}

pub fn post(session: u32, run: &str, title: &str, body: &str) {
    #[cfg(feature = "appkit-tests")]
    POSTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if !bundled() {
        eprintln!("ferma: notification (no app bundle): {title}: {body}");
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setThreadIdentifier(&NSString::from_str(&format!("session-{session}")));
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let id = NSString::from_str(&identifier(session, stamp, run));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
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
    #[test]
    fn a_notification_names_its_session_and_run() {
        // FR-AG-5, review: a click on yesterday's opened today's tab of the same number.
        let id = super::identifier(3, 1_797_881_649_123, "66328ced6e2ca-16052");
        assert_eq!(super::told_by(&id), Some((3, "66328ced6e2ca-16052")));
        assert_eq!(super::told_by("session-3-1797881649123"), Some((3, "")));
        assert_eq!(super::told_by("update"), None);
    }
}
