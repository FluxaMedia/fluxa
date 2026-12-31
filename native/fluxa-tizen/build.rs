fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.starts_with("armv7") && target.contains("linux") {
        cc::Build::new()
            .file("../fluxa-webos/shim/getauxval.c")
            .compile("getauxval_shim");
    }
    if target.starts_with("armv7") && target.contains("linux") {
        let mut build = cc::Build::new();
        build.std("gnu17");
        for file in ["src/video_path.c", "src/chip.c"] {
            build.file(file);
            println!("cargo:rerun-if-changed={file}");
        }
        println!("cargo:rerun-if-changed=src/chip.h");
        build.compile("video_path");
    }
}
