mod commands;
mod config;
mod features;
mod icons;
mod inject;
mod redact;
mod state;
mod urls;

use tauri::Manager;

use config::Config;
use state::AppState;

pub fn run() {
    let context = tauri::generate_context!();

    // Before the builder: a pending reset deletes files that the log and window
    // state plugins open during their setup. See features::reset.
    features::reset::take_pending(&context.config().identifier);

    let mut builder = tauri::Builder::default();

    // Must be registered first so a second launch is short-circuited before it
    // does any work. Ported from electron src/main/features/singleInstance.ts.
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            // Start into the tray, not into a window thrown at the user
            // mid-login. `--hidden` is honoured in setup below.
            Some(vec!["--hidden"]),
        ));

        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch normally just means "show me the window".
            //
            // In a debug build it doubles as a remote control, because the
            // plugin hands us the new process's argv: `google-chat-tauri
            // --test-notification` fires one without needing the tray menu,
            // which makes the notification path scriptable.
            // Same trick for the reset path, which otherwise needs a human to
            // answer a modal: `google-chat-tauri --test-reset`.
            #[cfg(debug_assertions)]
            if argv.iter().any(|a| a == "--test-reset") {
                features::reset::perform(app);
                return;
            }

            #[cfg(debug_assertions)]
            if argv.iter().any(|a| a == "--test-notification") {
                features::notifications::show_test_from_page(app);
                return;
            }

            // The update check normally waits half a minute and then twelve
            // hours; this runs one immediately, dialog and all.
            #[cfg(debug_assertions)]
            if argv.iter().any(|a| a == "--test-update-check") {
                features::updates::check_now(app);
                return;
            }

            // The menu item this stands in for cannot be clicked from a
            // script, and neither can the dialog it raises. The grant is also
            // the one thing here with a timer long enough to be worth
            // shortening:
            // `GOOGLE_CHAT_LINK_GRANT_SECS=10 ... --test-links-in-app`.
            #[cfg(debug_assertions)]
            if argv.iter().any(|a| a == "--test-links-in-app") {
                features::external_links::toggle_without_asking(app);
                return;
            }

            // Clicking the popup itself cannot be scripted, so this stands in
            // for it: `google-chat-tauri --test-activation`.
            #[cfg(debug_assertions)]
            if argv.iter().any(|a| a == "--test-activation") {
                features::notifications::activate_last(app);
                return;
            }
            let _ = &argv;

            features::window::show_and_focus(app);
        }));
    }

    // Only macOS/Windows use the plugin; Linux talks to notify-rust directly,
    // which keeps it in charge of the threads a click costs. Windows hears
    // clicks through the plugin. See features::notifications.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        builder = builder.plugin(tauri_plugin_notification::init());
    }

    builder
        .plugin(
            // Without this, every diagnostic in the app goes to stderr, which
            // is nowhere at all once the app is launched from a desktop menu.
            tauri_plugin_log::Builder::new()
                // `targets`, not two `target` calls: the builder starts with
                // these same two, and adding them again writes every line to
                // each of them twice.
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: None,
                    }),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                ])
                .level(if cfg!(debug_assertions) {
                    log::LevelFilter::Debug
                } else {
                    log::LevelFilter::Info
                })
                // These are chatty and say nothing we need.
                .level_for("tao", log::LevelFilter::Warn)
                .level_for("wry", log::LevelFilter::Warn)
                // Local time, not UTC: the first thing anyone does with a log
                // is line it up against when they saw the problem.
                .timezone_strategy(tauri_plugin_log::TimezoneStrategy::UseLocal)
                .max_file_size(2 * 1024 * 1024)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                // VISIBLE is deliberately excluded: the window starts hidden by
                // design and closes to tray, so persisting visibility would make
                // it start hidden forever.
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::POSITION
                        | tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED
                        | tauri_plugin_window_state::StateFlags::FULLSCREEN,
                )
                .build(),
        )
        .manage(AppState::default())
        .manage(Config::default())
        .invoke_handler(tauri::generate_handler![
            commands::page_log,
            commands::set_unread_count,
            commands::open_external_url,
            commands::show_notification,
            commands::menu_action,
        ])
        .on_menu_event(|app, event| features::app_menu::handle(app, event.id.as_ref()))
        .setup(|app| {
            let handle = app.handle();

            let prefs = config::load(handle);
            app.state::<Config>().update(|p| *p = prefs.clone());

            // `--hidden` is what the autostart entry passes; honour the
            // preference too, so the app can start straight to the tray.
            let hidden = prefs.start_hidden || std::env::args().any(|a| a == "--hidden");

            // Before anything that can fail, so a log from a launch that died
            // still says which machine and build it died on.
            features::diagnostics::log_startup(handle, &prefs, hidden);

            // After the log line above, so a report shows the state before any
            // repair; before the menu, which reads the result for its checkbox.
            features::autostart::reconcile(handle);

            // Before anything can show a notification: the plugin tracks only
            // those shown once a click handler exists.
            #[cfg(target_os = "windows")]
            features::notifications::listen_for_clicks(handle);

            let window = features::window::create(handle)?;

            app.set_menu(features::app_menu::build(handle)?)?;
            // Not fatal: the Linux tray needs a StatusNotifierWatcher on the
            // session bus, which vanilla GNOME and plain X11 panels lack. The
            // window then minimises instead of hiding -- see
            // `close_to_tray::hide`.
            let has_tray = match features::tray::create(handle) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("tray unavailable, closing will minimise instead: {e}");
                    false
                }
            };
            features::close_to_tray::attach(&window);

            // Something to click that brings the window back: a tray icon that
            // is both built and on screen. Hiding the menu bar icon (macOS)
            // leaves the Dock, but a window that never opened has nothing to
            // reactivate, so that case starts shown too.
            let has_tray = has_tray && features::tray::wanted(&prefs);

            // Windows dispatches menu accelerators from tao's message loop,
            // which never sees a key while the webview has focus. Quit and
            // close-to-tray are asked of WebView2 directly instead; the rest of
            // the table is served by chat.js. See `features::accelerators`.
            #[cfg(target_os = "windows")]
            features::accelerators::install(&window);

            // WebKitGTK's spell checker is off by default and Tauri has no
            // setting for it. See `features::spellcheck`.
            #[cfg(target_os = "linux")]
            features::spellcheck::install(&window);

            if prefs.zoom != 1.0 {
                let _ = window.set_zoom(prefs.zoom);
            }

            // Starting hidden with no tray would leave nothing to click.
            if !hidden || !has_tray {
                window.show()?;
            }

            // Both run on their own threads and return immediately: a probe
            // that waits out a slow wifi association, and a check that sleeps
            // between the twice-daily ones.
            features::connectivity::check_at_startup(handle);
            features::updates::start(handle);

            Ok(())
        })
        .run(context)
        .expect("error while running tauri application");
}
