use std::path::Path;

// --- Build Entry ---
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
        "assets/crim_0.png",
        "assets/crim_1.png",
        "assets/crim_2.png",
        "assets/crim_3.png",
        "assets/crim_4.png",
        "assets/love_0.png",
        "assets/love_1.png",
        "assets/love_2.png",
        "assets/love_3.png",
        "assets/controllers/ps5_base.png",
        "assets/controllers/ps4_base.png",
        "assets/controllers/xb_base.png",
        "assets/controllers/xb360_base.png",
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
    println!("cargo:rustc-check-cfg=cfg(has_embedded_save_icons)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_controllers)");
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
    if (0..5).all(|i| Path::new(&format!("assets/crim_{i}.png")).is_file())
        && (0..4).all(|i| Path::new(&format!("assets/love_{i}.png")).is_file())
    {
        println!("cargo:rustc-cfg=has_embedded_save_icons");
    }
    if ["ps5_base.png", "ps4_base.png", "xb_base.png", "xb360_base.png"]
        .iter()
        .all(|f| Path::new(&format!("assets/controllers/{f}")).is_file())
    {
        println!("cargo:rustc-cfg=has_embedded_controllers");
    }
    if Path::new("assets/miamivice.ico").is_file() {
        println!("cargo:rustc-cfg=has_embedded_icon");
        if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("assets/miamivice.ico");
            res.set("ProductName", "MiamiVice Launcher");
            res.set("FileDescription", "MiamiVice Unified PC Runtime Launcher");
            res.set("ProductVersion", "1.1.801");
            res.set("FileVersion", "1.1.801");
            if let Err(err) = res.compile() {
                println!("cargo:warning=winres icon embed failed: {err}");
            }
        }
    }
}
