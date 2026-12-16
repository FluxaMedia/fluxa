use std::fs;
use std::path::Path;

const DIR: &str = "lib-update";

pub(crate) fn apply(data_dir: &Path, staged: &Path, version: &str) -> Result<(), String> {
    let target = data_dir.join(DIR);
    let _ = fs::remove_dir_all(&target);
    fs::write(staged.join("version"), version).map_err(|error| error.to_string())?;
    fs::rename(staged, &target).map_err(|error| error.to_string())
}

pub(crate) fn confirm(data_dir: &Path) {
    let _ = fs::remove_file(data_dir.join(DIR).join("starts"));
}
