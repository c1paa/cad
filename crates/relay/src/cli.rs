//! Command line of the server.
use crate::{access::Accounts, room::Config, web};

const HELP: &str =
    "Tenon server: shared documents, web view, accounts, catalogue of custom features

  tenon-server [--listen ADDR] [--data DIR] [--open] [--secret WORD]
      default: 0.0.0.0:7719, ./tenon-data
      --open     anybody may put documents here; otherwise people sign in
      --secret   this word also allows it, for scripts
  tenon-server invite [--admin] [--data DIR]     print an invitation for one new account
  tenon-server remove NAME [--data DIR]          remove an account

The same settings as variables: TENON_LISTEN, TENON_DATA, TENON_OPEN=1, TENON_SECRET
";

/// The command line of the server, also reachable as `tenon server`.
pub fn command(a: Vec<String>) -> Result<(), String> {
    let opt = |n: &str, env: &str, d: &str| {
        a.iter()
            .position(|x| x == n)
            .and_then(|i| a.get(i + 1).cloned())
            .or_else(|| std::env::var(env).ok().filter(|v| !v.is_empty()))
            .unwrap_or_else(|| d.into())
    };
    let dir: std::path::PathBuf = opt("--data", "TENON_DATA", "tenon-data").into();
    match a.first().map(|s| s.as_str()) {
        Some("help" | "--help" | "-h") => print!("{HELP}"),
        Some("invite") => {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            println!(
                "Open this on your server within a week: /#join={}",
                Accounts::open(&dir).invite(a.iter().any(|x| x == "--admin"))?
            );
        }
        Some("remove") => Accounts::open(&dir).remove(a.get(1).ok_or("whose account?")?)?,
        _ => {
            let cfg = Config {
                data: Some(dir),
                open: a.iter().any(|x| x == "--open")
                    || std::env::var("TENON_OPEN").is_ok_and(|v| v == "1"),
                secret: opt("--secret", "TENON_SECRET", ""),
            };
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            rt.block_on(web::serve(
                &opt("--listen", "TENON_LISTEN", "0.0.0.0:7719"),
                cfg,
            ))?;
        }
    }
    Ok(())
}
