//! `prismglas-fansvc.exe`: Windows service `PrismglasFan` (LocalSystem) that keeps the fan control running without the app.
//!   install     (elevated) copy exe + `pawnio-modules` to `%ProgramFiles%\Prismglas`, create/update the service, start it
//!   uninstall   (elevated) stop, delete the service and both folders
//!   run         called by the service manager
//! Exit code 0 = ok, 1 = failed (text in `%ProgramFiles%\Prismglas\install.log`).
//! The service only loads code and modules from the admin-only install folder; the state (`fans.json`, `originals.txt`)
//! lives in `%ProgramData%\Prismglas` (SYSTEM and Administrators write, Users read). The app talks to it through the pipe
//! `\\.\pipe\PrismglasFan` (`prismglas_fan::proto`).
#![windows_subsystem = "windows"]

mod install;
mod pipe;
mod svc;

fn main() {
    let code = match std::env::args().nth(1).as_deref() {
        Some("install") => install::run(install::install),
        Some("uninstall") => install::run(install::uninstall),
        Some("run") => svc::run(),
        _ => 2,
    };
    std::process::exit(code);
}
