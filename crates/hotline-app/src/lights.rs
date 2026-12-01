//! The window's title, and on macOS where AppKit puts the traffic lights.
//!
//! The window is Overlay, so the lights sit on the page's own title strip
//! (ui/src/index.css, `.titlebar`, 40 px high, with an 80 px gutter on the
//! left for them), and they belong on its centre line. The desk used to move
//! them there by hand after AppKit had laid out its title bar, on show,
//! title change, resize, focus, scale and theme. Those moves always came a
//! frame late: tao hands its window events over at the end of the run loop's
//! turn, after AppKit has put the buttons back at its own default and the
//! frame has been drawn, so the lights flickered and jumped.
//!
//! Now AppKit places them itself. Each desk window gets an empty toolbar in
//! the compact unified style. With a full-size content view and a
//! transparent, untitled title bar, that makes the title bar 40 points high
//! and AppKit centres the lights in it, 12 points in, and keeps them there
//! through every layout it does, in the same frame. The empty toolbar is
//! only there for its height: it takes no clicks, so presses and drags in
//! the strip reach the page under it as before. In full screen AppKit shows
//! a window's toolbar as an opaque bar of its own, so it is hidden while
//! the window is in full screen.
//!
//! The approach follows zgx's inset title bar (crates/zgx-desktop/src/
//! window_chrome.rs), Copyright (c) 2026 zgx contributors, used under the
//! MIT License; the code here is Hotline's own.

#[cfg(target_os = "macos")]
use objc2::runtime::{AnyClass, AnyObject, Imp, NSObjectProtocol, Sel};
#[cfg(target_os = "macos")]
use objc2::{MainThreadMarker, MainThreadOnly, msg_send, sel};
#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSTitlebarSeparatorStyle, NSToolbar, NSWindow, NSWindowStyleMask, NSWindowToolbarStyle,
};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSPoint, NSString, ns_string};

/// Names the window. On macOS AppKit keeps the lights where they belong
/// through a title change, so nothing else is needed.
#[tauri::command]
pub fn window_title(window: tauri::WebviewWindow, title: String) {
    let _ = window.set_title(&title);
}

/// The desk's toolbar's identifier, by which the pass-through and the full
/// screen watch know it from any other toolbar in the process.
#[cfg(target_os = "macos")]
fn toolbar_id() -> &'static NSString {
    ns_string!("hotline.titlebar.lights")
}

/// Gives a desk window its empty compact toolbar, on the main thread. If
/// that cannot be done the window is left as AppKit made it, with one line
/// in the log.
#[cfg(target_os = "macos")]
pub fn inset(window: &tauri::WebviewWindow) {
    let target = window.clone();
    let queued = window.run_on_main_thread(move || {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let Ok(pointer) = target.ns_window() else {
            eprintln!("[window] the traffic lights are left where AppKit put them: no NSWindow");
            return;
        };
        // SAFETY: `ns_window` hands the window's live NSWindow, looked up
        // here on the main thread just now, or null; it is only borrowed
        // for this call.
        let Some(ns_window) = (unsafe { pointer.cast::<NSWindow>().as_ref() }) else {
            eprintln!("[window] the traffic lights are left where AppKit put them: no NSWindow");
            return;
        };
        if let Err(reason) = inset_on_main(ns_window, main) {
            eprintln!("[window] the traffic lights are left where AppKit put them: {reason}");
        }
    });
    if let Err(error) = queued {
        eprintln!("[window] the traffic lights are left where AppKit put them: {error}");
    }
}

#[cfg(target_os = "macos")]
fn inset_on_main(window: &NSWindow, main: MainThreadMarker) -> Result<(), &'static str> {
    if window.toolbar().is_some() {
        return Err("the window already has a toolbar");
    }
    // Without the pass-through the toolbar would sit over the page's strip
    // and keep its clicks, so no pass-through, no toolbar.
    pass_through()?;
    watch_full_screen();
    let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(main), toolbar_id());
    if toolbar.respondsToSelector(sel!(setShowsBaselineSeparator:)) {
        // SAFETY: NSToolbar's BOOL setter, sent only where it exists; the
        // typed binding is marked deprecated, the separator below is the
        // current way and this covers older systems.
        let () = unsafe { msg_send![&*toolbar, setShowsBaselineSeparator: false] };
    }
    window.setToolbar(Some(&toolbar));
    window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
    window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        toolbar.setVisible(false);
    }
    Ok(())
}

/// `hitTest:`'s C signature.
#[cfg(target_os = "macos")]
type HitTest = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, NSPoint) -> *mut AnyObject;

/// NSToolbarView's own `hitTest:`, which every other toolbar keeps.
#[cfg(target_os = "macos")]
static ORIGINAL_HIT_TEST: std::sync::OnceLock<HitTest> = std::sync::OnceLock::new();

/// Whether the pass-through went in, decided once per process.
#[cfg(target_os = "macos")]
static PASS_THROUGH: std::sync::OnceLock<Result<(), &'static str>> = std::sync::OnceLock::new();

