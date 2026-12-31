fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    for arg in [
        "--icf=all",
        "--pack-dyn-relocs=android+relr",
        "--use-android-relr-tags",
        "-O2",
    ] {
        println!("cargo::rustc-cdylib-link-arg=-Wl,{arg}");
    }
}
