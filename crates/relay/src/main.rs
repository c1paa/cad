//! `tenon-server`: the small program for a machine on the internet.
fn main() {
    if let Err(e) = tenon_relay::command(std::env::args().skip(1).collect()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
