//! Tenon: one program that is the window, the server for agents, the command line and the sync relay.
/// Where people report problems; the window lets only this page out to the browser.
#[allow(dead_code)]
pub const ISSUES: &str = "https://github.com/c1paa/cad/issues/new";
mod client;
#[cfg(feature = "gui")]
mod gui;
mod mcp;
mod onshape;
mod server;
mod settings;
mod sync;
mod view;

use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;

const HELP: &str = "Tenon CAD

  tenon [file.tenon]            open the application
  tenon mcp [--name NAME]       MCP server on stdin/stdout for AI agents
  tenon setup                   show how to connect Claude and other agents
  tenon serve [--port N]        run without a window (http://127.0.0.1:7717)
  tenon call TOOL [JSON]        call a tool; pictures are written next to --out FILE
  tenon run FILE.js             run a script that calls tools, see examples/
  tenon tools [TOOL]            list tools, or describe one
  tenon convert IN OUT          import a file and export it in another format
  tenon onshape URL OUT.json    save an Onshape part studio with its features (needs your API keys)
  tenon server [--help]         server for sharing: live collaboration, web view, accounts, catalogue
  tenon logs [N]                where the log is, and its last N lines (crashes and errors)
  tenon version
";

fn runtime() -> tokio::runtime::Runtime {
    // the kernel recurses deeply on big models
    let _ = rayon::ThreadPoolBuilder::new()
        .stack_size(32 << 20)
        .build_global();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .max_blocking_threads(64)
        .thread_stack_size(32 << 20)
        .enable_all()
        .build()
        .expect("runtime")
}

fn main() {
    let a: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn"))
        .collect();
    let opt = |n: &str| {
        a.iter()
            .position(|x| x == n)
            .and_then(|i| a.get(i + 1))
            .cloned()
    };
    let background = a.iter().any(|x| x == "--background");
    use tenon_core::log;
    match a.first().map(|s| s.as_str()) {
        Some("mcp") => log::init("mcp", false),
        Some("serve") => log::init("server", background),
        Some("server" | "sync-server") => log::init("relay", false),
        Some("call" | "run" | "convert" | "onshape") => log::init("cli", false),
        Some(
            "tools" | "setup" | "version" | "--version" | "-V" | "help" | "--help" | "-h" | "logs",
        ) => {}
        _ => log::init("window", true),
    }
    let r: Result<(), String> = match a.first().map(|s| s.as_str()) {
        Some("mcp") => {
            mcp::stdio(opt("--name"));
            Ok(())
        }
        Some("serve") => serve(
            opt("--port").and_then(|p| p.parse().ok()).unwrap_or(7717),
            background,
        ),
        Some("logs") => {
            let p = log::path();
            println!(
                "{}\n",
                log::tail(a.get(1).and_then(|n| n.parse().ok()).unwrap_or(60))
            );
            println!(
                "The log: {}\nOlder ones next to it. Send it with a description of what happened.",
                p.display()
            );
            Ok(())
        }
        Some("call") => call(&a),
        Some("run") => run_script(&a),
        Some("tools") => list(a.get(1)),
        Some("convert") => convert(&a),
        Some("onshape") => fetch_onshape(&a),
        Some("setup") => {
            setup();
            Ok(())
        }
        Some("server" | "sync-server") => {
            let mut o: Vec<String> = a[1..].to_vec();
            // the older form: address and folder without names
            if o.first()
                .is_some_and(|x| x.contains(':') && !x.starts_with("--"))
            {
                let dir = o.get(1).filter(|x| !x.starts_with("--")).cloned();
                o.drain(..if dir.is_some() { 2 } else { 1 });
                let addr = a[1].clone();
                o.extend(["--listen".into(), addr]);
                o.extend(dir.into_iter().flat_map(|d| ["--data".to_string(), d]));
            }
            tenon_relay::command(o)
        }
        Some("version" | "--version" | "-V") => {
            println!("Tenon {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("help" | "--help" | "-h") => {
            print!("{HELP}");
            Ok(())
        }
        Some(f) if !std::path::Path::new(f).exists() => {
            Err(format!("unknown command or file '{f}'\n\n{HELP}"))
        }
        f => window(f.map(String::from)),
    };
    if let Err(e) = r {
        log::error(&e);
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(feature = "gui")]
fn window(file: Option<String>) -> Result<(), String> {
    gui::run(file)
}
#[cfg(not(feature = "gui"))]
fn window(_: Option<String>) -> Result<(), String> {
    Err("this build has no window; use 'tenon serve' and open the printed address".into())
}

fn serve(port: u16, background: bool) -> Result<(), String> {
    if let Some((p, t)) = client::running() {
        println!("Tenon is already running: http://127.0.0.1:{p}/?t={t}");
        return Ok(());
    }
    let rt = runtime();
    rt.block_on(async {
        let s = server::start(port).await?;
        println!("Tenon is running\n  interface  {}\n  MCP        http://127.0.0.1:{}/mcp", s.url(), s.port);
        #[cfg(unix)]
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| e.to_string())?;
        loop {
            #[cfg(unix)]
            let t = term.recv();
            #[cfg(not(unix))]
            let t = std::future::pending::<Option<()>>();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = t => break,
                _ = tokio::time::sleep(Duration::from_secs(20)) => if background && s.idle() > Duration::from_secs(1800) { break },
            }
        }
        s.stop();
        tenon_core::log::info("the server stopped");
        Ok(())
    })
}

fn call(a: &[String]) -> Result<(), String> {
    let n = a.get(1).ok_or("which tool? See 'tenon tools'")?;
    let t = a
        .get(2)
        .filter(|x| !x.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "{}".into());
    let t = if t == "-" {
        std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
    } else if let Some(f) = t.strip_prefix('@') {
        std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?
    } else {
        t
    };
    let v: Value =
        serde_json::from_str(&t).map_err(|e| format!("the arguments are not valid JSON: {e}"))?;
    let r = client::tool(n, &v)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&r["value"]).unwrap_or_default()
    );
    let out = a
        .iter()
        .position(|x| x == "--out")
        .and_then(|i| a.get(i + 1));
    for (i, p) in r["images"].as_array().into_iter().flatten().enumerate() {
        let f = match out {
            Some(o) if i == 0 => o.clone(),
            Some(o) => format!("{}-{}.png", o.trim_end_matches(".png"), i + 1),
            None => std::env::temp_dir()
                .join(format!("tenon-{}-{}.png", std::process::id(), i + 1))
                .to_string_lossy()
                .into_owned(),
        };
        std::fs::write(
            &f,
            base64::engine::general_purpose::STANDARD
                .decode(p.as_str().unwrap_or(""))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("{f}: {e}"))?;
        eprintln!("picture: {f}");
    }
    Ok(())
}

