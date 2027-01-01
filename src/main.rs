#![windows_subsystem = "windows"]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = match a.get(1).map(String::as_str) {
        Some("service") => findr_core::service::service(&a[2]),
        Some("install") => findr_core::service::install(&a[2]),
        Some("uninstall") => findr_core::service::uninstall(),
        _ => Ok(()),
    };
    if let Err(e) = r {
        std::process::exit(e.raw_os_error().unwrap_or(1));
    }
}
