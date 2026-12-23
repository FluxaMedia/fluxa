fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.starts_with("armv7") && target.contains("linux") {
        cc::Build::new()
            .file("../fluxa-webos/shim/getauxval.c")
            .compile("getauxval_shim");
    }
    if target.starts_with("armv7") && target.contains("linux") {
        cc::Build::new()
            .file("src/video_path.c")
            .file("src/plane_watch.c")
            .file("src/chip.c")
            .file("src/plane2.c")
            .compile("video_path");
        println!("cargo:rerun-if-changed=src/video_path.c");
        println!("cargo:rerun-if-changed=src/plane_watch.c");
        println!("cargo:rerun-if-changed=src/chip.c");
        println!("cargo:rerun-if-changed=src/chip.h");
        println!("cargo:rerun-if-changed=src/plane2.c");
    }
}