/// A script file, the same language as the tool `script`.
fn run_script(a: &[String]) -> Result<(), String> {
    let f = a.get(1).ok_or("run FILE.js")?;
    let code = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
    let r = client::tool("script", &json!({"code": code, "timeout_s": 600}))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&r["value"]).unwrap_or_default()
    );
    Ok(())
}

fn list(n: Option<&String>) -> Result<(), String> {
    for t in tenon_core::tools::all() {
        match n {
            None => println!(
                "{:<20} {}",
                t.name,
                t.doc
                    .split(". ")
                    .next()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("")
            ),
            Some(n) if n == t.name => println!(
                "{}\n\n{}\n\n{}",
                t.name,
                t.doc,
                serde_json::to_string_pretty(&tenon_core::tools::schema(t)).unwrap_or_default()
            ),
            _ => {}
        }
    }
    Ok(())
}

/// Works without a running server, so that build scripts can use it.
fn convert(a: &[String]) -> Result<(), String> {
    let (i, o) = (
        a.get(1).ok_or("convert IN OUT")?,
        a.get(2).ok_or("convert IN OUT")?,
    );
    let _ = rayon::ThreadPoolBuilder::new()
        .stack_size(32 << 20)
        .build_global();
    let dir = std::env::temp_dir().join(format!("tenon-convert-{}", std::process::id()));
    let _ = tenon_core::publish::PAGE.set(tenon_relay::web::standalone());
    let e = tenon_core::engine::Engine::new(dir.clone());
    let s = tenon_core::tools::Session::new("convert");
    let run = |n: &str, v: Value| tenon_core::tools::call(&e, &s, n, &v).map(|r| r.value);
    let r = (|| -> Result<Value, String> {
        let r = if i.ends_with(".tenon") {
            run("doc_open", json!({"path": i}))?
        } else {
            run("import_file", json!({"path": i, "new_doc": true}))?
        };
        if o.ends_with(".tenon") {
            run("doc_save", json!({"path": o, "overwrite": true}))?
        } else {
            run("export_file", json!({"path": o}))?
        };
        Ok(r)
    })();
    let _ = std::fs::remove_dir_all(dir);
    println!("{}", serde_json::to_string_pretty(&r?).unwrap_or_default());
    Ok(())
}

fn fetch_onshape(a: &[String]) -> Result<(), String> {
    let (u, o) = (
        a.get(1).ok_or("onshape URL OUT.json")?,
        a.get(2).ok_or("onshape URL OUT.json")?,
    );
    let v = onshape::fetch(u, &onshape::Keys::find()?)?;
    std::fs::write(o, v.to_string()).map_err(|e| format!("{o}: {e}"))?;
    println!(
        "{} features saved to {o}. Import the file in Tenon, or run: tenon convert {o} model.tenon",
        v["features"].as_array().map_or(0, |f| f.len())
    );
    Ok(())
}

fn setup() {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "tenon".into());
    println!("Claude Code:\n  claude mcp add --scope user tenon -- \"{exe}\" mcp\n\nClaude Desktop, Cursor and others (mcpServers in their settings):\n{}\n\nClients that speak HTTP, while Tenon is running:\n  http://127.0.0.1:7717/mcp\n\nGive every agent its own name with '--name' to see in the history who did what.", serde_json::to_string_pretty(&json!({"mcpServers": {"tenon": {"command": exe, "args": ["mcp"]}}})).unwrap_or_default());
}
