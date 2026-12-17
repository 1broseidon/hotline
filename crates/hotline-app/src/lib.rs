//! The desktop shell: one window onto the room, which runs in this process.
//!
//! There is no child process. The core is a library; this binds its door on
//! a loopback port, hands the page the port and a token before it loads, and
//! opens a window on it once the page has loaded. Everything the window
//! does from then on is the
//! wire's business. Plugins remember the window's place, pick folders, open
//! links, and write the clipboard; on Linux and Windows one posts toasts too,
//! while on macOS the notification center does, through `notify`, because it
//! is the one that hands a click back. Two commands open or save a file a
//! teammate sent, and refuse any other path (`files`); a few more carry
//! files to and from a desk on a server, touching only what the person
//! picked, dropped or chose to save (`transfer`). On macOS what the person
//! says on a call or dictates can become text on the machine itself
//! (`speech`). The page registers the person's global shortcuts and hears
//! them pressed and released from any app. The judgement for all of it
//! lives in the page, not here. The page draws the window's top strip on
//! every platform. On macOS the menu bar is this process's, and its items
//! emit an event the window handles. On Linux and Windows there is no menu
//! bar and no system frame: the strip carries the window's controls too,
//! so the window is one material to its edge.
//! Closing the window hides it; the tray is how the person gets it back and
//! how they actually quit, because the room keeps working either way.

// Tests start processes freely: the console-window rule (clippy.toml) is for
// what the app starts, and a test never runs in it.
#![cfg_attr(
    test,
    allow(clippy::disallowed_methods, reason = "tests start processes freely")
)]

mod lights;
#[cfg(target_os = "macos")]
mod notify;

mod backup;
mod browser;
mod chat_window;
mod desks;
mod files;
mod instance;
mod laptop;
#[cfg(target_os = "linux")]
#[expect(
    clippy::disallowed_methods,
    reason = "Linux only: no console window to keep off"
)]
mod linux_package;
mod own_page;
mod signin_return;
mod speech;
mod transfer;
mod updater;

// Public so `tests/shell_path.rs` can run `restore` in a fresh process.
#[cfg(unix)]
#[expect(
    clippy::disallowed_methods,
    reason = "Unix only: no console window to keep off"
)]
pub mod shell_path;

use hotline_core::boot::boot;
use hotline_core::credentials::Backend;
use hotline_core::paths::data_root;
#[cfg(target_os = "macos")]
use tauri::Emitter;
#[cfg(target_os = "macos")]
use tauri::menu::SubmenuBuilder;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
#[cfg(not(target_os = "macos"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

const PLATFORM: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(target_os = "windows") {
    "windows"
} else {
    "linux"
};

