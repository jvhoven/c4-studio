//! Embeds the app icon into c4studio.exe when building for Windows.
fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/c4studio.rc");
    println!("cargo:rerun-if-changed=packaging/windows/c4studio.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("packaging/windows/c4studio.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