/// Makes the desk's toolbar transparent to the mouse. AppKit has no public
/// switch for it, so NSToolbarView's `hitTest:` is replaced, once per
/// process, by one that answers nil inside a desk window's toolbar and
/// calls the original everywhere else. Nil is what a view answers for a
/// point it does not take, so AppKit goes on to what is under it: the page.
/// The lights are the title bar view's own buttons, not the toolbar's, and
/// stay clickable.
#[cfg(target_os = "macos")]
fn pass_through() -> Result<(), &'static str> {
    *PASS_THROUGH.get_or_init(|| {
        let class = AnyClass::get(c"NSToolbarView").ok_or("AppKit has no NSToolbarView")?;
        let original = class
            .instance_method(sel!(hitTest:))
            .ok_or("NSToolbarView has no hitTest:")?
            .implementation();
        // SAFETY: the method found is `hitTest:` on an NSView subclass,
        // whose C signature is `HitTest`: the transmute only names the
        // function pointer's real type.
        let original: HitTest = unsafe { std::mem::transmute::<Imp, HitTest>(original) };
        ORIGINAL_HIT_TEST
            .set(original)
            .map_err(|_| "the pass-through was half installed")?;
        // SAFETY: `hit_test` has `hitTest:`'s C signature (self, _cmd, an
        // NSPoint by value, returning an object), as the type encoding
        // says; the runtime calls an `Imp` through that signature, so the
        // transmute only erases the function pointer's type.
        // `class_replaceMethod` is thread-safe, replaces the method on
        // NSToolbarView alone (adding it there if it was inherited, so
        // NSView itself is never touched), and keeps nothing of ours but
        // the function. The original was stored above, before any call can
        // reach `hit_test`.
        unsafe {
            let replacement: Imp = std::mem::transmute::<HitTest, Imp>(hit_test);
            objc2::ffi::class_replaceMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(hitTest:),
                replacement,
                c"@@:{CGPoint=dd}".as_ptr(),
            );
        }
        Ok(())
    })
}

/// NSToolbarView's `hitTest:` once the pass-through is in.
#[cfg(target_os = "macos")]
unsafe extern "C-unwind" fn hit_test(
    this: *mut AnyObject,
    cmd: Sel,
    point: NSPoint,
) -> *mut AnyObject {
    // SAFETY: AppKit calls this on the main thread with `this` a live
    // NSToolbarView; `-window` answers its NSWindow or nil.
    let window: *mut NSWindow = unsafe { msg_send![this, window] };
    // SAFETY: a window AppKit just answered is live for this call.
    let ours = unsafe { window.as_ref() }
        .and_then(NSWindow::toolbar)
        .is_some_and(|toolbar| toolbar.identifier().isEqualToString(toolbar_id()));
    if ours {
        return std::ptr::null_mut();
    }
    match ORIGINAL_HIT_TEST.get() {
        // SAFETY: the original `hitTest:`, called with the arguments AppKit
        // gave this one.
        Some(original) => unsafe { original(this, cmd, point) },
        None => std::ptr::null_mut(),
    }
}

/// Hides the desk's toolbar as a window goes into full screen and shows it
/// again once the window is out. The observers are the app's, not a
/// window's: they are added once, for every window's notifications, act
/// only on a window whose toolbar is the desk's, and hold no window, so
/// there is nothing to remove when a chat window closes.
#[cfg(target_os = "macos")]
fn watch_full_screen() {
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSWindowDidExitFullScreenNotification, NSWindowWillEnterFullScreenNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    thread_local! {
        /// The observers, held for the app's life.
        static OBSERVERS: std::cell::RefCell<Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    if OBSERVERS.with_borrow(|observers| !observers.is_empty()) {
        return;
    }
    // SAFETY: AppKit's own notification name, a constant static.
    let will_enter = unsafe { NSWindowWillEnterFullScreenNotification };
    // SAFETY: as above.
    let did_exit = unsafe { NSWindowDidExitFullScreenNotification };
    let center = NSNotificationCenter::defaultCenter();
    for (name, visible) in [(will_enter, false), (did_exit, true)] {
        let block = block2::RcBlock::new(move |note: std::ptr::NonNull<NSNotification>| {
            // SAFETY: AppKit passes a valid notification for the block's
            // duration.
            let note = unsafe { note.as_ref() };
            let Some(window) = note
                .object()
                .and_then(|object| object.downcast::<NSWindow>().ok())
            else {
                return;
            };
            if let Some(toolbar) = window.toolbar()
                && toolbar.identifier().isEqualToString(toolbar_id())
            {
                toolbar.setVisible(visible);
            }
        });
        // SAFETY: with no queue the block runs where AppKit posts a
        // window's notification, the main thread; the name is AppKit's and
        // no object filter is given.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        OBSERVERS.with_borrow_mut(|observers| observers.push(observer));
    }
}
