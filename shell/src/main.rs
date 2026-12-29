//! The bar and pill of Yurt OS.
mod apps;
mod bus;
mod config;
mod control;
mod draw;
mod icons;
mod lang;
mod lock;
mod motion;
mod night;
mod shell;
mod system;
mod wifi;
mod windows;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = if args.is_empty() { shell::run() } else { control::run(&args) };
    if let Err(e) = r {
        eprintln!("yurt-shell: {e}");
        std::process::exit(1);
    }
}
