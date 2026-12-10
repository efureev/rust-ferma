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
            if let Some(session) =
                id.strip_prefix("session-").and_then(|s| s.split('-').next()).and_then(|s| s.parse().ok())
            {
                dispatch2::DispatchQueue::main().exec_async(move || app::focus_anywhere(session));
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

pub fn post(session: u32, title: &str, body: &str) {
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
    let id = NSString::from_str(&format!("session-{session}-{stamp}"));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
}

/// Number of sessions waiting for input on the Dock icon (FR-AG-6).
pub fn set_badge(mtm: MainThreadMarker, waiting: usize) {
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    let label = (waiting > 0).then(|| NSString::from_str(&waiting.to_string()));
    tile.setBadgeLabel(label.as_deref());
}
