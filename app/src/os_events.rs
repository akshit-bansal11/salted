//! Locks the vault the moment the computer goes to sleep (lid closed
//! included) or the screen locks, on top of the idle lock in `watch`. Each
//! OS reports these its own way; every path ends in `crate::lock_now`.
//!
//! Nothing here panics, and no path holds the state lock while it waits on
//! the OS: `lock_now` takes it only to drop the session. When a source is
//! unavailable it is reported once on stderr and the idle lock still applies.

/// The reasons sent with `vault-locked`. The page has no notice of its own
/// for them and shows its generic "The vault is locked."
const SLEEP: &str = "sleep";
const SCREEN_LOCKED: &str = "screen-locked";

pub use imp::{start, stop};

/// Windows: a hidden top-level window on its own thread, never shown.
///
/// Not a subclass of the Tauri window: tao owns that window's procedure and
/// subclass chain and tears them down on its own schedule at exit, and a
/// subclass would run this code inside tao's message dispatch. Not a
/// message-only window either: those receive no broadcast messages, and
/// `WM_POWERBROADCAST` is one.
#[cfg(windows)]
mod imp {
    use std::{
        ffi::c_void,
        ptr,
        sync::{
            OnceLock,
            atomic::{AtomicPtr, Ordering},
        },
        thread,
    };

    use tauri::AppHandle;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
                WTSUnRegisterSessionNotification,
            },
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW,
            PostQuitMessage, RegisterClassW, WM_CLOSE, WM_DESTROY, WNDCLASSW,
        },
    };

    /// The window procedure has no other way to reach the app.
    static APP: OnceLock<AppHandle> = OnceLock::new();
    static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    pub fn start(app: &AppHandle) {
        if APP.set(app.clone()).is_err() {
            return;
        }
        if let Err(err) = thread::Builder::new()
            .name("os-events".to_owned())
            .spawn(listen)
        {
            eprintln!("Salted: not watching for sleep or screen lock: {err}");
        }
    }

    /// Ends the message loop; the window unregisters itself as it closes.
    pub fn stop() {
        let window = WINDOW.swap(ptr::null_mut(), Ordering::AcqRel);
        if !window.is_null() {
            // SAFETY: posting to a window handle, even a stale one, is
            // always allowed; WM_CLOSE carries no pointers.
            unsafe {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
    }

    fn listen() {
        let class: Vec<u16> = "SaltedOsEvents\0".encode_utf16().collect();
        // SAFETY: null asks for this executable's own module handle.
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..WNDCLASSW::default()
        };
        // SAFETY: `window_class` and the class name outlive the call.
        if unsafe { RegisterClassW(&window_class) } == 0 {
            eprintln!("Salted: not watching for sleep or screen lock: RegisterClassW failed.");
            return;
        }
        // Style 0 and no WS_VISIBLE: a top-level window that never shows.
        // SAFETY: the class was registered above; every pointer is valid or null.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if window.is_null() {
            eprintln!("Salted: not watching for sleep or screen lock: CreateWindowExW failed.");
            return;
        }
        WINDOW.store(window, Ordering::Release);
        // SAFETY: `window` is a live window owned by this thread.
        if unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) } == 0 {
            eprintln!("Salted: screen lock not watched: WTSRegisterSessionNotification failed.");
        }
        let mut message = MSG::default();
        // GetMessageW returns 0 on WM_QUIT and -1 on an error; both end the loop.
        // SAFETY: `message` is a valid MSG to fill.
        while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
            // SAFETY: `message` was just filled by GetMessageW.
            unsafe {
                DispatchMessageW(&message);
            }
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(reason) = super::reason(message, wparam)
            && let Some(app) = APP.get()
        {
            crate::lock_now(app, reason);
        }
        if message == WM_DESTROY {
            // SAFETY: `window` is this thread's window, still alive during
            // WM_DESTROY; unregistering an unregistered window only fails.
            unsafe {
                WTSUnRegisterSessionNotification(window);
                PostQuitMessage(0);
            }
            return 0;
        }
        // SAFETY: the arguments are the ones Windows passed in. This also
        // answers WM_POWERBROADCAST with TRUE and closes on WM_CLOSE.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }
}

/// Which window messages lock: suspend, and this session's screen lock.
#[cfg(windows)]
fn reason(message: u32, wparam: usize) -> Option<&'static str> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PBT_APMSUSPEND, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
    };

    match message {
        WM_POWERBROADCAST if wparam == PBT_APMSUSPEND as usize => Some(SLEEP),
        WM_WTSSESSION_CHANGE if wparam == WTS_SESSION_LOCK as usize => Some(SCREEN_LOCKED),
        _ => None,
    }
}

