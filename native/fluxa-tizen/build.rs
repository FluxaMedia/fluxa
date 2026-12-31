fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.starts_with("armv7") && target.contains("linux") {
        cc::Build::new()
            .file("../fluxa-webos/shim/getauxval.c")
            .compile("getauxval_shim");
    }
    if target.starts_with("armv7") && target.contains("linux") {
        let mut build = cc::Build::new();
        let mut files = vec!["src/video_path.c", "src/chip.c", "src/planes.c"];
        if std::env::var_os("CARGO_FEATURE_TV_TESTS").is_some() {
            files.push("src/plane_watch.c");
        }
        for file in files {
            build.file(file);
            println!("cargo:rerun-if-changed={file}");
        }
        println!("cargo:rerun-if-changed=src/chip.h");
        build.compile("video_path");
    }
}
