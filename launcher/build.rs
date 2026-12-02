use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for asset in [
        "assets/miamivice.ico",
        "assets/logo.png",
        "assets/github_icon.png",
        "assets/bg_miami.gif",
        "assets/tommy_scooter.png",
        "assets/palms_bg.png",
        "assets/ui_regular.ttf",
        "assets/ui_bold.ttf",
        "assets/vc_script.ttf",
        "assets/play_vice.otf",
        "bundle/MiamiVice-win64.zip",
    ] {
        println!("cargo:rerun-if-changed={asset}");
    }

    println!("cargo:rustc-check-cfg=cfg(has_embedded_icon)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_logo)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_github_icon)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_bg_gif)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_tommy)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_palms)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_fonts)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_play_font)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_bundle)");

    if Path::new("bundle/MiamiVice-win64.zip").is_file() {
        println!("cargo:rustc-cfg=has_embedded_bundle");
    }

    if Path::new("assets/logo.png").is_file() {
        println!("cargo:rustc-cfg=has_embedded_logo");
    }
    if Path::new("assets/github_icon.png").is_file() {
        println!("cargo:rustc-cfg=has_embedded_github_icon");
    }
    if Path::new("assets/bg_miami.gif").is_file() {
        println!("cargo:rustc-cfg=has_embedded_bg_gif");
    }
    if Path::new("assets/tommy_scooter.png").is_file() {
        println!("cargo:rustc-cfg=has_embedded_tommy");
    }
    if Path::new("assets/palms_bg.png").is_file() {
        println!("cargo:rustc-cfg=has_embedded_palms");
    }
    if Path::new("assets/ui_regular.ttf").is_file()
        && Path::new("assets/ui_bold.ttf").is_file()
        && Path::new("assets/vc_script.ttf").is_file()
    {
        println!("cargo:rustc-cfg=has_embedded_fonts");
    }
    if Path::new("assets/play_vice.otf").is_file() {
        println!("cargo:rustc-cfg=has_embedded_play_font");
    }
    if Path::new("assets/miamivice.ico").is_file() {
        println!("cargo:rustc-cfg=has_embedded_icon");
        if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("assets/miamivice.ico");
            res.set("ProductName", "MiamiVice Launcher");
            res.set("FileDescription", "MiamiVice Unified PC Runtime Launcher");
            res.set("ProductVersion", "1.0.4");
            res.set("FileVersion", "1.0.1");
            if let Err(err) = res.compile() {
                println!("cargo:warning=winres icon embed failed: {err}");
            }
        }
    }
}