/// macOS: `NSWorkspaceWillSleepNotification` on the workspace's own center,
/// and the distributed `com.apple.screenIsLocked`. Registered from `setup`,
/// which runs on the main thread, with no queue: the blocks run on the
/// thread that posts, the main thread for both.
#[cfg(target_os = "macos")]
mod imp {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceWillSleepNotification};
    use objc2_foundation::{
        NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSString,
    };
    use tauri::AppHandle;

    pub fn start(app: &AppHandle) {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: a constant AppKit defines for the life of the process.
        let will_sleep = unsafe { NSWorkspaceWillSleepNotification };
        observe(&workspace, will_sleep, app, super::SLEEP);
        let locked = NSString::from_str("com.apple.screenIsLocked");
        let distributed = NSDistributedNotificationCenter::defaultCenter();
        observe(&distributed, &locked, app, super::SCREEN_LOCKED);
    }

    /// Nothing to undo: the observers live as long as the process.
    pub fn stop() {}

    fn observe(
        center: &NSNotificationCenter,
        name: &NSString,
        app: &AppHandle,
        reason: &'static str,
    ) {
        let app = app.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| crate::lock_now(&app, reason));
        // SAFETY: no object filter; a nil queue runs the block on the posting
        // thread; the block captures only an `AppHandle`, which is Send + Sync.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        // The observer stays registered while its token lives: for the
        // app's lifetime, so it is never released.
        std::mem::forget(token);
    }
}

/// Linux: logind on the system bus for sleep (`PrepareForSleep(true)`) and
/// this session's `Lock`, and the screensaver's `ActiveChanged(true)` on the
/// session bus, which GNOME and KDE send when the screen locks. One thread
/// per bus; each blocks only on its own connection.
#[cfg(target_os = "linux")]
mod imp {
    use std::{process, thread, time::Duration};

    use dbus::{Message, Path, blocking::Connection, message::MatchRule};
    use tauri::AppHandle;

    const LOGIN1: &str = "org.freedesktop.login1";
    const CALL_TIMEOUT: Duration = Duration::from_secs(5);
    /// How long `process` waits for a message before looping.
    const WAIT: Duration = Duration::from_secs(60);

    pub fn start(app: &AppHandle) {
        let system = app.clone();
        spawn("system", move || system_bus(&system));
        let session = app.clone();
        spawn("session", move || session_bus(&session));
    }

    /// The threads end with the process.
    pub fn stop() {}

    fn spawn(bus: &'static str, work: impl FnOnce() -> Result<(), dbus::Error> + Send + 'static) {
        let spawned = thread::Builder::new()
            .name(format!("os-events-{bus}"))
            .spawn(move || {
                if let Err(err) = work() {
                    eprintln!("Salted: not watching the D-Bus {bus} bus: {err}");
                }
            });
        if let Err(err) = spawned {
            eprintln!("Salted: not watching for sleep or screen lock: {err}");
        }
    }

    fn system_bus(app: &AppHandle) -> Result<(), dbus::Error> {
        let conn = Connection::new_system()?;
        let on_sleep = app.clone();
        conn.add_match(
            MatchRule::new_signal("org.freedesktop.login1.Manager", "PrepareForSleep")
                .with_sender(LOGIN1),
            move |(starting,): (bool,), _: &Connection, _: &Message| {
                if starting {
                    crate::lock_now(&on_sleep, super::SLEEP);
                }
                true
            },
        )?;
        // Not every process belongs to a login session; sleep is still watched.
        let session: Result<(Path<'static>,), _> = conn
            .with_proxy(LOGIN1, "/org/freedesktop/login1", CALL_TIMEOUT)
            .method_call(
                "org.freedesktop.login1.Manager",
                "GetSessionByPID",
                (process::id(),),
            );
        match session {
            Ok((path,)) => {
                let on_lock = app.clone();
                conn.add_match(
                    MatchRule::new_signal("org.freedesktop.login1.Session", "Lock")
                        .with_sender(LOGIN1)
                        .with_path(path),
                    move |(): (), _: &Connection, _: &Message| {
                        crate::lock_now(&on_lock, super::SCREEN_LOCKED);
                        true
                    },
                )?;
            }
            Err(err) => eprintln!("Salted: not watching logind for screen lock: {err}"),
        }
        loop {
            conn.process(WAIT)?;
        }
    }

    fn session_bus(app: &AppHandle) -> Result<(), dbus::Error> {
        let conn = Connection::new_session()?;
        for interface in ["org.freedesktop.ScreenSaver", "org.gnome.ScreenSaver"] {
            let on_lock = app.clone();
            conn.add_match(
                MatchRule::new_signal(interface, "ActiveChanged"),
                move |(active,): (bool,), _: &Connection, _: &Message| {
                    if active {
                        crate::lock_now(&on_lock, super::SCREEN_LOCKED);
                    }
                    true
                },
            )?;
        }
        loop {
            conn.process(WAIT)?;
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE,
        WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    };

    use super::*;

    #[test]
    fn suspend_and_screen_lock_lock_the_vault() {
        assert_eq!(
            reason(WM_POWERBROADCAST, PBT_APMSUSPEND as usize),
            Some(SLEEP)
        );
        assert_eq!(
            reason(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize),
            Some(SCREEN_LOCKED)
        );
    }

    #[test]
    fn resume_unlock_and_other_messages_do_not() {
        assert_eq!(
            reason(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize),
            None
        );
        assert_eq!(
            reason(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize),
            None
        );
        // Same wparam as a suspend, different message.
        assert_eq!(reason(WM_WTSSESSION_CHANGE, PBT_APMSUSPEND as usize), None);
    }
}
