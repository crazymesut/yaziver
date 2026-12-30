//! Tray icon and menu (macOS menu bar / Windows notification area).

use crate::{autostart, certs, config, config::Config, i18n, instance, invite, server, ui, update};
use anyhow::Result;
use std::path::{Path, PathBuf};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIconBuilder};

enum UserEvent {
    Menu(MenuEvent),
    ServerStopped(String),
    /// Ctrl+C or SIGTERM: the server has already waited for running jobs.
    ShutDown,
    UpdateAvailable(String),
    /// Result of a check started from the menu: the newer version, if any.
    /// `manual` is true when the user asked for it with "Check now".
    Checked {
        result: Result<Option<String>, String>,
        manual: bool,
    },
}

pub fn run(path: PathBuf, custom_config: bool) -> Result<()> {
    // After an update the previous version may still be ending: do not hand over to it.
    if !update::restarted()
        && Config::load(&path).is_ok_and(|cfg| instance::hand_over(cfg.listen, &path))
    {
        tracing::info!("already running: opened its management page");
        return Ok(());
    }
    let first_run = !custom_config && !path.exists();
    config::write_template(&path)?;
    if first_run {
        first_time_setup(&path);
    }

    let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
    #[allow(unused_mut)]
    let mut event_loop = builder.build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    }));

    let rt = tokio::runtime::Runtime::new()?;
    let (base, token) = rt.block_on(ui::start(path.clone()))?;
    let page = format!("{base}#{token}:sites");
    let sites_page = page.clone();
    instance::set_opener(move || open_browser(&sites_page));
    invite::set_opener(move || open_browser(&page));
    if update::restarted() {
        // Show the user that the update they started has finished.
        open_browser(&format!("{base}#{token}:update"));
    }
    let cfg = Config::load(&path)?;
    let auto_check = cfg.check_updates;
    let config_path = path.clone();
    let check_proxy = event_loop.create_proxy();
    let check = move |manual: bool| {
        let proxy = check_proxy.clone();
        std::thread::spawn(move || {
            let result = update::check_now().map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(UserEvent::Checked { result, manual });
        });
    };
    let proxy = event_loop.create_proxy();
    let update_proxy = event_loop.create_proxy();
    update::spawn_periodic(path.clone(), move |v| {
        let _ = update_proxy.send_event(UserEvent::UpdateAvailable(v));
    });
    rt.spawn(async move {
        let event = match server::run(cfg, path).await {
            Ok(()) => UserEvent::ShutDown,
            Err(e) => {
                tracing::error!("{e:#}");
                UserEvent::ServerStopped(format!("{e:#}"))
            }
        };
        let _ = proxy.send_event(event);
    });

    let text = i18n::Menu::system();
    let status = MenuItem::new(format!("● {}", text.get("running")), false, None);
    let sites = MenuItem::new(text.get("sites"), true, None);
    // One line in the menu, "Updates (v0.4.0)", with the check and its setting inside.
    let updates = Submenu::new(text.get("updates").replace("{}", update::CURRENT), true);
    let check_item = MenuItem::new(text.get("check_updates"), true, None);
    let auto_update = CheckMenuItem::new(text.get("auto_updates"), true, auto_check, None);
    updates.append_items(&[&check_item, &auto_update])?;
    let auto = CheckMenuItem::new(text.get("autostart"), true, autostart::is_enabled(), None);
    let quit = MenuItem::new(text.get("quit"), true, None);
    let update_item = MenuItem::new("", true, None);
    let mut update_shown = false;
    let menu = Menu::new();
    menu.append_items(&[
        &status,
        &PredefinedMenuItem::separator(),
        &sites,
        &updates,
        &PredefinedMenuItem::separator(),
        &auto,
        &quit,
    ])?;

    let mut tray = None;
    let mut menu = Some(menu);
    event_loop.run(move |event, _, flow| {
        let _keep = &rt;
        *flow = ControlFlow::Wait;
        match event {
            // On macOS the icon must be created after the event loop has started.
            Event::NewEvents(StartCause::Init) => {
                let builder = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.take().expect("runs once")))
                    .with_tooltip("YaziVer");
                // macOS draws the icon as a template, so it follows the menu bar's colour.
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(icon());
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(icon());
                let built = builder.build();
                match built {
                    Ok(t) => {
                        tracing::info!("tray icon ready");
                        tray = Some(t);
                    }
                    Err(e) => {
                        tracing::error!("could not create the tray icon: {e}");
                        *flow = ControlFlow::ExitWithCode(1);
                    }
                }
            }
            Event::UserEvent(UserEvent::ShutDown) => {
                tray.take();
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::ServerStopped(e)) => {
                status.set_text(format!(
                    "○ {}",
                    text.get("not_running")
                        .replace("{}", &e.chars().take(90).collect::<String>())
                ));
            }
            Event::UserEvent(UserEvent::UpdateAvailable(v)) => {
                show_newer(&text, &updates, &update_item, &mut update_shown, &v)
            }
            Event::UserEvent(UserEvent::Checked { result, manual }) => {
                check_item.set_enabled(true);
                check_item.set_text(match &result {
                    Ok(None) => {
                        format!("{} ({})", text.get("check_updates"), text.get("up_to_date"))
                    }
                    Err(e) => {
                        tracing::info!("update check: {e}");
                        format!(
                            "{} ({})",
                            text.get("check_updates"),
                            text.get("check_failed")
                        )
                    }
                    Ok(Some(_)) => text.get("check_updates"),
                });
                if let Ok(Some(v)) = result {
                    show_newer(&text, &updates, &update_item, &mut update_shown, &v);
                    if manual {
                        open_browser(&format!("{base}#{token}:update"));
                    }
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                let open = |tab: &str| open_browser(&format!("{base}#{token}:{tab}"));
                // The management page can change this setting too.
                if e.id != auto_update.id() {
                    if let Ok(c) = Config::load(&config_path) {
                        auto_update.set_checked(c.check_updates);
                    }
                }
                if e.id == update_item.id() {
                    open("update");
                } else if e.id == sites.id() {
                    open("sites");
                } else if e.id == check_item.id() {
                    check_item.set_text(text.get("checking"));
                    check_item.set_enabled(false);
                    check(true);
                } else if e.id == auto_update.id() {
                    let on = auto_update.is_checked();
                    match config::set_check_updates(&config_path, on) {
                        Ok(()) if on => check(false),
                        Ok(()) => {}
                        Err(err) => {
                            tracing::error!("{err:#}");
                            auto_update.set_checked(!on);
                        }
                    }
                } else if e.id == auto.id() {
                    if let Err(err) = autostart::set(auto.is_checked()) {
                        tracing::error!("{err:#}");
                    }
                    auto.set_checked(autostart::is_enabled());
                } else if e.id == quit.id() {
                    tray.take();
                    // Let a label or receipt that is being sent finish first.
                    let _ = rt.block_on(server::drain(server::DRAIN_TIMEOUT));
                    *flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    })
}

/// A newer version is known: the submenu's title says so and its first item opens the
/// Updates tab.
fn show_newer(text: &i18n::Menu, updates: &Submenu, item: &MenuItem, shown: &mut bool, v: &str) {
    updates.set_text(text.get("updates_new").replace("{}", v));
    item.set_text(text.get("update").replace("{}", v));
    if !*shown {
        *shown = updates.insert(item, 0).is_ok();
    }
}

/// First launch: certificates, CA trust, start at login. None of these is fatal
/// (ws works without wss).
fn first_time_setup(path: &Path) {
    let result = Config::load(path).and_then(|cfg| {
        let paths = certs::CertPaths::new(&cfg.certs_dir());
        certs::ensure(&paths)?;
        certs::trust_ca(&paths)
    });
    if let Err(e) = result {
        tracing::warn!("certificate setup did not complete: {e:#}");
    }
    if let Err(e) = autostart::set(true) {
        tracing::warn!("could not enable start at login: {e:#}");
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    if let Err(e) = r {
        tracing::error!("could not open the browser: {e}");
    }
}

/// 64x64 raw RGBA generated from assets/icons/icon.png. macOS gets a template
/// (alpha only, tinted by the menu bar); Windows gets the colored icon.
fn icon() -> Icon {
    #[cfg(target_os = "macos")]
    let px: &[u8] = include_bytes!("../assets/icons/tray-template.rgba");
    #[cfg(not(target_os = "macos"))]
    let px: &[u8] = include_bytes!("../assets/icons/tray.rgba");
    Icon::from_rgba(px.to_vec(), 64, 64).expect("valid icon")
}