/// The chords the window already listens for, shown on the menu so a shortcut
/// nobody can see is no shortcut. `CmdOrCtrl` is Cmd here, matching the
/// window's own listener, which is Cmd on macOS and Ctrl elsewhere. The rows
/// themselves live in `ui/src/chords.ts`; a change here that is not a change
/// there is a drift. macOS only: a Mac app without a menu bar has no Quit and
/// no Paste, while elsewhere the webview answers those chords itself and the
/// page lists the rest under the rail's More menu.
///
/// The app and Window menus carry the items every Mac app has — Hide, Hide
/// Others, Services, Minimize, Zoom — because a hand that presses Cmd+H or
/// Cmd+M expects them to work, and AppKit adds Emoji & Symbols to an Edit
/// menu and a search field to a Help menu on its own once each is
/// registered as such.
#[cfg(target_os = "macos")]
fn install_menu(app: &tauri::App) -> tauri::Result<()> {
    let settings = MenuItemBuilder::with_id("settings", "Settings…")
        .accelerator("CmdOrCtrl+,")
        .build(app)?;
    let about = MenuItemBuilder::with_id("about", "About Hotline").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Hotline")
        .item(&about)
        .separator()
        .item(&settings)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;

    let new_teammate = MenuItemBuilder::with_id("new-teammate", "New Teammate")
        .accelerator("CmdOrCtrl+N")
        .build(app)?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&new_teammate)
        .separator()
        .close_window()
        .build()?;

    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;

    let team = MenuItemBuilder::with_id("sidebar", "Team")
        .accelerator("CmdOrCtrl+B")
        .build(app)?;
    let search = MenuItemBuilder::with_id("search", "Search")
        .accelerator("CmdOrCtrl+F")
        .build(app)?;
    let teammate = MenuItemBuilder::with_id("teammate", "Teammate")
        .accelerator("CmdOrCtrl+I")
        .build(app)?;
    let mut view = SubmenuBuilder::new(app, "View")
        .item(&team)
        .item(&search)
        .item(&teammate)
        .separator();
    for n in 1..=9 {
        let item = MenuItemBuilder::with_id(format!("teammate-{n}"), format!("Teammate {n}"))
            .accelerator(format!("CmdOrCtrl+{n}"))
            .build(app)?;
        view = view.item(&item);
    }
    let view = view.build()?;

    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize_with_text("Zoom")
        .separator()
        .bring_all_to_front()
        .build()?;
    window.set_as_windows_menu_for_nsapp()?;

    let shortcuts = MenuItemBuilder::with_id("shortcuts", "Keyboard Shortcuts").build(app)?;
    let github = MenuItemBuilder::with_id("github", "Hotline on GitHub").build(app)?;
    let help = SubmenuBuilder::new(app, "Help")
        .item(&shortcuts)
        .item(&github)
        .build()?;
    help.set_as_help_menu_for_nsapp()?;

    let menu = MenuBuilder::new(app)
        .item(&app_menu)
        .item(&file)
        .item(&edit)
        .item(&view)
        .item(&window)
        .item(&help)
        .build()?;
    app.set_menu(menu)?;

    let handle = app.handle().clone();
    app.on_menu_event(move |_app, event| {
        let id = event.id().as_ref();
        if matches!(
            id,
            "settings" | "search" | "new-teammate" | "teammate" | "about" | "shortcuts" | "github"
        ) || id.starts_with("teammate-")
        {
            let _ = handle.emit("hotline://menu", id);
        }
    });
    Ok(())
}

/// WebKitGTK refuses `getUserMedia` unless the application both turns
/// media streams on and answers the permission request itself; wry does
/// neither. A call with the desk needs the microphone, so the window gets
/// audio capture and nothing else, and only while it shows our own page:
/// the origin it was built with. A camera or screen request, or any page
/// the window was somehow navigated to, is refused. macOS (WKWebView) and
/// Windows (WebView2) go through wry's own handling and the system's prompt.
#[cfg(target_os = "linux")]
fn allow_microphone(window: &tauri::WebviewWindow) {
    let Ok(home) = window.url() else {
        return;
    };
    let place = own_page::place;
    let home = place(&home);
    let _ = window.with_webview(move |view| {
        use webkit2gtk::glib::object::Cast;
        use webkit2gtk::{
            PermissionRequestExt, SettingsExt, UserMediaPermissionRequest,
            UserMediaPermissionRequestExt, WebViewExt,
        };
        let view = view.inner();
        if let Some(settings) = WebViewExt::settings(&view) {
            settings.set_enable_media_stream(true);
        }
        view.connect_permission_request(move |view, request| {
            let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() else {
                return false;
            };
            let ours = view
                .uri()
                .and_then(|uri| tauri::Url::parse(uri.as_str()).ok())
                .is_some_and(|page| place(&page) == home);
            if ours && media.is_for_audio_device() && !media.is_for_video_device() {
                request.allow();
            } else {
                request.deny();
            }
            true
        });
    });
}

/// The page's startup script: the desk it talks to and every paired desk,
/// for each window that opens the desk's page.
struct DeskScript(String);

