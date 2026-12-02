//! `maqam-live` (impl/rust-a): see the library's documentation (`crates/app/src/lib.rs`) for
//! the modules and how to run it.

fn main() {
    // NO_COLOR is ignored (terminal.md 0): it is removed before anything can read it.
    std::env::remove_var("NO_COLOR");
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    std::process::exit(maqam_live::run(&args));
}
