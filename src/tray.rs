//! Tray icon and menu (macOS menu bar / Windows notification area).

use crate::{autostart, certs, config, config::Config, server, ui};
use anyhow::Result;
use std::path::{Path, PathBuf};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};

enum UserEvent {
    Menu(MenuEvent),
    ServerStopped(String),
}

pub fn run(path: PathBuf, custom_config: bool) -> Result<()> {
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
    let cfg = Config::load(&path)?;
    let proxy = event_loop.create_proxy();
    rt.spawn(async move {
        if let Err(e) = server::run(cfg, path).await {
            tracing::error!("{e:#}");
            let _ = proxy.send_event(UserEvent::ServerStopped(format!("{e:#}")));
        }
    });

    let status = MenuItem::new("● Running", false, None);
    let sites = MenuItem::new("My sites...", true, None);
    let auto = CheckMenuItem::new("Start at login", true, autostart::is_enabled(), None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &status,
        &PredefinedMenuItem::separator(),
        &sites,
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
                let built = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.take().expect("runs once")))
                    .with_tooltip("YaziVer")
                    .with_icon(icon())
                    .with_icon_as_template(true)
                    .build();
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
            Event::UserEvent(UserEvent::ServerStopped(e)) => {
                status.set_text(format!("○ Not running: {}", e.chars().take(90).collect::<String>()));
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                let open = |tab: &str| open_browser(&format!("{base}#{token}:{tab}"));
                if e.id == sites.id() {
                    open("sites");
                } else if e.id == auto.id() {
                    if let Err(err) = autostart::set(auto.is_checked()) {
                        tracing::error!("{err:#}");
                    }
                    auto.set_checked(autostart::is_enabled());
                } else if e.id == quit.id() {
                    tray.take();
                    *flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    })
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
