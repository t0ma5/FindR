//! findr                  the window. From outside its place in Program Files it offers to install or update
//! findr --apart          the window, without that offer, and beside one that is open already. For testing
//!                        (with --spanish or --english also in that language)
//! findr --hidden         the same, but it waits for the shortcut
//! findr install USER     copies the program and sets up the service (needs admin rights)
//! findr uninstall        takes both away
//! findr service USER     what Windows starts
//! findr read             looks inside files, started by the window
#![windows_subsystem = "windows"]

mod ui;

use findr_core::{lang, service, setup};
use std::io;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let user = || args.get(1).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput));
    let hidden = args.iter().any(|a| a == "--hidden");
    let result = match args.first().map(String::as_str) {
        Some("service") => user().and_then(|u| service::service(u)),
        Some("install") => user().and_then(|u| service::install(u)),
        Some("uninstall") => setup::remove(),
        Some("read") => {
            findr_core::reader::serve();
            Ok(())
        }
        Some("--hidden") => {
            ui::run(true, false, false);
            Ok(())
        }
        Some("--apart") => {
            for (word, spanish) in [("--spanish", true), ("--english", false)] {
                if args.iter().any(|a| a == word) {
                    lang::choose(spanish);
                }
            }
            ui::run(hidden, false, true);
            Ok(())
        }
        _ => {
            ui::run(false, true, false);
            Ok(())
        }
    };
    if let Err(e) = result {
        std::process::exit(e.raw_os_error().unwrap_or(1));
    }
}
