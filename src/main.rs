//! QODA - QO-100 DATV receiver.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod decoder;
mod i18n;
mod logo;
mod sdr;
mod settings;
mod stations;

use eframe::egui;

/// Pixel size of the window icon.
const ICON_SIZE: usize = 64;

/// In the packaged build the SoapySDR modules are in the `lib/SoapySDR/modules0.8`
/// folder next to the program. SoapySDR searches for modules relative to its root,
/// so the root is set to the program's folder; this also avoids clashing with the
/// modules of an installed PothosSDR. Left alone if the folder is missing (development).
fn use_bundled_soapy_modules() {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return };
    if dir.join("lib").join("SoapySDR").join("modules0.8").is_dir() {
        // Set while there are no other threads yet.
        unsafe { std::env::set_var("SOAPY_SDR_ROOT", &dir) };
    }
}

/// Without the bundled modules, those of the installed PothosSDR are used. Other radio programs
/// (SatDump, WSJT-X...) put DLLs with the same names in PATH; if these come first, the modules get
/// the wrong ones and do not load. So the folder of the SoapySDR.dll in use goes to the front.
/// Also keeps Windows from showing a dialog for every module that cannot be loaded.
#[cfg(windows)]
fn prefer_soapy_dlls() {
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetErrorMode(mode: u32) -> u32;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    }
    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
    let dll: Vec<u16> = std::ffi::OsStr::new("SoapySDR.dll").encode_wide().chain([0]).collect();
    let mut name = [0u16; 1024];
    let length = unsafe {
        SetErrorMode(SetErrorMode(0) | SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
        let module = GetModuleHandleW(dll.as_ptr());
        if module.is_null() { 0 } else { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize }
    };
    let file = std::path::PathBuf::from(OsString::from_wide(&name[..length]));
    let Some(folder) = file.parent().filter(|f| f.is_absolute()) else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let first = sdrplay_api_folder().into_iter().chain([folder.to_path_buf()]);
    if let Ok(path) = std::env::join_paths(first.chain(std::env::split_paths(&path))) {
        // Set while there are no other threads yet.
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// The folder of `sdrplay_api.dll`. SDRplay's own installer brings it, together with the service
/// it talks to, and does not add it to PATH; without it the sdrplay module cannot be loaded.
#[cfg(windows)]
fn sdrplay_api_folder() -> Option<std::path::PathBuf> {
    let programs = std::env::var_os("ProgramFiles")?;
    let folder = std::path::Path::new(&programs).join("SDRplay").join("API").join("x64");
    folder.join("sdrplay_api.dll").is_file().then_some(folder)
}

/// Under WSL, the WSLg Wayland compositor drops the connection when the window is resized,
/// which closes the program. Its X11 server (XWayland) does not, so Wayland is skipped there.
fn prefer_x11_under_wsl() {
    if cfg!(target_os = "linux") && std::env::var_os("WSL_DISTRO_NAME").is_some() && std::env::var_os("DISPLAY").is_some() {
        // Set while there are no other threads yet.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
}

/// `qoda --diagnose`: checks the installation and writes the result to standard output
/// (e.g. `qoda.exe --diagnose > diag.txt`).
fn diagnose() {
    println!("QODA {}", env!("CARGO_PKG_VERSION"));
    println!("SOAPY_SDR_ROOT = {:?}", std::env::var_os("SOAPY_SDR_ROOT"));
    let (paths, modules) = sdr::soapy_modules();
    println!("SoapySDR search paths: {paths:?}");
    for (path, result) in modules {
        println!("  module {path}: {result}");
    }
    #[cfg(windows)]
    println!("SDRplay API: {}", sdrplay_api_folder().map_or("not installed".into(), |f| f.display().to_string()));
    let devices = sdr::list_devices();
    println!("SoapySDR devices: {}", devices.len());
    for d in devices {
        println!("  {:?} | {} | {}", d.kind, d.label, d.args);
    }
    println!("libiio: {:?}", qoda::iio::library_status());
    for tool in ["ffmpeg", "ffplay"] {
        println!("{tool}: {:?}", decoder::find_ffmpeg_tool(tool));
    }
}

const USAGE: &str = "usage: qoda [--start] [--watch <MHz>] [--all] [recording.sigmf-meta]
  --start        start the receiver used last
  --watch <MHz>  start it and watch the broadcast at this frequency, e.g. 10491.5
  --all          start it and show all broadcasts in the spectrum at once
  recording      play a SigMF IQ recording as if it were being received
  --diagnose     check the installation";

fn parse_arguments(args: impl Iterator<Item = String>) -> Result<app::Launch, String> {
    let mut launch = app::Launch::default();
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--start" => launch.start = true,
            "--all" => launch.all = true,
            "--watch" => {
                let mhz = args.next().and_then(|v| v.parse().ok()).filter(|m: &f64| m.is_finite() && *m > 0.0);
                launch.watch = Some(mhz.ok_or("--watch needs a frequency in MHz")?);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => launch.play = Some(a.into()),
        }
    }
    Ok(launch)
}

fn main() -> eframe::Result {
    #[cfg(windows)]
    prefer_soapy_dlls();
    use_bundled_soapy_modules();
    prefer_x11_under_wsl();
    if std::env::args().any(|a| a == "--diagnose") {
        diagnose();
        return Ok(());
    }
    let launch = match parse_arguments(std::env::args().skip(1)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let icon = egui::IconData { rgba: logo::rgba(ICON_SIZE), width: ICON_SIZE as u32, height: ICON_SIZE as u32 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("QODA - QO-100 DATV")
            .with_inner_size([1440.0, 940.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("QODA", options, Box::new(|cc| Ok(Box::new(app::QodaApp::new(cc, launch)))))
}
