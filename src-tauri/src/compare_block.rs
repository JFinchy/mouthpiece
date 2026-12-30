//! While a comparison runs, keeps Superwhisper and Wispr Flow from pasting:
//! an event tap drops the keys those two apps send (⌘V, typed text, an
//! automatic Return), so only Mouthpiece's result lands. Their results are
//! still read from their own history. Keys you press yourself are never
//! touched. Needs Accessibility, like pasting does.

use std::sync::{Arc, Mutex, OnceLock};

/// Everything running from these folders counts, helpers included: Flow
/// types through helper programs inside its bundle.
const BLOCKED_BUNDLES: [&str; 2] = [
    "/Applications/superwhisper.app/",
    "/Applications/Wispr Flow.app/",
];

fn is_blocked_path(path: &str) -> bool {
    BLOCKED_BUNDLES
        .iter()
        .any(|bundle| path.starts_with(bundle))
}

/// One on/off switch shared by overlapping runs: on while anyone holds it.
struct Switch {
    holds: Mutex<usize>,
    set: Box<dyn Fn(bool) + Send + Sync>,
}

/// Keeps the block on until dropped.
pub struct Hold(Arc<Switch>);

impl Switch {
    fn new(set: impl Fn(bool) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            holds: Mutex::new(0),
            set: Box::new(set),
        })
    }

    fn hold(self: &Arc<Self>) -> Hold {
        let mut holds = self.holds.lock().unwrap_or_else(|e| e.into_inner());
        *holds += 1;
        if *holds == 1 {
            (self.set)(true);
        }
        Hold(self.clone())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut holds = self.0.holds.lock().unwrap_or_else(|e| e.into_inner());
        *holds = holds.saturating_sub(1);
        if *holds == 0 {
            (self.0.set)(false);
        }
    }
}

/// Starts blocking. `None` if macOS wouldn't give us the event tap.
pub fn hold() -> Option<Hold> {
    static SWITCH: OnceLock<Arc<Switch>> = OnceLock::new();
    if let Some(switch) = SWITCH.get() {
        return Some(switch.hold());
    }
    // A failure isn't remembered, so granting Accessibility later works
    // without a restart.
    let tap = tap::install(from_blocked_app)?;
    Some(
        SWITCH
            .get_or_init(|| Switch::new(move |on| tap.set_enabled(on)))
            .hold(),
    )
}

#[cfg(target_os = "macos")]
fn from_blocked_app(pid: i32) -> bool {
    extern "C" {
        fn proc_pidpath(pid: i32, buffer: *mut u8, size: u32) -> i32;
    }
    let mut buffer = [0u8; 4096];
    let length = unsafe { proc_pidpath(pid, buffer.as_mut_ptr(), buffer.len() as u32) };
    let Ok(length @ 1..) = usize::try_from(length) else {
        return false;
    };
    let path = String::from_utf8_lossy(&buffer[..length.min(buffer.len())]);
    let blocked = is_blocked_path(&path);
    if blocked {
        crate::applog!("compare: stopped a keystroke from {path}");
    }
    blocked
}

#[cfg(not(target_os = "macos"))]
fn from_blocked_app(_: i32) -> bool {
    false
}

#[cfg(target_os = "macos")]
mod tap {
    use core_foundation::base::TCFType;
    use core_foundation::mach_port::CFMachPortRef;
    use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
    use core_graphics::event::{
        CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
        CallbackResult, EventField,
    };
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use std::sync::{mpsc, Arc};

    extern "C" {
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    }

    /// A tap that drops key presses from processes `drop_from` picks, while
    /// enabled. It starts disabled.
    pub struct Tap {
        port: Arc<AtomicPtr<std::ffi::c_void>>,
        on: Arc<AtomicBool>,
    }

    impl Tap {
        pub fn set_enabled(&self, on: bool) {
            self.on.store(on, Ordering::SeqCst);
            enable(&self.port, on);
        }
    }

    fn enable(port: &AtomicPtr<std::ffi::c_void>, on: bool) {
        let port = port.load(Ordering::SeqCst);
        if !port.is_null() {
            // The tap lives as long as its thread, which never ends.
            unsafe { CGEventTapEnable(port as CFMachPortRef, on) };
        }
    }

