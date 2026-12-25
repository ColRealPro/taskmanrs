fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_required().unwrap();
    // Everything the first frame does not need is mapped on first use instead.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for d in ["shell32", "ole32", "oleaut32", "version", "wtsapi32", "shlwapi", "iphlpapi", "wlanapi", "comctl32", "uxtheme", "combase", "psapi"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
