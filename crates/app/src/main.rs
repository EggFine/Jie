#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod cli;
mod platform;
mod store;

fn main() {
    #[cfg(windows)]
    platform::win::attach_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => return print!("{}", cli::HELP),
        Some("-V" | "--version") => return println!("jie {}", env!("CARGO_PKG_VERSION")),
        Some("--apart") => return app::apart::serve(&args[1..]),
        #[cfg(target_os = "linux")]
        Some("--serve-clipboard") => return platform::linux::serve_clipboard(),
        _ => {}
    }
    let ask = match cli::parse(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("jie: {e}\n\n{}", cli::HELP);
            std::process::exit(2);
        }
    };
    // A running Jie is faster than a new one: everything is loaded already. But whoever
    // names a file waits for it, so that is done here.
    let forward = if args.is_empty() { vec!["open".into()] } else { cli::absolute(args.clone()) };
    if ask.out.is_none() && platform::send_to_running(&forward) {
        return;
    }
    if ask.quit || ask.solid || ask.unpin {
        return;
    }
    let resident = args.is_empty();
    if let Err(e) = platform::run(ask, resident) {
        eprintln!("jie: {e}");
        std::process::exit(1);
    }
}