    pub fn install(drop_from: fn(i32) -> bool) -> Option<Tap> {
        let port = Arc::new(AtomicPtr::new(std::ptr::null_mut()));
        let on = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (thread_port, thread_on) = (port.clone(), on.clone());
        std::thread::spawn(move || {
            let (port, on) = (thread_port.clone(), thread_on.clone());
            let tap = CGEventTap::new(
                CGEventTapLocation::Session,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                vec![CGEventType::KeyDown],
                move |_proxy, event_type, event| {
                    if matches!(
                        event_type,
                        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
                    ) {
                        if on.load(Ordering::SeqCst) {
                            enable(&port, true);
                        }
                        return CallbackResult::Keep;
                    }
                    // Real key presses have no source process.
                    let pid =
                        event.get_integer_value_field(EventField::EVENT_SOURCE_UNIX_PROCESS_ID);
                    match i32::try_from(pid) {
                        Ok(pid) if pid > 0 && on.load(Ordering::SeqCst) && drop_from(pid) => {
                            CallbackResult::Drop
                        }
                        _ => CallbackResult::Keep,
                    }
                },
            );
            let Ok(tap) = tap else {
                let _ = ready_tx.send(false);
                return;
            };
            let Ok(source) = tap.mach_port().create_runloop_source(0) else {
                let _ = ready_tx.send(false);
                return;
            };
            CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
            thread_port.store(
                tap.mach_port().as_concrete_TypeRef() as *mut _,
                Ordering::SeqCst,
            );
            // Taps start enabled.
            enable(&thread_port, false);
            let _ = ready_tx.send(true);
            CFRunLoop::run_current();
        });
        ready_rx.recv().unwrap_or(false).then_some(Tap { port, on })
    }
}

#[cfg(not(target_os = "macos"))]
mod tap {
    pub struct Tap;

    impl Tap {
        pub fn set_enabled(&self, _: bool) {}
    }

    pub fn install(_: fn(i32) -> bool) -> Option<Tap> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_compared_apps_are_blocked() {
        assert!(is_blocked_path(
            "/Applications/superwhisper.app/Contents/MacOS/superwhisper"
        ));
        assert!(is_blocked_path(
            "/Applications/Wispr Flow.app/Contents/Resources/swift-helper-app-dist/Wispr Flow.app/Contents/MacOS/Wispr Flow"
        ));
        assert!(!is_blocked_path(
            "/Applications/Mouthpiece.app/Contents/MacOS/tauri-app"
        ));
        assert!(!is_blocked_path("/Applications/Wispr Flow.app.old/x"));
        assert!(!is_blocked_path(""));
    }

    #[test]
    fn overlapping_runs_keep_the_block_on_until_the_last_one_ends() {
        let changes = Arc::new(Mutex::new(Vec::new()));
        let seen = changes.clone();
        let switch = Switch::new(move |on| seen.lock().unwrap().push(on));
        let first = switch.hold();
        let second = switch.hold();
        drop(first);
        assert_eq!(*changes.lock().unwrap(), [true]);
        drop(second);
        assert_eq!(*changes.lock().unwrap(), [true, false]);
        drop(switch.hold());
        assert_eq!(*changes.lock().unwrap(), [true, false, true, false]);
    }

    /// The mechanism, on a real Mac: a posted key press carries its
    /// sender's process id, and the tap can drop it. F19 does nothing if it
    /// gets through. Needs Accessibility for the terminal running it:
    /// `cargo test --lib drops_a_posted_key -- --ignored`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn drops_a_posted_key() {
        use core_graphics::event::{CGEvent, CGEventTapLocation};
        use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        static DROPPED: AtomicUsize = AtomicUsize::new(0);
        fn ourselves(pid: i32) -> bool {
            let ours = pid == std::process::id() as i32;
            if ours {
                DROPPED.fetch_add(1, Ordering::SeqCst);
            }
            ours
        }
        fn press_f19() {
            let source = CGEventSource::new(CGEventSourceStateID::Private).unwrap();
            for down in [true, false] {
                CGEvent::new_keyboard_event(source.clone(), 80, down)
                    .unwrap()
                    .post(CGEventTapLocation::HID);
            }
            std::thread::sleep(Duration::from_millis(300));
        }

        let tap = tap::install(ourselves).expect("no event tap: grant Accessibility");
        press_f19();
        assert_eq!(DROPPED.load(Ordering::SeqCst), 0, "blocked while disabled");
        tap.set_enabled(true);
        press_f19();
        assert_eq!(DROPPED.load(Ordering::SeqCst), 1);
        tap.set_enabled(false);
        press_f19();
        assert_eq!(DROPPED.load(Ordering::SeqCst), 1);
    }
}
