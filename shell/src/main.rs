//! The desktop of Yurt OS: bar, panels, lock screen and its own apps, in one program.
mod apps;
mod bus;
mod clip;
mod config;
mod control;
mod draw;
mod files;
mod icons;
mod install;
mod lang;
mod lock;
mod modules;
mod motion;
mod night;
mod settings;
mod shell;
mod sleep;
mod store;
mod system;
mod tasks;
mod updates;
mod wallpaper;
mod wifi;
mod window;
mod windows;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = if args.is_empty() { shell::run() } else { control::run(&args) };
    if let Err(e) = r {
        eprintln!("yurt-shell: {e}");
        std::process::exit(1);
    }
}
