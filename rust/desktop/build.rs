//! Gives the Windows program its icon, name and version.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=icon.ico");
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let number = |name: &str| env::var(name).unwrap_or_else(|_| "0".into());
    let parts = format!("PARTS={},{},{},0", number("CARGO_PKG_VERSION_MAJOR"), number("CARGO_PKG_VERSION_MINOR"), number("CARGO_PKG_VERSION_PATCH"));
    embed_resource::compile("app.rc", [parts, format!("VERSION=\"{version}\"")]).manifest_optional().expect("the icon and version of the program");
}
