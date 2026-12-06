//! The native window: the system web view with the interface, menus, file dialogs, files opened from the Finder.
use crate::{client, server};
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use serde_json::{json, Value};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

enum Msg {
    Ipc(Value),
    Menu(String),
}

fn menu() -> Menu {
    let m = Menu::new();
    let item = |id: &str, t: &str, k: Option<(Modifiers, Code)>| {
        MenuItem::with_id(id, t, true, k.map(|(m, c)| Accelerator::new(Some(m), c)))
    };
    let cmd = if cfg!(target_os = "macos") {
        Modifiers::SUPER
    } else {
        Modifiers::CONTROL
    };
    let app = Submenu::new("Tenon", true);
    let _ = app.append_items(&[
        &PredefinedMenuItem::about(
            None,
            Some(muda::AboutMetadata {
                name: Some("Tenon".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                comments: Some("A light CAD for people and AI agents".into()),
                ..Default::default()
            }),
        ),
        &PredefinedMenuItem::separator(),
        &item("settings", "Settings…", Some((cmd, Code::Comma))),
        &item("agents", "Connect an AI Agent…", None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(None),
        &PredefinedMenuItem::hide_others(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::quit(None),
    ]);
    let file = Submenu::new("File", true);
    let _ = file.append_items(&[
        &item("new", "New", Some((cmd, Code::KeyN))),
        &item("open", "Open…", Some((cmd, Code::KeyO))),
        &PredefinedMenuItem::separator(),
        &item("save", "Save", Some((cmd, Code::KeyS))),
        &item(
            "save_as",
            "Save As…",
            Some((cmd | Modifiers::SHIFT, Code::KeyS)),
        ),
        &PredefinedMenuItem::separator(),
        &item("import", "Import…", Some((cmd, Code::KeyI))),
        &item("export", "Export…", Some((cmd, Code::KeyE))),
        &item("share", "Share…", None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::close_window(None),
    ]);
    // the predefined entries make copy and paste work in text fields
    let edit = Submenu::new("Edit", true);
    let _ = edit.append_items(&[
        &item("undo", "Undo", Some((cmd, Code::KeyZ))),
        &item("redo", "Redo", Some((cmd | Modifiers::SHIFT, Code::KeyZ))),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::cut(None),
        &PredefinedMenuItem::copy(None),
        &PredefinedMenuItem::paste(None),
        &PredefinedMenuItem::select_all(None),
    ]);
    let view = Submenu::new("View", true);
    let _ = view.append_items(&[
        &item("fit", "Fit", Some((cmd, Code::Digit0))),
        &item("palette", "Commands…", Some((cmd, Code::KeyK))),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::fullscreen(None),
    ]);
    let win = Submenu::new("Window", true);
    let _ = win.append_items(&[
        &PredefinedMenuItem::minimize(None),
        &PredefinedMenuItem::maximize(None),
    ]);
    let help = Submenu::new("Help", true);
    let _ = help.append_items(&[&item("show_logs", "Show Logs", None)]);
    let _ = m.append_items(&[&app, &file, &edit, &view, &win, &help]);
    m
}

pub fn run(file: Option<String>) -> Result<(), String> {
    tenon_core::log::window_opened();
    let rt = crate::runtime();
    // a server started by an agent keeps running; the window then shows its documents
    let own = match client::running() {
        Some(_) => None,
        None => Some(rt.block_on(server::start(7717))?),
    };
    let url = match (&own, client::running()) {
        (Some(s), _) => s.url(),
        (None, Some((p, t))) => format!("http://127.0.0.1:{p}/?t={t}"),
        _ => return Err("the server is gone".into()),
    };
    let ev = EventLoopBuilder::<Msg>::with_user_event().build();
    let px = ev.create_proxy();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        drop(px.send_event(Msg::Menu(e.id.0)))
    }));
    let menu = menu();
    #[cfg(target_os = "macos")]
    menu.init_for_nsapp();

    let size: Vec<f64> = crate::settings::load()["window"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
        .unwrap_or_default();
    let mut b = WindowBuilder::new()
        .with_title("Tenon")
        .with_min_inner_size(LogicalSize::new(860.0, 560.0))
        .with_inner_size(if size.len() == 4 {
            LogicalSize::new(size[2].max(860.0), size[3].max(560.0))
        } else {
            LogicalSize::new(1360.0, 860.0)
        });
    if size.len() == 4 {
        b = b.with_position(LogicalPosition::new(size[0], size[1]));
    }
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::WindowBuilderExtMacOS;
        b = b
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_traffic_light_inset(tao::dpi::LogicalPosition::new(14.0, 19.0));
    }
    let win = b.build(&ev).map_err(|e| e.to_string())?;
    let px = ev.create_proxy();
    let home = url.split("/?").next().unwrap_or("").to_string();
    let view = WebViewBuilder::new()
        .with_url(&url)
        .with_accept_first_mouse(true)
        .with_devtools(std::env::var("TENON_DEVTOOLS").is_ok())
        .with_ipc_handler(move |r| {
            if let Ok(v) = serde_json::from_str(r.body()) {
                let _ = px.send_event(Msg::Ipc(v));
            }
        })
        // the window shows the interface and nothing else; a report of a problem goes to the browser
        .with_navigation_handler(move |u| {
            if u.starts_with(crate::ISSUES) {
                let open = if cfg!(target_os = "macos") {
                    "open"
                } else if cfg!(windows) {
                    "explorer"
                } else {
                    "xdg-open"
                };
                let _ = std::process::Command::new(open).arg(&u).spawn();
                return false;
            }
            u.starts_with(&home) || u == "about:blank"
        });
    #[cfg(not(target_os = "linux"))]
    let view = view.build(&win).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        view.build_gtk(win.default_vbox().unwrap())
            .map_err(|e| e.to_string())?
    };
    let mut pending: Vec<String> = file
        .into_iter()
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut ready = false;
    let _keep = (menu, rt);

    ev.run(move |e, _, flow| {
        *flow = ControlFlow::Wait;
        let js = |s: String| drop(view.evaluate_script(&s));
        match e {
            Event::UserEvent(Msg::Menu(id)) if id == "show_logs" => tenon_core::log::reveal(),
            Event::UserEvent(Msg::Menu(id)) => {
                js(format!("window.__menu&&window.__menu({})", json!(id)))
            }
            Event::UserEvent(Msg::Ipc(v)) => {
                let id = v["id"].as_u64().unwrap_or(0);
                let exts: Vec<String> = v["ext"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                let title = v["title"].as_str().unwrap_or("");
                let r = match v["cmd"].as_str().unwrap_or("") {
                    "ready" => {
                        ready = true;
                        Value::Null
                    }
                    "open" => json!(rfd::FileDialog::new()
                        .set_title(title)
                        .add_filter("", &exts)
                        .set_parent(&win)
                        .pick_file()),
                    "save" => json!(rfd::FileDialog::new()
                        .set_title(title)
                        .set_file_name(v["name"].as_str().unwrap_or(""))
                        .add_filter("", &exts)
                        .set_parent(&win)
                        .save_file()),
                    "drag" => {
                        let _ = win.drag_window();
                        Value::Null
                    }
                    "zoom" => {
                        win.set_maximized(!win.is_maximized());
                        Value::Null
                    }
                    _ => Value::Null,
                };
                js(format!("window.__native({id},{r})"));
                if ready {
                    for f in pending.drain(..) {
                        js(format!("window.__open({})", json!(f)));
                    }
                }
            }
            Event::Opened { urls } => {
                for u in urls {
                    if let Ok(p) = u.to_file_path() {
                        let p = p.to_string_lossy().into_owned();
                        if ready {
                            js(format!("window.__open({})", json!(p)))
                        } else {
                            pending.push(p)
                        }
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            Event::LoopDestroyed => {
                let s = win.scale_factor();
                let (p, z) = (
                    win.outer_position()
                        .unwrap_or_default()
                        .to_logical::<f64>(s),
                    win.inner_size().to_logical::<f64>(s),
                );
                let _ = crate::settings::save(&json!({"window": [p.x, p.y, z.width, z.height]}));
                if let Some(s) = &own {
                    s.stop();
                }
                tenon_core::log::window_closed();
            }
            _ => {}
        }
    })
}
