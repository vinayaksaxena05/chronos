//! Windows resources:
//!
//! - `chronos.exe` gets `assets/chronos.rc`: the icon Explorer and the taskbar
//!   show, version details (File Properties → Details, from Cargo.toml) and
//!   the application manifest (Windows 10/11, per-monitor DPI, no elevation).
//! - The examples get `examples/desktop_probe.manifest` (Phase 5A research),
//!   which declares Windows 8+ so layered child windows are allowed.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=examples/desktop_probe.manifest");
    for file in ["chronos.rc", "chronos.ico", "chronos.manifest"] {
        println!("cargo:rerun-if-changed=assets/{file}");
    }

    if std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default() != "msvc" {
        return;
    }

    let version =
        |part: &str| std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_default();
    let macros = [
        format!("VERSION_MAJOR={}", version("MAJOR")),
        format!("VERSION_MINOR={}", version("MINOR")),
        format!("VERSION_PATCH={}", version("PATCH")),
        format!(
            "VERSION_STRING=\"{}\"",
            std::env::var("CARGO_PKG_VERSION").unwrap_or_default()
        ),
    ];
    // A missing resource compiler fails the build rather than silently
    // producing an exe without its icon and manifest.
    embed_resource::compile_for("assets/chronos.rc", ["chronos"], &macros)
        .manifest_required()
        .expect("compiling assets/chronos.rc (needs the Windows SDK's rc.exe)");

    let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default())
        .join("examples")
        .join("desktop_probe.manifest");
    println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-examples=/MANIFESTINPUT:{}",
        manifest.display()
    );
}
