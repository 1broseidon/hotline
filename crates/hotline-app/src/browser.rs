//! Each teammate's own browser on the desk: a web view in a window of its own,
//! hidden while the teammate works in it, that the core drives through
//! [`DeskBrowser`] (`hotline_core::browser`). It is built on macOS (WKWebView),
//! Linux (WebKitGTK) and Windows (WebView2): each answers a script run in a
//! world of the desk's own, out of the page's sight, and draws a snapshot of
//! itself. WebView2 has no content worlds of its own: there the desk's world
//! is an isolated world Chromium makes for it through the DevTools protocol
//! (`browser/native/win.rs`).
//!
//! The tabs, the [`DeskBrowser`] impl, how a load is waited for, a read, an
//! act and the pane's bar commands are one code for all three. Only the
//! calls that need the platform's web view go through a small seam,
//! `platform`: `apple` (`browser/native/apple.rs`) on macOS, `linux`
//! (`browser/native/linux.rs`) on Linux, `win` (`browser/native/win.rs`) on
//! Windows. Each answers a script from its isolated world, steps through
//! history, hides and shows the pane, puts the shield over a watched page,
//! sends input as the person's own, and draws a snapshot; the pointer
//! overlay (`hands`, drawn on macOS and Linux only), certificate trust
//! (`trust`), the first load (`guard`), lent cookies (`cookies`) and what a
//! page may ask of the person's computer (`asks`) have a side for each.
//!
//! What it may load is the core's [`Gate`]: every top-level load, the
//! agent's, the page's own and the person's, is asked first, and a frame
//! inside the page is asked by the frame's rule, so neither reaches a file,
//! the shell or one of the desk's own ports. On macOS the trust delegate
//! tells the two apart, and on Windows WebView2's `NavigationStarting` and
//! `FrameNavigationStarting`; WebKitGTK says not which frame a load is for,
//! so there every load is judged by the frame's rule. A page's popup (a
//! sign-in's, say) opens as a hidden window of its own beside the page, in
//! the same store and with its opener, and the teammate's reads and acts go
//! to it until it closes back to the page; downloads are refused. Closing a
//! teammate's browser ([`DeskBrowser::close`]) takes its windows and all
//! the desk kept for them, and a wipe its web storage. Each teammate's cookies
//! and sign-ins live in a web data store of its own, apart from Hotline's
//! window and every other teammate's: WebKit's store by an id on macOS, a
//! data directory of its own under Hotline's on Linux, and on Windows a
//! WebView2 environment of its own on such a directory. No capability names
//! these windows, so a page in one reaches none of the shell's commands.
//! A page is never given the microphone, the camera or any other permission
//! it asks for, and its file picker opens only while the person has
//! control. A Mac before macOS 14 keeps no desk browser at all: its WebKit
//! has no store by id, so every teammate would share Hotline's window's
//! (`hotline_core::browser::kept_here`).
//! Passkeys are answered on macOS only: WebKitGTK's UI-process API does not
//! tell a script message which frame's origin sent it (only a web-process
//! extension could, and none is built), and the desk takes an origin only
//! from the web view, never from the page (`docs/security.md`). On Windows
//! WebView2's own WebAuthn would reach the person's Windows Hello, so a
//! passkey call there is refused and reaches no authenticator
//! (`browser/native/asks/win.rs`).

use hotline_core::desk::Desk;
use tauri::AppHandle;

/// Installs the browser on this desk, where the system keeps one
/// (`hotline_core::browser::kept_here`): macOS 14 and later, Linux and
/// Windows.
/// Elsewhere nothing is installed and no teammate is offered the tool. The
/// Door's port and, in development, the window's own dev server, are the
/// ports it never opens, with every other port this process listens on and
/// the running computers', which the core's gate asks at each load.
pub(crate) fn install(app: &AppHandle, desk: &Desk, door_port: u16) {
    if !hotline_core::browser::kept_here() {
        return;
    }
    let mut never = vec![door_port];
    if let Some(port) = app
        .config()
        .build
        .dev_url
        .as_ref()
        .filter(|_| tauri::is_dev())
        .and_then(tauri::Url::port_or_known_default)
    {
        never.push(port);
    }
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        use tauri::Manager;
        let native = std::sync::Arc::new(native::Native::new(app.clone(), desk.browser_gate()));
        desk.install_browser(native.clone(), &never);
        app.manage(native);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let _ = (desk, never);
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
type Browsers<'a> = tauri::State<'a, std::sync::Arc<native::Native>>;
type DeskState<'a> = tauri::State<'a, std::sync::Arc<Desk>>;

const NOT_HERE: &str = "This desk keeps no browser: it needs macOS 14 or later, Linux or Windows.";

/// The desk's browsers, where it keeps them.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn browsers(app: &AppHandle) -> Result<Browsers<'_>, String> {
    use tauri::Manager;
    app.try_state().ok_or_else(|| NOT_HERE.to_string())
}

/// Whether the person has control of the teammate's browser now, as the
/// core keeps it: from the pane's Take control until Give it back.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn person_has_it(desk: &Desk, persona_id: &str) -> bool {
    desk.browser_now(persona_id)
        .is_some_and(|view| view.phase == hotline_core::contract::BrowserPhase::Person)
}

/// The PIP's click: the teammate's browser pane, opened over the desk.
#[tauri::command]
pub fn browser_pane_open(app: AppHandle, persona_id: String, name: String) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        browsers(&app)?.open_pane(&persona_id, &name)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (app, persona_id, name);
        Err(NOT_HERE.into())
    }
}

/// What the pane's bar shows: whose browser, the page, and whether the
/// person has it.
#[tauri::command]
pub fn browser_bar_state(
    app: AppHandle,
    desk: DeskState<'_>,
    persona_id: String,
) -> Result<serde_json::Value, String> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        let taken = person_has_it(&desk, &persona_id);
        let mut state = serde_json::to_value(browsers(&app)?.bar_state(&persona_id, taken)?)
            .map_err(|error| error.to_string())?;
        state["title"] = desk
            .browser_now(&persona_id)
            .map(|view| view.title)
            .unwrap_or_default()
            .into();
        Ok(state)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (app, desk, persona_id);
        Err(NOT_HERE.into())
    }
}

/// Take over (`taken`) or Hand back, from the pane's bar.
#[tauri::command]
pub async fn browser_bar_take(
    app: AppHandle,
    desk: DeskState<'_>,
    persona_id: String,
    taken: bool,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        // The shield follows in the core's take (`DeskBrowser::taken`).
        browsers(&app)?;
        desk.take_browser(&persona_id, taken).await
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (app, desk, persona_id, taken);
        Err(NOT_HERE.into())
    }
}

/// Visit anyway, past a certificate the page was refused for: only from the
/// bar, and only while the person has the page.
#[tauri::command]
pub async fn browser_bar_trust(
    app: AppHandle,
    desk: DeskState<'_>,
    persona_id: String,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        if !person_has_it(&desk, &persona_id) {
            return Err("Take control first: only you can visit past a certificate.".into());
        }
        let browsers = browsers(&app)?;
        let visited = browsers.visit_anyway(&persona_id).await;
        desk.browser_person_moved(&persona_id).await;
        visited
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (app, desk, persona_id);
        Err(NOT_HERE.into())
    }
}

/// Back, forward or reload from the bar, or a typed address: only while the
/// person has the page.
#[tauri::command]
pub async fn browser_bar_go(
    app: AppHandle,
    desk: DeskState<'_>,
    persona_id: String,
    step: Option<String>,
    url: Option<String>,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        use hotline_core::browser::Step;
        if !person_has_it(&desk, &persona_id) {
            return Err("Take over first: the teammate is driving.".into());
        }
        let browsers = browsers(&app)?;
        match (step.as_deref(), url) {
            (Some("back"), _) => browsers.person_step(&persona_id, Step::Back),
            (Some("forward"), _) => browsers.person_step(&persona_id, Step::Forward),
            (Some("reload"), _) => browsers.person_step(&persona_id, Step::Reload),
            (_, Some(url)) => {
                let typed = url.trim();
                let url = tauri::Url::parse(typed)
                    .or_else(|_| tauri::Url::parse(&format!("https://{typed}")))
                    .map_err(|_| "That is not a web address.".to_string())?;
                desk.browser_person_opens(&persona_id, &url).await?;
                let went = browsers.person_go(&persona_id, &url).await;
                desk.browser_person_moved(&persona_id).await;
                went
            }
            _ => Err("Nothing to go to.".into()),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (app, desk, persona_id, step, url);
        Err(NOT_HERE.into())
    }
}

#[cfg(target_os = "macos")]
mod passkeys;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod native {
    mod cookies;