/// A window of the desk's page: the main one, or one teammate's chat on its
/// own (`chat`, naming the teammate and its desk). Closing the main window
/// hides it, since the room keeps working; a chat window just closes.
pub(crate) fn desk_window(
    app: &tauri::AppHandle,
    label: &str,
    chat: Option<(&str, &serde_json::Value)>,
) -> tauri::Result<tauri::WebviewWindow> {
    let main = chat.is_none();
    let desk = &app.state::<DeskScript>().0;
    let script = match chat {
        Some((_, open)) => format!("{desk}\nwindow.__hotlineChat = {open};"),
        None => desk.clone(),
    };
    let development = if tauri::is_dev() {
        " · Development"
    } else {
        ""
    };
    let title = match chat {
        Some((name, _)) => format!("{name}{development}"),
        None => format!("Hotline{development}"),
    };
    // The window stays hidden until the page has loaded, because a
    // window shown first is a white frame before the well paints,
    // and a dark theme notices. Shown once: a reload of the page
    // while the window is hidden in the tray must not raise it.
    let shown = std::sync::Once::new();
    // The window keeps to its own page and opens no window of its own: a
    // link goes to the system browser (`openLink`), never here.
    let home = own_page::page_home(tauri::is_dev(), &app.config().build);
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::default())
        .on_navigation(move |url| {
            let stays = own_page::stays_home(&home, url);
            if !stays {
                eprintln!("[window] refused a move to a {}: address", url.scheme());
            }
            stays
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .title(title)
        .inner_size(if main { 1280.0 } else { 760.0 }, 860.0)
        .min_inner_size(520.0, 420.0)
        .center()
        .visible(false)
        .on_page_load(move |window, payload| {
            // A page that reloads mid-utterance no longer knows its
            // session id, and the microphone would stay open for it.
            if matches!(payload.event(), PageLoadEvent::Started) {
                tauri::async_runtime::spawn(speech::speech_cancel(String::new()));
                // Nor would it know the sign-in whose return it was waiting for.
                window
                    .state::<std::sync::Arc<signin_return::Catcher>>()
                    .window_gone(window.label());
            }
            if matches!(payload.event(), PageLoadEvent::Finished) {
                shown.call_once(|| {
                    let _ = window.show();
                });
            }
        })
        .initialization_script(&script);
    // Overlay puts the traffic lights on the page; an empty compact
    // toolbar has AppKit keep them on the top strip's centre line
    // (lights.rs). A click into an inactive window lands on what it
    // hit, the way Finder's does, rather than only waking the window.
    // Elsewhere the system frame is dropped and the page draws its own
    // strip and controls.
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .accept_first_mouse(true);
    #[cfg(not(target_os = "macos"))]
    let window = window.decorations(false);
    // A frameless window on Linux is a rectangle unless it is see-through
    // and the page rounds itself; Windows rounds a top-level window on
    // its own and would lose its shadow for the transparency.
    #[cfg(target_os = "linux")]
    let window = window.transparent(true);
    let window = window.build()?;
    #[cfg(target_os = "linux")]
    allow_microphone(&window);
    #[cfg(target_os = "macos")]
    lights::inset(&window);
    // The plugin writes size and place to disk on exit, and only
    // updates its cache on close, so a hide that is not an exit
    // would lose the last place unless we save now.
    window.on_window_event({
        let window = window.clone();
        move |event| {
            // A drop hands its files over for sending to a desk on a server.
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                window
                    .state::<std::sync::Arc<transfer::Transfers>>()
                    .hand(paths);
            }
            // A return caught for a window that is gone would be handed to no one.
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window
                    .state::<std::sync::Arc<signin_return::Catcher>>()
                    .window_gone(window.label());
            }
            if !main {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.app_handle().save_window_state(window_state_flags());
                api.prevent_close();
                let _ = window.hide();
            }
        }
    });
    Ok(window)
}

/// Show, unminimize and focus the main window. The tray's Open, a left click
/// on Linux and Windows, and a macOS dock reopen of a hidden app all mean
/// the same thing: the room is still here, bring the window back.
pub(crate) fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The tray is how the person gets the window back and how they actually
/// quit. There is no setting for this: a teammate mid-build that dies
/// because someone closed a window is the failure this exists to stop.
fn install_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id("open", "Open Hotline").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit Hotline").build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&quit)
        .build()?;

    #[cfg(target_os = "macos")]
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
    #[cfg(not(target_os = "macos"))]
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;

    let tray = TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("Hotline")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        });
    #[cfg(target_os = "macos")]
    let tray = tray.icon_as_template(true);
    // Linux and Windows: a left click is Open. macOS shows the menu, the
    // platform's convention. Tauri 2 does not emit tray clicks on Linux, so
    // the menu is the way back there.
    #[cfg(not(target_os = "macos"))]
    let tray = tray
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    tray.build(app)?;
    Ok(())
}

