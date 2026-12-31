//! The desktop of Yurt OS: bar, panels, lock screen and its own apps, in one program.
mod apps;
mod bluetooth;
mod bus;
mod calc;
mod clip;
mod config;
mod control;
mod controllers;
mod draw;
mod files;
mod find;
mod flathub;
mod ground;
mod icons;
mod install;
mod lang;
mod lock;
mod modules;
mod motion;
mod night;
mod phone;
mod printers;
mod settings;
mod share;
mod shell;
mod sleep;
mod storage;
mod storage_page;
mod store;
mod system;
mod tasks;
mod updates;
mod text;
mod todo;
mod view;
mod wallpaper;
mod wifi;
mod window;
mod windows;

fn main() {
    // Debian keeps games apart, and only a login shell knows
    let path = std::env::var("PATH").unwrap_or("/usr/local/bin:/usr/bin:/bin".into());
    if !path.split(':').any(|p| p == "/usr/games") {
        // SAFETY: nothing else runs yet that could read the environment
        unsafe { std::env::set_var("PATH", path + ":/usr/local/games:/usr/games") };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = if args.is_empty() { shell::run() } else { control::run(&args) };
    if let Err(e) = r {
        eprintln!("yurt-shell: {e}");
        std::process::exit(1);
    }
}
