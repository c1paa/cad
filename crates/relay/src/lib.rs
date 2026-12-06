//! Sharing of documents, without a geometry kernel: the same code runs in the application and in the server.
pub mod access;
pub mod catalog;
mod cli;
pub mod room;
pub mod web;
pub use cli::command;

pub fn write_atomic(p: &std::path::Path, data: &[u8]) -> Result<(), String> {
    let t = p.with_extension(format!("tmp{}", tenon_doc::doc::rand_id(6)));
    std::fs::write(&t, data)
        .and_then(|_| std::fs::rename(&t, p))
        .map_err(|e| {
            let _ = std::fs::remove_file(&t);
            format!("{}: {e}", p.display())
        })
}