    use async_trait::async_trait;
    use hotline_core::browser::{
        Act, Acted, DeskBrowser, Field, Gate, Page, Reading, Showing, Step,
    };
    use hotline_core::contract::BrowserInput;
    use serde::Deserialize;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;
    use tauri::utils::config::BackgroundThrottlingPolicy;
    use tauri::webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent};
    use tauri::webview::{WebviewBuilder, WebviewWindowBuilder};
    use tauri::window::WindowBuilder;
    use tauri::{
        AppHandle, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl, WebviewWindow,
        WindowEvent,
    };
    use tokio::sync::{oneshot, watch};

    mod asks;
    mod edge;
    mod full_page;
    mod guard;
    #[cfg(target_os = "macos")]
    mod hands;
    #[cfg(target_os = "linux")]
    #[path = "linux/hands.rs"]
    mod hands;
    #[cfg(windows)]
    #[path = "win/hands.rs"]
    mod hands;
    mod trust;

    #[cfg(target_os = "macos")]
    mod apple;
    #[cfg(target_os = "linux")]
    mod linux;
    #[cfg(windows)]
    mod win;
    /// The seam: the few calls that need the platform's own web view.
    #[cfg(target_os = "macos")]
    use apple as platform;
    #[cfg(target_os = "linux")]
    use linux as platform;
    #[cfg(windows)]
    use win as platform;
    /// `view.inner()` on Windows, as the others spell their web view.
    #[cfg(windows)]
    use win::Inner;

    const WALK: &str = include_str!("browser/walk.js");
    const READ_TEXT: &str = concat!(
        include_str!("browser/walk.js"),
        include_str!("browser/read_text.js")
    );
    const READ_LINKS: &str = include_str!("browser/read_links.js");
    /// field.js goes in front of act.js: a secret's fill checks its field
    /// again as it types.
    const ACT: &str = concat!(
        include_str!("browser/field.js"),
        include_str!("browser/act.js")
    );
    const LOCATE: &str = include_str!("browser/locate.js");
    /// What a field is, before a secret is typed into it: walk.js goes in
    /// front, and `A` names the ref.
    const FIELD: &str = concat!(
        include_str!("browser/field.js"),
        "const el = refs.get(A.ref);\n",
        "return JSON.stringify(el && el.isConnected ? { field: fieldFacts(el), next: globalThis.__hotlineNext } : { error: `${A.ref} is no longer on the page: read it again with text.` });"
    );
    const SHOWING: &str = include_str!("browser/showing.js");
    /// The person's own input from a seat away from the desk: `A` names it.
    const PERSON: &str = include_str!("browser/person.js");
    /// The visible page's size in CSS pixels.
    const PAGE_SIZE: &str =
        "return JSON.stringify({ width: window.innerWidth, height: window.innerHeight });";
    /// How long after the person's input from away the page is pictured:
    /// long enough to show what a tap or a key did at once, short enough
    /// to drive by. A load it started goes on, and the seat's polls see it.
    const PERSON_SETTLE: Duration = Duration::from_millis(120);
    /// How long after its last move the teammate's pointer fades.
    const HANDS_IDLE: Duration = Duration::from_secs(4);
    /// Whether the last native click or hover reached the page.
    const ARRIVED: &str = "return JSON.stringify(globalThis.__hotlineArrived !== false);";
    /// The click the page's own script makes, when a native one did not
    /// arrive: walk.js goes in front, and `A` names the ref.
    const CLICK: &str = "const el = refs.get(A.ref); if (el) { el.focus?.(); el.click(); } return JSON.stringify(!!el);";
    /// How long after an act a load it started is looked for.
    const ACT_SETTLE: Duration = Duration::from_millis(400);
    const PAGE_INFO: &str =
        "return JSON.stringify({ title: document.title, url: location.href, text: '' });";
    const NO_PAGE: &str = "Your browser has no page open yet: navigate to one first.";

    /// The user agent Safari on this Mac sends: WebKit's own frozen prefix
    /// and Safari's version, read from Safari itself. A bare WKWebView sends
    /// the prefix alone, and sites that look for a browser they know (Gmail)
    /// call that an unsupported one. None when Safari cannot be read, and
    /// then the web view's own goes. On Linux the web view's own goes:
    /// WebKitGTK's standard agent is already Safari's form, on X11 with
    /// WebKitGTK's own version, the one Epiphany sends, and WebKit's own
    /// quirks answer the few sites that want more. On Windows the web view's
    /// own goes too: WebView2 sends Edge's agent, with its Chromium and Edge
    /// versions, which is what it is.
    #[cfg(target_os = "macos")]
    fn safari_user_agent() -> Option<&'static str> {
        static AGENT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        AGENT
            .get_or_init(|| {
                use objc2_foundation::{NSBundle, NSString};
                let safari = NSBundle::bundleWithPath(&NSString::from_str("/Applications/Safari.app"))?;
                let version = safari
                    .objectForInfoDictionaryKey(&NSString::from_str("CFBundleShortVersionString"))?
                    .downcast::<NSString>()
                    .ok()?
                    .to_string();
                Some(format!(
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{version} Safari/605.1.15"
                ))
            })
            .as_deref()
    }
    /// How often, and how far apart, a wiped store's removal is tried: WebKit
    /// refuses while a web view still uses it, and a closed window's go in
    /// the main loop's next turns. WebView2's browser process holds its
    /// files until it has exited, a few seconds after its last web view.
    #[cfg(not(windows))]
    const REMOVE_TRIES: usize = 5;
    #[cfg(windows)]
    const REMOVE_TRIES: usize = 25;
    const REMOVE_WAIT: Duration = Duration::from_millis(400);
    /// What a call is told when the page opened a window, and when it closed.
    const POPUP_OPENED: &str = "The page opened a window of its own (a sign-in, say): your reads and acts are in it now. When it closes, as a sign-in's does once it is done, you are back on the page that opened it; navigating closes it.";
    const POPUP_CLOSED: &str = "That window closed: you are back on the page that opened it.";
    /// How long a load is waited for before the call answers that the page
    /// is still loading.
    const LOAD_WAIT: Duration = Duration::from_secs(20);
    /// How long a move through history is waited for: one served from the
    /// back-forward cache, or within the page, loads nothing.
    const STEP_WAIT: Duration = Duration::from_secs(5);
    /// How often, and how far apart, a read of an empty page looks again.
    const EMPTY_RETRIES: usize = 4;
    const EMPTY_WAIT: Duration = Duration::from_millis(500);
    const SCRIPT_WAIT: Duration = Duration::from_secs(15);
    /// The page's size: a common laptop viewport.
    const WIDTH: f64 = 1280.0;
    const HEIGHT: f64 = 800.0;
    /// Where the person chooses Visit anyway on a desk with a window, as a
    /// refused certificate's warning page (`trust.rs`) and the teammate are
    /// told: the pane's bar, above the page.
    const VISIT_ANYWAY_ON_PAGE: &str = "take control above and choose Visit anyway";
    const VISIT_ANYWAY_FOR_TEAMMATE: &str =
        "they open your browser's pane, take control and choose Visit anyway";
    /// The narrowest the window goes, as its own minimum: a phone-width
    /// page stands centred in it.
    const PANE_MIN_WIDTH: f64 = 480.0;
    /// Hotline's bar above the page in the browser pane.
    const BAR: f64 = 44.0;
    /// The window's own title bar above it: the traffic lights, the title
    /// and the place the person drags the window by, all macOS's. On Linux
    /// the window manager draws the title bar outside the window, and on
    /// Windows the system draws it outside the client area.
    #[cfg(target_os = "macos")]
    const TITLE: f64 = 28.0;
    #[cfg(any(target_os = "linux", windows))]
    const TITLE: f64 = 0.0;

    /// One teammate's browser: its window, the page and the bar in it, who
    /// is driving, and its loads so far.
    struct Tab {
        window: String,
        page: String,
        bar: String,
        /// The teammate's name, for the pane's title.
        name: Mutex<String>,
        loads: watch::Sender<Loads>,
        /// The address the page last finished loading or was read at, kept
        /// here because wry's own `url()` panics on a page that has none
        /// yet, as one whose first load was refused.
        shown: Mutex<String>,
        /// Certificates its loads offered, and the last one refused.
        seen: trust::Seen,
        /// Counts the pointer's moves, so it fades only after the last.
        moves: std::sync::atomic::AtomicU64,
        /// The highest ref number any page of this tab has given, so a new
        /// page's refs go on from it (walk.js's `BASE`).
        refs_next: AtomicU64,
        /// The popup the page opened, by its window's label, while it is
        /// open: the teammate's reads and acts go to it, as a person's eyes go
        /// to the window in front, until it closes back to the page.
        popup: Mutex<Option<String>>,
        /// Counts the popups, so each window has a label of its own.
        popups: AtomicU64,
        /// The address the page itself last finished loading, which `shown`
        /// goes back to when its popup closes.
        page_shown: Mutex<String>,
        /// The pane is open, so a popup shows over it too.
        watched: AtomicBool,
        /// The person has the page: a popup that opens comes unshielded.
        taken: AtomicBool,
        /// The page's size the teammate asked for (`viewport`), in CSS
        /// pixels; `None` while it fills its window.
        viewport: Mutex<Option<(f64, f64)>>,
    }

    /// What the bar above the page shows.
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub(crate) struct BarState {
        name: String,
        url: String,
        title: String,
        taken: bool,
        /// The bar's label for a load refused for its certificate, as
        /// "Certificate expired", which the person may visit anyway.
        untrusted: Option<&'static str>,
        /// The page is on a certificate the person chose to visit anyway.
        excepted: bool,
    }

    #[derive(Clone, Default)]
    struct Loads {
        started: u64,
        finished: u64,
        /// The last load the gate refused, since the call that cleared it.
        blocked: Option<String>,
        /// Why the last load failed to start, said in full, since the call
        /// that cleared it.
        failed: Option<String>,
        /// The page asked for a file picker while the teammate drove, and
        /// was refused, since the call that cleared it (`asks`).
        picker_refused: bool,
    }

    impl Loads {
        /// A new load from the teammate or the person: nothing refused or
        /// failed yet.
        fn fresh(&mut self) {
            self.blocked = None;
            self.failed = None;
            self.picker_refused = false;
        }
    }

    /// A point in the page's viewport, in CSS pixels, with the viewport's
    /// height, as act.js and locate.js answer it.
    #[derive(Deserialize)]
    struct Spot {
        x: f64,
        y: f64,
        height: f64,
    }

    #[derive(Deserialize)]
    struct Located {
        point: Option<Spot>,
    }

    #[derive(Deserialize)]
    struct Read {
        title: String,
        url: String,
        text: String,
    }

    pub(super) struct Native {
        app: AppHandle,
        gate: Arc<Gate>,
        tabs: Mutex<HashMap<String, Arc<Tab>>>,
        exceptions: Arc<trust::Exceptions>,
        /// Each teammate's name, as its pointer is tagged.
        names: Mutex<HashMap<String, String>>,
    }

    /// A label is letters, digits and `-`, so the teammate's id is written
    /// in hex: the window, the page in it and Hotline's bar above the page.
    fn labels_of(persona_id: &str) -> (String, String, String) {
        let hex: String = persona_id
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (
            format!("browser-{hex}"),
            format!("browser-{hex}-page"),
            format!("browser-{hex}-bar"),
        )
    }

    /// What the web view asks before a load: the gate's answer, and what
    /// the tab keeps of it. On macOS only the top of the window is asked
    /// here (the trust delegate judges a frame inside the page by the
    /// frame's rule), and on Windows too, where wry hands over WebView2's
    /// `NavigationStarting`, which is the top of the window only (its
    /// `FrameNavigationStarting` is the trust side's); WebKitGTK asks for
    /// every frame's load and says not which, so there each is judged by
    /// the frame's rule, which a page's own load meets too.
    fn navigating(
        gate: Arc<Gate>,
        tab: Arc<Tab>,
        started: Arc<AtomicBool>,
    ) -> impl Fn(&Url) -> bool + Send + 'static {
        move |url: &Url| {
            if !started.load(Ordering::Acquire) {
                return false;
            }
            #[cfg(any(target_os = "macos", windows))]
            let admitted = gate.admits(url);
            #[cfg(target_os = "linux")]
            let admitted = gate.admits_frame(url);
            if admitted {
                if matches!(url.scheme(), "http" | "https") {
                    *tab.seen
                        .attempted
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = url.to_string();
                }
            } else {
                tab.loads
                    .send_modify(|loads| loads.blocked = Some(url.to_string()));
            }
            admitted
        }
    }

    /// A load started or finished, in the page (`page`) or its popup.
    fn page_loaded(tab: &Tab, page: bool, event: PageLoadEvent, url: &Url) {
        match event {
            PageLoadEvent::Started => tab.loads.send_modify(|loads| loads.started += 1),
            PageLoadEvent::Finished => {
                // The warning a refused certificate leaves is a blank page of
                // the desk's: the refusal stands behind it.
                if url.as_str() != "about:blank" {
                    tab.seen.clear();
                }
                *tab.shown.lock().unwrap_or_else(PoisonError::into_inner) = url.to_string();
                if page {
                    *tab.page_shown
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = url.to_string();
                }
                tab.loads.send_modify(|loads| loads.finished += 1);
            }
        }
    }

    /// The tab's popup, while it is open.
    fn popup_view(app: &AppHandle, tab: &Tab) -> Option<Webview> {
        let label = tab
            .popup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        app.get_webview(&label)
    }

    /// Sends `view` to `url` once WebKit is out of the delegate call that
    /// asked.
    fn go_later(view: Webview, url: Url) {
        tauri::async_runtime::spawn(async move {
            let _ = view.navigate(url);
        });
    }

    /// Lets go of everything the desk put on a page or popup that is closing:
    /// its shield, seat and hands, and its trust delegate.
    #[cfg(target_os = "macos")]
    fn forget_view(view: *mut std::ffi::c_void) {
        platform::forget(view);
        hands::forget(view);
        trust::forget(view);
    }
    #[cfg(target_os = "linux")]
    fn forget_view(view: webkit2gtk::WebView) {
        platform::forget(view.clone());
        hands::forget(view.clone());
        trust::forget(view);
    }
    /// The shield and the hands are nothing kept on Windows: what goes is
    /// the trust side's warning and the watch on the window's dialogs.
    #[cfg(windows)]
    fn forget_view(view: win::View) {
        trust::forget(view.clone());
        asks::forget(view);
    }

    /// The teammate's web data directory: its cookies, storage and cache,
    /// apart from Hotline's window and every other teammate's, under
    /// Hotline's own data directory and named by the same hash macOS names
    /// its store by. WebKitGTK's web context is made on it on Linux, and
    /// WebView2's environment on Windows.
    #[cfg(any(target_os = "linux", windows))]
    fn store_dir(persona_id: &str) -> std::path::PathBuf {
        let id: String = hotline_core::browser::store_id(persona_id)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        hotline_core::paths::data_root()
            .join("desk-browser")
            .join(id)
    }

    /// A hidden window on the teammate's store that loads nothing, for its
    /// cookies while its browser is closed: WebView2 reaches a profile only
    /// through a web view on it. Made with the page's own arguments, as
    /// every web view on one data directory must be.
    #[cfg(windows)]
    fn store_window(app: &AppHandle, persona_id: &str) -> Result<WebviewWindow, String> {
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let (window, _, _) = labels_of(persona_id);
        let label = format!("{window}-store-{}", OPENED.fetch_add(1, Ordering::SeqCst));
        let blank = Url::parse("about:blank").map_err(|error| error.to_string())?;
        WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
            .visible(false)
            .focused(false)
            .data_directory(store_dir(persona_id))
            .additional_browser_args(edge::BROWSER_ARGS)
            .on_navigation(|_| false)
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build()
            .map_err(|error| format!("The browser's cookie store could not be opened: {error}"))
    }

    /// [`shut_popup`] once WebKit or GTK is out of the callback that asked:
    /// on the main thread Tauri runs a web view's work and a window's
    /// destroy at once, and a view must not go inside its own delegate call.
    fn shut_popup_later(app: &AppHandle, tab: &Arc<Tab>) {
        let (app, tab) = (app.clone(), tab.clone());
        tauri::async_runtime::spawn(async move { shut_popup(&app, &tab) });
    }

    /// Closes the page's popup, if it has one: the desk lets go of what it
    /// put on it, its window goes, the teammate is back on the page, and a
    /// call waiting on the popup's load is answered.
    fn shut_popup(app: &AppHandle, tab: &Tab) {
        let Some(label) = tab
            .popup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        if let Some(view) = app.get_webview(&label) {
            let _ = view.with_webview(|view| forget_view(view.inner()));
        }
        if let Some(window) = app.get_window(&label) {
            let _ = window.destroy();
        }
        let page = tab
            .page_shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        *tab.shown.lock().unwrap_or_else(PoisonError::into_inner) = page;
        tab.loads.send_modify(|loads| loads.finished += 1);
    }

    /// What a page's web view needs of the desk to open a popup of its own.
    #[derive(Clone)]
    struct Opener {
        app: AppHandle,
        gate: Arc<Gate>,
        tab: Arc<Tab>,
        persona_id: String,
        exceptions: Arc<trust::Exceptions>,
    }

    impl Opener {
        /// A page's `window.open`, or a link it opens in a new window: a
        /// popup of the teammate's own, so a sign-in that waits on its popup
        /// keeps its `window.opener` and hears back. One at a time: a second
        /// goes in the one open. Refused where the gate refuses the page.
        fn open(&self, url: Url, features: NewWindowFeatures) -> NewWindowResponse<tauri::Wry> {
            if !self.gate.admits(&url) {
                self.tab
                    .loads
                    .send_modify(|loads| loads.blocked = Some(url.to_string()));
                return NewWindowResponse::Deny;
            }
            if let Some(open) = popup_view(&self.app, &self.tab) {
                go_later(open, url);
                return NewWindowResponse::Deny;
            }
            match self.make(features) {
                Ok(window) => NewWindowResponse::Create { window },
                Err(error) => {
                    eprintln!("[browser] a popup could not be opened: {error}");
                    // The page goes there itself, as it did before popups.
                    if let Some(page) = self.app.get_webview(&self.tab.page) {
                        go_later(page, url);
                    }
                    NewWindowResponse::Deny
                }
            }
        }

        /// The popup's window: hidden, as the page's is, unless the pane is
        /// open; on WebKit's own configuration for it, so it shares the
        /// page's store, process and passkey handler, and WebKit loads the
        /// page's request in it. Its loads are the tab's.
        fn make(&self, features: NewWindowFeatures) -> Result<WebviewWindow, String> {
            let number = self.tab.popups.fetch_add(1, Ordering::SeqCst);
            let label = format!("{}-popup-{number}", self.tab.window);
            let blank = Url::parse("about:blank").map_err(|error| error.to_string())?;
            let name = self
                .tab
                .name
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let nested = {
                let (app, gate, tab) = (self.app.clone(), self.gate.clone(), self.tab.clone());
                move |url: Url, _| {
                    if gate.admits(&url)
                        && let Some(open) = popup_view(&app, &tab)
                    {
                        go_later(open, url);
                    }
                    NewWindowResponse::Deny
                }
            };
            // WebView2's loads are counted by the trust side (`watch_loads`).
            #[cfg(not(windows))]
            let loaded = {
                let tab = self.tab.clone();
                move |_: WebviewWindow, payload: tauri::webview::PageLoadPayload<'_>| {
                    page_loaded(&tab, false, payload.event(), payload.url());
                }
            };
            let builder = WebviewWindowBuilder::new(&self.app, &label, WebviewUrl::External(blank))
                .window_features(features)
                .title(format!("{name}'s browser"))
                .visible(false)
                .focused(false)
                .background_throttling(BackgroundThrottlingPolicy::Disabled)
                .on_navigation(navigating(
                    self.gate.clone(),
                    self.tab.clone(),
                    Arc::new(AtomicBool::new(true)),
                ))
                .on_new_window(nested)
                .on_download(|_, _| false);
            #[cfg(not(windows))]
            let builder = builder.on_page_load(loaded);
            #[cfg(target_os = "macos")]
            let builder = match safari_user_agent() {
                Some(agent) => builder.user_agent(agent),
                None => builder,
            };
            let window = builder.build().map_err(|error| error.to_string())?;
            *self
                .tab
                .popup
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(label.clone());
            // WebKitGTK draws and takes input only in a mapped window: the
            // popup waits offscreen as the page does.
            #[cfg(target_os = "linux")]
            window
                .with_webview(|view| linux::seat(view.inner(), false))
                .map_err(|error| error.to_string())?;
            // Settled before its first load, and its loads counted.
            #[cfg(windows)]
            {
                let tab = self.tab.clone();
                window
                    .with_webview(move |view| {
                        win::prepare(&view.inner());
                        trust::watch_loads(view.inner(), tab, false);
                    })
                    .map_err(|error| error.to_string())?;
            }
            {
                let (persona, tab, exceptions, gate) = (
                    self.persona_id.clone(),
                    self.tab.clone(),
                    self.exceptions.clone(),
                    self.gate.clone(),
                );
                window
                    .with_webview(move |view| {
                        trust::attach(view.inner(), persona, tab, exceptions, gate);
                    })
                    .map_err(|error| error.to_string())?;
            }
            // Its own `window.close()`, as a sign-in's once it answered.
            {
                let (app, tab) = (self.app.clone(), self.tab.clone());
                window
                    .with_webview(move |view| {
                        let closed = move || shut_popup_later(&app, &tab);
                        #[cfg(any(target_os = "macos", windows))]
                        platform::watch_close(view.inner(), Box::new(closed));
                        #[cfg(target_os = "linux")]
                        {
                            use webkit2gtk::WebViewExt;
                            view.inner().connect_close(move |_| closed());
                        }
                    })
                    .map_err(|error| error.to_string())?;
            }
            // No microphone or camera, ever, and a file picker only while the
            // person has it: a popup is a page of the teammate's like any other.
            {
                let (app, persona, tab) =
                    (self.app.clone(), self.persona_id.clone(), self.tab.clone());
                window
                    .with_webview(move |view| {
                        asks::attach(view.inner(), tab, move || {
                            app.try_state::<Arc<hotline_core::desk::Desk>>()
                                .is_some_and(|desk| super::person_has_it(&desk, &persona))
                        });
                    })
                    .map_err(|error| error.to_string())?;
            }
            // The person closing it, from its own title bar.
            {
                let (app, tab) = (self.app.clone(), self.tab.clone());
                window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        shut_popup_later(&app, &tab);
                    }
                });
            }
            if self.tab.watched.load(Ordering::Acquire) {
                let taken = self.tab.taken.load(Ordering::Acquire);
                #[cfg(windows)]
                let _ = window.show();
                let _ = window.with_webview(move |view| {
                    platform::reveal(view.inner());
                    if taken {
                        platform::shield(view.inner(), false);
                    }
                });
            }
            Ok(window)
        }
    }

    /// Lays the bar and the page out in the window's current size.
    fn lay_out(app: &AppHandle, tab: &Tab) {
        let Some(window) = app.get_window(&tab.window) else {
            return;
        };
        let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
            return;
        };
        let size = size.to_logical::<f64>(scale);
        if let Some(bar) = app.get_webview(&tab.bar) {
            let _ = bar.set_position(LogicalPosition::new(0.0, TITLE));
            let _ = bar.set_size(LogicalSize::new(size.width, BAR));
        }
        if let Some(page) = app.get_webview(&tab.page) {
            // A size the teammate asked for stands centred under the bar;
            // otherwise the page fills the window.
            let asked = *tab.viewport.lock().unwrap_or_else(PoisonError::into_inner);
            let (width, height) =
                asked.unwrap_or((size.width, (size.height - TITLE - BAR).max(1.0)));
            let _ = page.set_position(LogicalPosition::new(
                ((size.width - width) / 2.0).max(0.0),
                TITLE + BAR,
            ));
            let _ = page.set_size(LogicalSize::new(width, height));
            let _ = page.with_webview(|view| {
                platform::shield_follow(view.inner());
                hands::follow(view.inner());
            });
        }
    }

    impl Native {
        pub(super) fn new(app: AppHandle, gate: Arc<Gate>) -> Self {
            Self {
                app,
                gate,
                tabs: Mutex::default(),
                exceptions: Arc::default(),
                names: Mutex::default(),
            }
        }

        fn tab(&self, persona_id: &str) -> Option<Arc<Tab>> {
            let tabs = self.tabs.lock().unwrap_or_else(PoisonError::into_inner);
            tabs.get(persona_id)
                .filter(|tab| self.app.get_webview(&tab.page).is_some())
                .cloned()
        }

        /// The teammate's page in front: its popup while one is open, the
        /// page otherwise. Reads, acts and pictures go here.
        fn window(&self, persona_id: &str) -> Result<Webview, String> {
            let tab = self.tab(persona_id).ok_or(NO_PAGE)?;
            popup_view(&self.app, &tab)
                .or_else(|| self.app.get_webview(&tab.page))
                .ok_or_else(|| NO_PAGE.into())
        }

        /// The teammate's page itself, under any popup.
        fn page_view(&self, persona_id: &str) -> Result<Webview, String> {
            self.tab(persona_id)
                .and_then(|tab| self.app.get_webview(&tab.page))
                .ok_or_else(|| NO_PAGE.into())
        }

        /// Closes the teammate's browser: its popup, its window with the
        /// page and the bar, and all the desk kept for them; with `wipe`,
        /// its web storage, emptied through the open page first so what
        /// WebKit holds in memory goes too, then removed once no web view
        /// uses it.
        async fn close_tab(&self, persona_id: &str, wipe: bool) -> Result<(), String> {
            let emptied = if wipe {
                self.empty_store(persona_id).await
            } else {
                Ok(())
            };
            let tab = self
                .tabs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(persona_id);
            self.names
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(persona_id);
            self.exceptions.forget(persona_id);
            if let Some(tab) = &tab {
                shut_popup(&self.app, tab);
                if let Some(page) = self.app.get_webview(&tab.page) {
                    let _ = page.with_webview(|view| forget_view(view.inner()));
                }
                if let Some(window) = self.app.get_window(&tab.window) {
                    window
                        .destroy()
                        .map_err(|error| format!("Its browser did not close: {error}"))?;
                }
            }
            if !wipe {
                return Ok(());
            }
            let mut removed = Ok(());
            for _ in 0..REMOVE_TRIES {
                tokio::time::sleep(REMOVE_WAIT).await;
                removed = self.remove_store(persona_id).await;
                if removed.is_ok() {
                    break;
                }
            }
            emptied?;
            removed.map_err(|error| {
                format!("Its storage was emptied, but the store itself was not removed: {error}")
            })
        }

        /// Opens the teammate's browser pane: the window made visible over
        /// the desk, watching. `name` titles it.
        pub(crate) fn open_pane(&self, persona_id: &str, name: &str) -> Result<(), String> {
            let tab = self
                .tab(persona_id)
                .ok_or("That teammate's browser has no page open.")?;
            *tab.name.lock().unwrap_or_else(PoisonError::into_inner) = name.to_string();
            let window = self
                .app
                .get_window(&tab.window)
                .ok_or("That teammate's browser has closed.")?;
            let _ = window.set_title(&format!("{name}'s browser"));
            lay_out(&self.app, &tab);
            tab.watched.store(true, Ordering::Release);
            #[cfg(windows)]
            window.show().map_err(|error| error.to_string())?;
            self.page_view(persona_id)?
                .with_webview(|view| platform::reveal(view.inner()))
                .map_err(|error| error.to_string())?;
            let _ = window.set_focus();
            // A popup open over the page shows in front of it.
            if let Some(popup) = popup_view(&self.app, &tab) {
                #[cfg(windows)]
                let _ = popup.window().show();
                let _ = popup.with_webview(|view| platform::reveal(view.inner()));
            }
            Ok(())
        }

        /// What the pane's bar shows now.
        pub(crate) fn bar_state(&self, persona_id: &str, taken: bool) -> Result<BarState, String> {
            let tab = self
                .tab(persona_id)
                .ok_or("That teammate's browser has closed.")?;
            self.window(persona_id)?;
            let shown = tab
                .shown
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            Ok(BarState {
                name: tab
                    .name
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
                url: tab
                    .seen
                    .untrusted()
                    .map_or_else(|| shown.clone(), |untrusted| untrusted.url),
                title: String::new(),
                taken,
                untrusted: tab.seen.untrusted().map(|untrusted| untrusted.label),
                excepted: tauri::Url::parse(&shown)
                    .ok()
                    .as_ref()
                    .and_then(hotline_core::browser::origin_key)
                    .is_some_and(|origin| self.exceptions.any_on(persona_id, &origin)),
            })
        }

        /// Visit anyway, from the bar while the person has control: lets the
        /// certificate the last load was refused for through, for this
        /// teammate and that host and port, until the desk stops, and loads
        /// the page again.
        pub(crate) async fn visit_anyway(&self, persona_id: &str) -> Result<(), String> {
            // The refused load was the page's in front, a popup's included.
            let tab = self
                .tab(persona_id)
                .ok_or("That teammate's browser has closed.")?;
            let untrusted = tab
                .seen
                .untrusted()
                .ok_or("There is no refused certificate to visit past.")?;
            let fingerprint = untrusted
                .fingerprint
                .ok_or("Hotline did not see that site's certificate. Reload and try again.")?;
            let url = Url::parse(&untrusted.url)
                .map_err(|_| "That address could not be read.".to_string())?;
            self.exceptions
                .add(persona_id, &untrusted.origin, &fingerprint);
            // WebKitGTK asks nothing at load time: the certificate it refused
            // is let through in the teammate's own context here, by its hash.
            #[cfg(target_os = "linux")]
            {
                let origin = untrusted.origin.clone();
                let (sender, answer) = oneshot::channel();
                self.window(persona_id)?
                    .with_webview(move |view| {
                        let _ =
                            sender.send(trust::let_through(view.inner(), &origin, &fingerprint));
                    })
                    .map_err(|error| error.to_string())?;
                answer
                    .await
                    .map_err(|_| "The browser closed before it answered.".to_string())??;
            }
            tab.seen.clear();
            self.go(persona_id, &tab, &url).await
        }

        /// The person took the page over or handed it back: the shield that
        /// keeps a watcher's clicks off the page goes or comes back.
        pub(crate) fn shield(&self, persona_id: &str, on: bool) -> Result<(), String> {
            let tab = self.tab(persona_id).ok_or(NO_PAGE)?;
            tab.taken.store(!on, Ordering::Release);
            let views = [self.app.get_webview(&tab.page), popup_view(&self.app, &tab)];
            for view in views.into_iter().flatten() {
                view.with_webview(move |view| {
                    platform::shield(view.inner(), on);
                    // The person driving has their own pointer.
                    if !on {
                        hands::hide(view.inner());
                    }
                })
                .map_err(|error| error.to_string())?;
            }
            Ok(())
        }

        /// The person's own move, from the bar, while they have the page.
        pub(crate) fn person_step(&self, persona_id: &str, step: Step) -> Result<(), String> {
            self.window(persona_id)?
                .with_webview(move |view| platform::step(view.inner(), step))
                .map_err(|error| error.to_string())
        }

        /// An address the person typed: the page goes there, leaving a
        /// popup, as the teammate's own navigate does.
        pub(crate) async fn person_go(&self, persona_id: &str, url: &Url) -> Result<(), String> {
            let tab = self
                .tab(persona_id)
                .ok_or("That teammate's browser has no page open.")?;
            shut_popup(&self.app, &tab);
            self.go(persona_id, &tab, url).await
        }

        /// The page in front goes to `url`, if the gate lets it, and the
        /// load is waited for.
        async fn go(&self, persona_id: &str, tab: &Tab, url: &Url) -> Result<(), String> {
            if !self.gate.admits(url) {
                return Err(
                    "That address is not a web page, or is one of Hotline's own ports.".into(),
                );
            }
            tab.loads.send_modify(Loads::fresh);
            let receiver = tab.loads.subscribe();
            let before = receiver.borrow().finished;
            self.window(persona_id)?
                .navigate(url.clone())
                .map_err(|error| error.to_string())?;
            self.settle(receiver, before, LOAD_WAIT).await.map(|_| ())
        }

        /// Makes the teammate's window on `url`: Hotline's bar above the
        /// page, hidden until the person opens the pane, or, in a debug
        /// build only, always shown when `HOTLINE_BROWSER_SHOW` is set.
        fn make(&self, persona_id: &str, url: &Url) -> Result<Arc<Tab>, String> {
            let (window_label, page_label, bar_label) = labels_of(persona_id);
            let (loads, _) = watch::channel(Loads::default());
            let tab = Arc::new(Tab {
                window: window_label.clone(),
                page: page_label.clone(),
                bar: bar_label.clone(),
                name: Mutex::new(String::from("A teammate")),
                loads,
                shown: Mutex::new(String::new()),
                seen: trust::Seen::default(),
                moves: AtomicU64::new(0),
                refs_next: AtomicU64::new(0),
                popup: Mutex::new(None),
                popups: AtomicU64::new(0),
                page_shown: Mutex::new(String::new()),
                watched: AtomicBool::new(false),
                taken: AtomicBool::new(false),
                viewport: Mutex::new(None),
            });
            // A development switch: a release build never shows a page the
            // person did not open.
            let show = cfg!(debug_assertions) && std::env::var_os("HOTLINE_BROWSER_SHOW").is_some();
            // Nothing loads until the desk's delegate is in front of wry's.
            let started = Arc::new(AtomicBool::new(false));
            let navigating = navigating(self.gate.clone(), tab.clone(), started.clone());
            // WebView2's loads are counted by the trust side (`watch_loads`).
            #[cfg(not(windows))]
            let loaded = {
                let tab = tab.clone();
                move |_: Webview, payload: tauri::webview::PageLoadPayload<'_>| {
                    page_loaded(&tab, true, payload.event(), payload.url());
                }
            };
            // A page that opens a window gets a popup of its own beside it.
            let popup = {
                let opener = Opener {
                    app: self.app.clone(),
                    gate: self.gate.clone(),
                    tab: tab.clone(),
                    persona_id: persona_id.to_string(),
                    exceptions: self.exceptions.clone(),
                };
                move |url: Url, features: NewWindowFeatures| opener.open(url, features)
            };
            // Nothing covers the top strip, so it stays the window's own
            // title bar, dark like the bar below it.
            let window = WindowBuilder::new(&self.app, &window_label).title("Hotline browser");
            #[cfg(target_os = "macos")]
            let window = window.title_bar_style(tauri::TitleBarStyle::Overlay);
            let window = window
                .theme(Some(tauri::Theme::Dark))
                .background_color(tauri::window::Color(28, 28, 31, 255))
                .inner_size(WIDTH, TITLE + BAR + HEIGHT)
                .min_inner_size(PANE_MIN_WIDTH, 320.0)
                .visible(show)
                .focused(false)
                .build()
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            let blank = Url::parse("about:blank").map_err(|error| error.to_string())?;
            let page = WebviewBuilder::new(&page_label, WebviewUrl::External(blank))
                .background_throttling(BackgroundThrottlingPolicy::Disabled)
                .on_navigation(navigating)
                .on_new_window(popup)
                .on_download(|_, _| false);
            #[cfg(not(windows))]
            let page = page.on_page_load(loaded);
            #[cfg(target_os = "macos")]
            let page = {
                let mut page = page
                    .data_store_identifier(hotline_core::browser::store_id(persona_id))
                    .initialization_script_for_all_frames(super::passkeys::SCRIPT);
                if let Some(agent) = safari_user_agent() {
                    page = page.user_agent(agent);
                }
                page
            };
            // A web context of its own, on a data directory of its own.
            #[cfg(target_os = "linux")]
            let page = page.data_directory(store_dir(persona_id));
            // On Windows, a WebView2 environment of its own on it.
            #[cfg(windows)]
            let page = page
                .data_directory(store_dir(persona_id))
                .additional_browser_args(edge::BROWSER_ARGS);
            let page = window
                .add_child(
                    page,
                    LogicalPosition::new(0.0, TITLE + BAR),
                    LogicalSize::new(WIDTH, HEIGHT),
                )
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            // GTK packs the page in the window's box: it goes in an overlay
            // of the desk's, kept off screen until the pane opens.
            #[cfg(target_os = "linux")]
            page.with_webview(move |view| linux::seat(view.inner(), show))
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            // Settled before its first load, and its loads counted.
            #[cfg(windows)]
            {
                let tab = tab.clone();
                page.with_webview(move |view| {
                    win::prepare(&view.inner());
                    trust::watch_loads(view.inner(), tab, true);
                })
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            }
            {
                let (persona, tab, exceptions, gate) = (
                    persona_id.to_string(),
                    tab.clone(),
                    self.exceptions.clone(),
                    self.gate.clone(),
                );
                page.with_webview(move |view| {
                    trust::attach(view.inner(), persona, tab, exceptions, gate);
                })
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            }
            {
                // No microphone or camera, ever, and a file picker only while
                // the person has the page.
                let (app, persona, tab) = (self.app.clone(), persona_id.to_string(), tab.clone());
                page.with_webview(move |view| {
                    asks::attach(view.inner(), tab, move || {
                        app.try_state::<Arc<hotline_core::desk::Desk>>()
                            .is_some_and(|desk| super::person_has_it(&desk, &persona))
                    });
                })
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            }
            {
                let url = url.clone();
                page.with_webview(move |view| guard::start(view.inner(), url, started))
                    .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            }
            #[cfg(target_os = "macos")]
            super::passkeys::attach(&page, persona_id);
            let hash = format!("persona={}", urlencode(persona_id));
            // The bar is the desk's own page, held to it as the desk's
            // window is (`own_page`): it never leaves it or opens a window.
            let home = crate::own_page::page_home(tauri::is_dev(), &self.app.config().build);
            let bar = WebviewBuilder::new(
                &bar_label,
                WebviewUrl::App(format!("browser.html#{hash}").into()),
            )
            .on_navigation(move |url| crate::own_page::stays_home(&home, url))
            .on_new_window(|_, _| NewWindowResponse::Deny);
            let bar = window
                .add_child(
                    bar,
                    LogicalPosition::new(0.0, TITLE),
                    LogicalSize::new(WIDTH, BAR),
                )
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            #[cfg(target_os = "linux")]
            bar.with_webview(|view| linux::seat_bar(view.inner(), BAR))
                .map_err(|error| format!("Your browser could not be opened: {error}"))?;
            #[cfg(any(target_os = "macos", windows))]
            let _ = bar;
            {
                let app = self.app.clone();
                let tab = tab.clone();
                let persona = persona_id.to_string();
                window.on_window_event(move |event| match event {
                    WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                        lay_out(&app, &tab);
                    }
                    // Closing the pane hides it, a popup with it: the
                    // teammate's browser goes on in the background. The
                    // person who closes it has let go of the page, so the
                    // teammate has it back, and its calls no longer wait.
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        tab.watched.store(false, Ordering::Release);
                        let views = [app.get_webview(&tab.page), popup_view(&app, &tab)];
                        for view in views.into_iter().flatten() {
                            #[cfg(windows)]
                            let _ = view.window().hide();
                            let _ = view.with_webview(|view| platform::conceal(view.inner()));
                        }
                        let (app, persona) = (app.clone(), persona.clone());
                        tauri::async_runtime::spawn(async move {
                            hand_back(&app, &persona).await;
                        });
                    }
                    _ => {}
                });
            }
            self.tabs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(persona_id.to_string(), tab.clone());
            Ok(tab)
        }

        /// Before an act the person can watch: brings its element into view
        /// and moves the teammate's pointer onto it, then waits for it to
        /// arrive. Answers whether the pointer is there; an act goes on
        /// either way.
        async fn reach(&self, persona_id: &str, tab: &Arc<Tab>, act: &Act, args: &str) -> bool {
            let watched = matches!(
                act,
                Act::Click { .. }
                    | Act::Check { .. }
                    | Act::Hover { .. }
                    | Act::Fill { .. }
                    | Act::FillSecret { .. }
                    | Act::Select { .. }
                    | Act::Scroll { .. }
            );
            if !watched {
                return false;
            }
            // The pointer needs the ref alone: what a fill types stays out
            // of the look.
            let Ok(args) = serde_json::from_str::<serde_json::Value>(args) else {
                return false;
            };
            let args = serde_json::json!({ "act": args["act"], "ref": args["ref"] });
            let Ok(answer) = self
                .run(persona_id, format!("const A = {args};\n{WALK}\n{LOCATE}"))
                .await
            else {
                return false;
            };
            let Ok(Located {
                point: Some(Spot { x, y, height }),
            }) = serde_json::from_str(&answer)
            else {
                return false;
            };
            let who = self.name_of(persona_id);
            let Ok(page) = self.window(persona_id) else {
                return false;
            };
            if page
                .with_webview(move |view| hands::point(view.inner(), x, y, height, &who))
                .is_err()
            {
                return false;
            }
            let moves = tab.moves.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let (app, label, still) = (self.app.clone(), tab.page.clone(), tab.clone());
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(HANDS_IDLE).await;
                if still.moves.load(std::sync::atomic::Ordering::SeqCst) == moves
                    && let Some(page) = app.get_webview(&label)
                {
                    let _ = page.with_webview(|view| hands::hide(view.inner()));
                }
            });
            tokio::time::sleep(Duration::from_secs_f64(hands::MOVE_SECONDS)).await;
            true
        }

        /// The teammate's name for its pointer's tag.
        fn name_of(&self, persona_id: &str) -> String {
            self.names
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(persona_id)
                .cloned()
                .unwrap_or_else(|| "A teammate".into())
        }

        /// Waits for the next load to finish after `before`, or a refused one.
        async fn settle(
            &self,
            mut loads: watch::Receiver<Loads>,
            before: u64,
            wait: Duration,
        ) -> Result<bool, String> {
            let settled = tokio::time::timeout(wait, async {
                loop {
                    {
                        let now = loads.borrow_and_update();
                        if let Some(blocked) = &now.blocked {
                            return Err(format!(
                                "The page went on to {blocked}, which your browser never opens: not a web page, or one of Hotline's own ports."
                            ));
                        }
                        if let Some(failed) = &now.failed {
                            return Err(failed.clone());
                        }
                        if now.finished > before {
                            return Ok(());
                        }
                    }
                    if loads.changed().await.is_err() {
                        return Ok(());
                    }
                }
            })
            .await;
            match settled {
                Ok(Ok(())) => Ok(true),
                Ok(Err(said)) => Err(said),
                Err(_) => Ok(false),
            }
        }

        async fn script(&self, persona_id: &str, body: &'static str) -> Result<Read, String> {
            let json = self.run(persona_id, body.to_string()).await?;
            serde_json::from_str(&json)
                .map_err(|error| format!("The page's answer was unreadable: {error}"))
        }

        /// Runs `body` in the desk's content world and answers its string.
        async fn run(&self, persona_id: &str, body: String) -> Result<String, String> {
            let tab = self.tab(persona_id);
            let base = tab.as_ref().map_or(0, |tab| {
                tab.refs_next.load(std::sync::atomic::Ordering::SeqCst)
            });
            let answer = self
                .run_bare(persona_id, format!("const BASE = {base};\n{body}"))
                .await?;
            // A walk says how far its page has numbered refs.
            if let Some(tab) = tab
                && let Ok(said) = serde_json::from_str::<serde_json::Value>(&answer)
                && let Some(next) = said.get("next").and_then(serde_json::Value::as_u64)
            {
                tab.refs_next
                    .fetch_max(next, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(answer)
        }

        /// Runs `body` as it is, in the desk's content world.
        async fn run_bare(&self, persona_id: &str, body: String) -> Result<String, String> {
            let window = self.window(persona_id)?;
            let (sender, answer) = oneshot::channel();
            let sender = Arc::new(Mutex::new(Some(sender)));
            window
                .with_webview(move |view| platform::call(view.inner(), &body, sender))
                .map_err(|error| error.to_string())?;
            tokio::time::timeout(
                SCRIPT_WAIT + Duration::from_millis(hotline_core::browser::WAIT_LIMIT_MS),
                answer,
            )
            .await
            .map_err(|_| "The page did not answer in time.".to_string())?
            .map_err(|_| "The page closed before it answered.".to_string())?
        }

        /// Sends `input` to the teammate's web view as the person's own.
        fn input(&self, persona_id: &str, input: platform::Input) -> Result<(), String> {
            self.window(persona_id)?
                .with_webview(move |view| platform::input(view.inner(), &input))
                .map_err(|error| error.to_string())
        }

        async fn page(&self, persona_id: &str, loaded: bool) -> Result<Page, String> {
            let read = self.script(persona_id, PAGE_INFO).await?;
            if let Some(tab) = self.tab(persona_id) {
                tab.shown
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone_from(&read.url);
            }
            Ok(Page {
                url: read.url,
                title: read.title,
                loaded,
            })
        }
    }

    /// The person closed the pane: if they had the page, the teammate has it
    /// back, as Hand back would give it, and the shield is on for the next
    /// time the pane opens.
    async fn hand_back(app: &AppHandle, persona_id: &str) {
        let Some(desk) = app.try_state::<Arc<hotline_core::desk::Desk>>() else {
            return;
        };
        let taken = desk
            .browser_now(persona_id)
            .is_some_and(|view| view.phase == hotline_core::contract::BrowserPhase::Person);
        // The shield comes back with it (`DeskBrowser::taken`).
        if taken {
            let _ = desk.take_browser(persona_id, false).await;
        }
    }

    /// A teammate's id as it goes in the bar's address, which only ever
    /// carries ids Hotline made.
    fn urlencode(text: &str) -> String {
        text.bytes()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                    (byte as char).to_string()
                }
                other => format!("%{other:02X}"),
            })
            .collect()
    }

    /// The act as act.js reads it.
    fn act_args(act: &Act) -> String {
        let value = match act {
            Act::Click { target } => serde_json::json!({ "act": "click", "ref": target }),
            Act::Hover { target } => serde_json::json!({ "act": "hover", "ref": target }),
            Act::Fill { target, text } => {
                serde_json::json!({ "act": "fill", "ref": target, "text": text })
            }
            Act::FillSecret {
                target,
                text,
                part,
                field,
            } => {
                serde_json::json!({ "act": "fill_secret", "ref": target, "text": text, "part": part, "field": field })
            }
            Act::Select { target, values } => {
                serde_json::json!({ "act": "select", "ref": target, "values": values })
            }
            Act::Check { target, on } => {
                serde_json::json!({ "act": "check", "ref": target, "on": on })
            }
            Act::Press { key } => serde_json::json!({ "act": "press", "key": key }),
            Act::Scroll { target, dy } => {
                serde_json::json!({ "act": "scroll", "ref": target, "dy": dy })
            }
            Act::WaitFor {
                text,
                target,
                timeout_ms,
            } => {
                serde_json::json!({ "act": "wait_for", "find": text, "ref": target, "timeout": timeout_ms })
            }
        };
        value.to_string()
    }

    #[async_trait]
    impl DeskBrowser for Native {
        async fn open(&self, persona_id: &str, url: &Url) -> Result<Page, String> {
            let (receiver, before) = match self.tab(persona_id) {
                Some(tab) => {
                    // The teammate's own navigate leaves a popup for the page.
                    shut_popup(&self.app, &tab);
                    tab.loads.send_modify(Loads::fresh);
                    let receiver = tab.loads.subscribe();
                    let before = receiver.borrow().finished;
                    self.page_view(persona_id)?
                        .navigate(url.clone())
                        .map_err(|error| error.to_string())?;
                    (receiver, before)
                }
                None => (self.make(persona_id, url)?.loads.subscribe(), 0),
            };
            let loaded = self.settle(receiver, before, LOAD_WAIT).await?;
            self.page(persona_id, loaded).await
        }

        async fn step(&self, persona_id: &str, step: Step) -> Result<Page, String> {
            let tab = self
                .tab(persona_id)
                .ok_or("Your browser has no page open yet: navigate to one first.")?;
            tab.loads.send_modify(Loads::fresh);
            let receiver = tab.loads.subscribe();
            let before = receiver.borrow().finished;
            let window = self.window(persona_id)?;
            window
                .with_webview(move |view| platform::step(view.inner(), step))
                .map_err(|error| error.to_string())?;
            let wait = if step == Step::Reload {
                LOAD_WAIT
            } else {
                STEP_WAIT
            };
            let loaded = self.settle(receiver, before, wait).await?;
            // A history move served from the cache loads nothing and is
            // still done.
            self.page(persona_id, loaded || step != Step::Reload).await
        }

        async fn read(&self, persona_id: &str, reading: Reading) -> Result<String, String> {
            let body = match reading {
                Reading::Text => READ_TEXT,
                Reading::Links => READ_LINKS,
                Reading::Title => return Ok(self.script(persona_id, PAGE_INFO).await?.title),
            };
            let mut read = self.script(persona_id, body).await?;
            // A page that draws itself after it loaded (a sign-in app, a
            // dashboard) is empty for a moment: look again before saying so.
            for _ in 0..EMPTY_RETRIES {
                if !read.text.trim().is_empty() {
                    break;
                }
                tokio::time::sleep(EMPTY_WAIT).await;
                read = self.script(persona_id, body).await?;
            }
            let text = if read.text.trim().is_empty() {
                "(The page has no readable text.)".to_string()
            } else {
                read.text
            };
            Ok(format!(
                "Page: {}\nURL: {}\n\n{text}",
                read.title.trim(),
                read.url
            ))
        }

        async fn act(&self, persona_id: &str, act: &Act) -> Result<Acted, String> {
            let tab = self
                .tab(persona_id)
                .ok_or("Your browser has no page open yet: navigate to one first.")?;
            tab.loads.send_modify(Loads::fresh);
            let receiver = tab.loads.subscribe();
            let (started, finished) = {
                let loads = receiver.borrow();
                (loads.started, loads.finished)
            };
            let popup_before = tab
                .popup
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let args = act_args(act);
            // The person watching sees the pointer reach the element first.
            let seen = self.reach(persona_id, &tab, act, &args).await;
            let body = format!("const A = {args};\n{WALK}\n{ACT}");
            #[derive(Deserialize)]
            struct Point {
                x: f64,
                y: f64,
                height: f64,
            }
            #[derive(Deserialize)]
            struct Answer {
                point: Option<Point>,
                note: Option<String>,
                error: Option<String>,
            }
            let answer: Answer = serde_json::from_str(&self.run(persona_id, body).await?)
                .map_err(|error| format!("The page's answer was unreadable: {error}"))?;
            if let Some(error) = answer.error {
                return Err(error);
            }
            match (act, answer.point) {
                (Act::Click { .. } | Act::Check { .. }, Some(point)) => {
                    let (x, y, height) = (point.x, point.y, point.height);
                    if seen {
                        let _ = self
                            .window(persona_id)?
                            .with_webview(move |view| hands::ring(view.inner(), x, y, height));
                    }
                    self.input(
                        persona_id,
                        platform::Input::Click(point.x, point.y, point.height),
                    )?;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    // A click that loaded a page arrived; one that reached
                    // nothing is made by the page's own script instead.
                    let navigated = receiver.borrow().started > started;
                    if !navigated && self.run(persona_id, ARRIVED.into()).await? == "false" {
                        self.run(persona_id, format!("const A = {args};\n{WALK}\n{CLICK}"))
                            .await?;
                    }
                }
                (Act::Hover { .. }, Some(point)) => {
                    self.input(
                        persona_id,
                        platform::Input::Hover(point.x, point.y, point.height),
                    )?;
                }
                (Act::Press { key }, _) => {
                    self.input(persona_id, platform::Input::Key(key.clone()))?;
                }
                _ => {}
            }
            // A load the act started is waited for, as navigate waits.
            tokio::time::sleep(ACT_SETTLE).await;
            let began = {
                let loads = receiver.borrow();
                if loads.picker_refused {
                    return Err(asks::PICKER_REFUSED.into());
                }
                if let Some(blocked) = &loads.blocked {
                    return Err(format!(
                        "The page tried to go to {blocked}, which your browser never opens: not a web page, or one of Hotline's own ports."
                    ));
                }
                loads.started > started
            };
            let loaded = if began {
                self.settle(receiver, finished, LOAD_WAIT).await?
            } else {
                true
            };
            // A window the act opened, or closed, is said: the teammate's
            // next read is somewhere else.
            let popup_now = tab
                .popup
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let moved = match (&popup_before, &popup_now) {
                (_, Some(now)) if popup_before.as_ref() != Some(now) => Some(POPUP_OPENED),
                (Some(_), None) => Some(POPUP_CLOSED),
                _ => None,
            };
            let note = match (answer.note, moved) {
                (Some(note), Some(moved)) => Some(format!("{note}\n{moved}")),
                (note, moved) => note.or_else(|| moved.map(str::to_string)),
            };
            Ok(Acted {
                page: self.page(persona_id, loaded).await?,
                note,
            })
        }

        async fn screenshot(&self, persona_id: &str) -> Result<Vec<u8>, String> {
            let window = self.window(persona_id)?;
            let (sender, answer) = oneshot::channel();
            let sender = Arc::new(Mutex::new(Some(sender)));
            window
                .with_webview(move |view| platform::snapshot(view.inner(), sender))
                .map_err(|error| error.to_string())?;
            tokio::time::timeout(SCRIPT_WAIT, answer)
                .await
                .map_err(|_| "The page could not be drawn in time.".to_string())?
                .map_err(|_| "The page closed before it was drawn.".to_string())?
        }

        fn size(&self, persona_id: &str) -> Option<(u32, u32)> {
            let tab = self.tab(persona_id)?;
            let asked = *tab.viewport.lock().unwrap_or_else(PoisonError::into_inner);
            asked.map(|(width, height)| (width as u32, height as u32))
        }

        async fn viewport(
            &self,
            persona_id: &str,
            size: Option<(u32, u32)>,
        ) -> Result<Page, String> {
            let tab = self
                .tab(persona_id)
                .ok_or("Open a page first with navigate.")?;
            let asked = size.map(|(width, height)| (f64::from(width), f64::from(height)));
            *tab.viewport.lock().unwrap_or_else(PoisonError::into_inner) = asked;
            let (width, height) = asked.unwrap_or((WIDTH, HEIGHT));
            // The window holds the page under the bar, never narrower than
            // the bar needs; the page is laid out to the size itself.
            if let Some(window) = self.app.get_window(&tab.window) {
                let _ = window.set_size(LogicalSize::new(
                    width.max(PANE_MIN_WIDTH),
                    TITLE + BAR + height,
                ));
            }
            lay_out(&self.app, &tab);
            let page = self.window(persona_id)?;
            page.with_webview(move |view| platform::fit(view.inner(), size))
                .map_err(|error| error.to_string())?;
            // The page reflows at its new width before it is read or pictured.
            tokio::time::sleep(Duration::from_millis(250)).await;
            self.page(persona_id, true).await
        }

        async fn full_page(
            &self,
            persona_id: &str,
            most: usize,
        ) -> Result<hotline_core::browser::FullPage, String> {
            full_page::look(self, persona_id, most).await
        }

        async fn field(&self, persona_id: &str, target: &str) -> Result<Field, String> {
            #[derive(Deserialize)]
            struct Answer {
                field: Option<Field>,
                error: Option<String>,
            }
            let args = serde_json::json!({ "ref": target });
            let answer: Answer = serde_json::from_str(
                &self
                    .run(persona_id, format!("const A = {args};\n{WALK}\n{FIELD}"))
                    .await?,
            )
            .map_err(|error| format!("The page's answer was unreadable: {error}"))?;
            match (answer.field, answer.error) {
                (Some(field), _) => Ok(field),
                (None, error) => Err(error.unwrap_or_else(|| "The page answered nothing.".into())),
            }
        }

        async fn showing(&self, persona_id: &str) -> Result<Showing, String> {
            serde_json::from_str(&self.run(persona_id, SHOWING.to_string()).await?)
                .map_err(|_| "The page's answer was unreadable.".to_string())
        }

        async fn page_size(&self, persona_id: &str) -> Option<(u32, u32)> {
            #[derive(Deserialize)]
            struct Size {
                width: u32,
                height: u32,
            }
            let answer = self.run_bare(persona_id, PAGE_SIZE.into()).await.ok()?;
            let size: Size = serde_json::from_str(&answer).ok()?;
            Some((size.width, size.height))
        }

        /// From a seat away from the desk, as the bar's own Visit anyway.
        async fn visit_anyway(&self, persona_id: &str) -> Result<(), String> {
            Native::visit_anyway(self, persona_id).await
        }

        async fn person_input(&self, persona_id: &str, input: &BrowserInput) -> Result<(), String> {
            #[derive(Deserialize)]
            struct Said {
                height: f64,
                error: Option<String>,
            }
            let tab = self
                .tab(persona_id)
                .ok_or("That teammate's browser has no page open.")?;
            let args = match input {
                // A key goes as the platform's own, as the teammate's press.
                BrowserInput::Key { key } => {
                    self.input(persona_id, platform::Input::Key(key.clone()))?;
                    tokio::time::sleep(PERSON_SETTLE).await;
                    return Ok(());
                }
                BrowserInput::Tap { x, y } => serde_json::json!({ "kind": "tap", "x": x, "y": y }),
                BrowserInput::Scroll { dx, dy, x, y } => {
                    serde_json::json!({ "kind": "scroll", "dx": dx, "dy": dy, "x": x, "y": y })
                }
                BrowserInput::Text { text } => serde_json::json!({ "kind": "text", "text": text }),
            };
            let said: Said = serde_json::from_str(
                &self
                    .run_bare(persona_id, format!("const A = {args};\n{PERSON}"))
                    .await?,
            )
            .map_err(|error| format!("The page's answer was unreadable: {error}"))?;
            if let Some(error) = said.error {
                return Err(error);
            }
            // A tap is a click at the point, as the platform's own mouse
            // event, as the teammate's click is; one that reached nothing
            // is made by the page's own script instead.
            if let BrowserInput::Tap { x, y } = *input {
                let started = tab.loads.borrow().started;
                self.input(persona_id, platform::Input::Click(x, y, said.height))?;
                tokio::time::sleep(Duration::from_millis(150)).await;
                let navigated = tab.loads.borrow().started > started;
                if !navigated && self.run_bare(persona_id, ARRIVED.into()).await? == "false" {
                    let args = serde_json::json!({ "kind": "click", "x": x, "y": y });
                    self.run_bare(persona_id, format!("const A = {args};\n{PERSON}"))
                        .await?;
                }
            }
            tokio::time::sleep(PERSON_SETTLE).await;
            Ok(())
        }

        fn taken(&self, persona_id: &str, taken: bool) {
            // The person driving from away leaves the pane as the bar's
            // Take over leaves it: no shield, and the page's file picker
            // theirs.
            if let Err(error) = self.shield(persona_id, !taken) {
                eprintln!("[browser] the pane's shield did not follow a take-over: {error}");
            }
        }

        fn current(&self, persona_id: &str) -> Option<String> {
            let tab = self.tab(persona_id)?;
            // A refused certificate's warning stands for the address it
            // refused, as the bar shows it.
            if let Some(untrusted) = tab.seen.untrusted() {
                return Some(untrusted.url);
            }
            let shown = tab
                .shown
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            (!shown.is_empty()).then_some(shown)
        }

        fn name_teammate(&self, persona_id: &str, name: &str) {
            self.names
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(persona_id.to_string(), name.to_string());
        }

        fn needs(&self, persona_id: &str) -> Option<String> {
            self.tab(persona_id)?
                .seen
                .untrusted()
                .map(|untrusted| untrusted.label.to_string())
        }

        async fn lend_cookies(
            &self,
            persona_id: &str,
            cookies: &[serde_json::Value],
        ) -> Result<(), String> {
            self.lend(persona_id, cookies).await
        }

        async fn forget_cookies(&self, persona_id: &str, site: &str) -> Result<(), String> {
            self.forget(persona_id, site).await
        }

        async fn close(&self, persona_id: &str, wipe: bool) -> Result<(), String> {
            self.close_tab(persona_id, wipe).await
        }
    }

    #[cfg(all(test, any(target_os = "linux", windows)))]
    mod tests {
        use super::*;

        #[test]
        fn a_teammates_store_is_its_own_directory_under_hotlines() {
            let quill = store_dir("quill");
            assert!(quill.starts_with(hotline_core::paths::data_root().join("desk-browser")));
            assert_ne!(quill, store_dir("kit"));
            assert_eq!(quill, store_dir("quill"));
        }
    }
}
