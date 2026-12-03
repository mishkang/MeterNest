use crate::core::CoreHandle;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_foundation::NSString;
use std::sync::Mutex;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {
    static UNNotificationDefaultActionIdentifier: &'static NSString;
}

const FEED_REQUEST_PREFIX: &str = "codex-feed-";
const AUTHORIZATION_OPTIONS: usize = (1 << 0) | (1 << 1) | (1 << 2);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "MeterNestNotificationDelegate"]
    #[ivars = CoreHandle]
    struct NotificationDelegate;

    impl NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &AnyObject, _notification: &AnyObject, completion: &block2::Block<dyn Fn(usize)>) {
            // Banner and Notification Center list, including while settings is open.
            completion.call(((1 << 3) | (1 << 4),));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &AnyObject, response: &AnyObject, completion: &block2::Block<dyn Fn()>) {
            unsafe {
                let action: Retained<NSString> = msg_send![response, actionIdentifier];
                if action.isEqualToString(UNNotificationDefaultActionIdentifier) {
                    let notification: Retained<AnyObject> = msg_send![response, notification];
                    let request: Retained<AnyObject> = msg_send![&*notification, request];
                    let id: Retained<NSString> = msg_send![&*request, identifier];
                    if id.to_string().starts_with(FEED_REQUEST_PREFIX) {
                        self.ivars().post_job(Box::new(crate::monitor::open_feed_from_notification));
                    }
                }
            }
            completion.call(());
        }
    }
);

thread_local! {
    static DELEGATE: std::cell::OnceCell<Retained<NotificationDelegate>> = const { std::cell::OnceCell::new() };
}

pub fn show(app: &crate::desktop::AppHandle, title: &str, message: String) {
    submit(app, "", vec![(title.to_owned(), message)]);
}

pub fn install(core: CoreHandle) {
    DELEGATE.with(|slot| unsafe {
        let delegate = slot.get_or_init(|| {
            let allocated = NotificationDelegate::alloc().set_ivars(core);
            msg_send![super(allocated), init]
        });
        let _: () = msg_send![&*notification_center(), setDelegate: &**delegate];
    });
}

pub fn request_authorization(
    app: &crate::desktop::AppHandle, respond: impl FnOnce(bool) + Send + 'static,
) -> crate::desktop::Result<()> {
    app.run_on_main_thread(move || unsafe {
        let respond = Mutex::new(Some(respond));
        let callback = block2::RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
            if !error.is_null() {
                eprintln!("MeterNest: macOS could not authorize notifications");
            }
            if let Some(respond) = respond.lock().unwrap().take() {
                respond(granted.as_bool());
            }
        });
        let block: &block2::Block<dyn Fn(Bool, *mut AnyObject)> = &*callback;
        let _: () = msg_send![&*notification_center(),
            requestAuthorizationWithOptions: AUTHORIZATION_OPTIONS, completionHandler: block];
    })
}

pub fn show_feed(app: &crate::desktop::AppHandle, messages: Vec<(String, String)>) {
    submit(app, FEED_REQUEST_PREFIX, messages);
}

fn notification_center() -> Retained<AnyObject> {
    unsafe { msg_send![AnyClass::get(c"UNUserNotificationCenter").unwrap(), currentNotificationCenter] }
}

fn submit(app: &crate::desktop::AppHandle, prefix: &'static str, messages: Vec<(String, String)>) {
    let _ = app.run_on_main_thread(move || {
        unsafe {
            let center = notification_center();
            let completion = block2::RcBlock::new(|error: *mut AnyObject| {
                if !error.is_null() {
                    let reason: Retained<NSString> = msg_send![error, localizedDescription];
                    eprintln!("MeterNest: macOS rejected the notification: {reason}");
                }
            });
            let block: &block2::Block<dyn Fn(*mut AnyObject)> = &*completion;
            for (title, message) in messages {
                let content: Retained<AnyObject> = msg_send![AnyClass::get(c"UNMutableNotificationContent").unwrap(), new];
                let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&title)];
                let _: () = msg_send![&*content, setBody: &*NSString::from_str(&message)];
                let uuid: Retained<AnyObject> = msg_send![AnyClass::get(c"NSUUID").unwrap(), UUID];
                let suffix: Retained<NSString> = msg_send![&*uuid, UUIDString];
                let id = NSString::from_str(&format!("{prefix}{suffix}"));
                let request: Retained<AnyObject> = msg_send![AnyClass::get(c"UNNotificationRequest").unwrap(),
                    requestWithIdentifier: &*id, content: &*content, trigger: std::ptr::null::<AnyObject>()];
                let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: block];
            }
        }
    });
}