/// Size and place, not whether the window is on screen: a hidden window is
/// not a preference, and the next launch still opens the room.
fn window_state_flags() -> StateFlags {
    StateFlags::all() & !StateFlags::VISIBLE
}

/// The one place startup fails. Every step before the window is up returns
/// its error here, and the desk exits unsuccessfully rather than unwinding or
/// opening a room it could not read; the line lands in logs/hotline.log once
/// the log is redirected.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(error) = start() {
        eprintln!("[startup] Hotline couldn't start: {error}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), String> {
    // One desk per room, settled before the room opens: a second launch
    // shows the running window and leaves (see `instance`). Every build
    // takes the lock; `make dev` runs on its own data directory instead.
    // It comes first so that second launch leaves at once, without waiting
    // on the login shell below.
    let root = data_root();
    // A room that cannot be kept to one desk is not opened: two writers on
    // it would both run its schedules and both write its streams.
    let instance = match instance::claim(&root) {
        Ok(instance::Claim::Held(instance)) => instance,
        Ok(instance::Claim::Elsewhere) => return Ok(()),
        Err(error) => return Err(format!("the room's lock could not be taken: {error}")),
    };
    // Launched from the Finder, the Start menu or a desktop launcher, the
    // app's output goes nowhere. It goes to logs/hotline.log in the data
    // directory instead, from here on, so the shell PATH's `[startup]` lines
    // below are kept. Only this desk's own launch gets here, so a second
    // launch never rotates the log the running one is writing.
    let logging = match hotline_core::log_file::redirect(&root) {
        Ok(logging) => logging,
        Err(error) => {
            eprintln!("[startup] the log could not be opened: {error}");
            false
        }
    };
    // Still before any thread starts (claiming starts none, and neither does
    // the log), which `set_var` requires.
    #[cfg(unix)]
    shell_path::restore(&root);
    if logging && let Err(error) = hotline_core::log_file::keep_capped(&root) {
        eprintln!("[startup] the log will not be rotated while Hotline runs: {error}");
    }
    // The keychain is this app's store, and a room made by `hotline serve
    // --store file` is refused rather than opened on an empty keychain. The
    // runtime is entered because the room spawns its background work, the
    // idle chapter sweep and the Door among it, as it opens.
    let booted =
        tauri::async_runtime::block_on(boot(&root, instance.room(), Backend::Native, None))?;
    let desk = booted
        .desk
        .expect("a desk that is not served always opens its room");
    let browser_desk = desk.clone();
    let remote = booted.remote;
    let token = booted.token;
    let port = booted.port;

    let injected = serde_json::json!({
        "platform": PLATFORM,
        "origin": format!("http://127.0.0.1:{port}"),
        "token": token,
        "version": env!("CARGO_PKG_VERSION"),
        "dataDir": root.display().to_string(),
        "computerImage": hotline_core::computer::default_image(),
    });
    // Paired desks' bridges are local listeners, so they are up before the
    // window is and the first list it reads is already complete.
    let desks = desks::Host::open(&root, format!("http://127.0.0.1:{port}"), token);
    desks.attach_remote(remote.clone());
    tauri::async_runtime::block_on(desks.start_all());
    desks.keep_following_members();
    let listed = desks.listed();
    let script = format!("window.__hotlineDesk = {injected};\nwindow.__hotlineDesks = {listed};");

    let builder = tauri::Builder::default()
        .manage(desk)
        .manage(remote)
        .manage(updater::Updates::new(
            &root,
            env!("CARGO_PKG_VERSION").to_string(),
            tauri::is_dev() || cfg!(debug_assertions),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(window_state_flags())
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build());
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_notification::init());
    #[cfg(target_os = "macos")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        notify::notify,
        backup::backup_save_dialog,
        backup::restore_backup,
        desks::desk_pair_link,
        desks::desk_pair_ssh,
        desks::desk_forget,
        desks::desk_move_to_relay,
        desks::desk_decline_relay,
        desks::relay_forget,
        desks::desk_list,
        desks::desk_viewer_token,
        files::open_sent_file,
        files::save_sent_file,
        transfer::transfer_pick,
        transfer::transfer_read,
        transfer::transfer_begin,
        transfer::transfer_write,
        transfer::transfer_end,
        laptop::laptop_browsers,
        laptop::laptop_cookies_preview,
        laptop::laptop_cookies_push,
        updater::get_update_status,
        updater::check_update,
        updater::install_update,
        updater::download_update,
        updater::restart_update,
        updater::cancel_update,
        updater::set_update_track,
        speech::speech_capability,
        speech::speech_permit,
        speech::speech_start,
        speech::speech_stop,
        speech::speech_cancel,
        speech::voice_note,
        lights::window_title,
        chat_window::chat_window,
        browser::browser_pane_open,
        browser::browser_bar_state,
        browser::browser_bar_take,
        browser::browser_bar_go,
        browser::browser_bar_trust,
        signin_return::signin_return_begin,
        signin_return::signin_return_wait,
        signin_return::signin_return_cancel,
    ]);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        backup::backup_save_dialog,
        backup::restore_backup,
        desks::desk_pair_link,
        desks::desk_pair_ssh,
        desks::desk_forget,
        desks::desk_move_to_relay,
        desks::desk_decline_relay,
        desks::relay_forget,
        desks::desk_list,
        desks::desk_viewer_token,
        files::open_sent_file,
        files::save_sent_file,
        transfer::transfer_pick,
        transfer::transfer_read,
        transfer::transfer_begin,
        transfer::transfer_write,
        transfer::transfer_end,
        laptop::laptop_browsers,
        laptop::laptop_cookies_preview,
        laptop::laptop_cookies_push,
        updater::get_update_status,
        updater::check_update,
        updater::install_update,
        updater::download_update,
        updater::restart_update,
        updater::cancel_update,
        updater::set_update_track,
        speech::speech_capability,
        speech::speech_permit,
        speech::speech_start,
        speech::speech_stop,
        speech::speech_cancel,
        speech::voice_note,
        lights::window_title,
        chat_window::chat_window,
        browser::browser_pane_open,
        browser::browser_bar_state,
        browser::browser_bar_take,
        browser::browser_bar_go,
        browser::browser_bar_trust,
        signin_return::signin_return_begin,
        signin_return::signin_return_wait,
        signin_return::signin_return_cancel,
    ]);
    builder
        .manage(desks.clone())
        .manage(std::sync::Arc::new(transfer::Transfers::default()))
        .manage(std::sync::Arc::new(signin_return::Catcher::default()))
        .setup(move |app| {
            desks.attach(app.handle().clone());
            browser::install(app.handle(), &browser_desk, port);
            #[cfg(target_os = "macos")]
            {
                install_menu(app)?;
                notify::install(app.handle());
            }
            app.manage(DeskScript(script));
            desk_window(app.handle(), "main", None)?;
            install_tray(app)?;
            updater::start(app.handle().clone());
            {
                let app = app.handle().clone();
                instance.answer(move || {
                    // Shown on the main thread, and said only once it was: a
                    // desk on its way out never runs this, and the launch that
                    // asked waits for the room instead.
                    let (shown, done) = std::sync::mpsc::channel();
                    let handle = app.clone();
                    app.run_on_main_thread(move || {
                        show_main_window(&handle);
                        let _ = shown.send(());
                    })
                    .is_ok()
                        && done.recv_timeout(std::time::Duration::from_secs(2)).is_ok()
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|error| format!("the window could not be set up: {error}"))?
        .run(|app, event| {
            // Quitting, and the updater's restart, end the process without
            // dropping the desk, so no agent's driver gets to kill its child.
            // A launcher that ignores its closed stdin would be left running
            // under pid 1, so every agent's process group is killed here.
            if matches!(event, tauri::RunEvent::Exit) {
                hotline_core::driver::acp::end_every_agent();
            }
            #[cfg(target_os = "macos")]
            {
                // A dock click of a running app with no visible window is Reopen,
                // not a new launch; without this the icon bounces and nothing
                // appears.
                if let tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                } = event
                {
                    show_main_window(app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
    Ok(())
}
