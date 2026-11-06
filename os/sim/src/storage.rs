//! Simulator SD-card mutations. All destinations are confined to root;
//! copy/move never overwrite, and recursive copy never follows symlinks.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn destination(root: &Path, path: &str) -> Result<PathBuf, &'static str> {
    let root = root.canonicalize().map_err(|_| "Storage unavailable.")?;
    let relative = Path::new(path.trim_start_matches('/'));
    if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) { return Err("Invalid file path."); }
    let name = relative.file_name().ok_or("A file name is required.")?;
    let parent = root.join(relative.parent().unwrap_or(Path::new(""))).canonicalize().map_err(|_| "Destination folder does not exist.")?;
    if !parent.starts_with(&root) { return Err("That path is outside storage."); }
    let result = parent.join(name);
    if result.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) { return Err("Writing through a symbolic link is not allowed."); }
    Ok(result)
}

pub fn write(root: &Path, path: &str, bytes: &[u8], overwrite: bool) -> Result<(), &'static str> {
    let target = destination(root, path)?;
    let mut options = OpenOptions::new();
    options.write(true);
    if overwrite { options.create(true).truncate(true); }
    else { options.create_new(true); }
    let mut file = options.open(target).map_err(|_| "Could not write file; it may already exist or storage may be full.")?;
    file.write_all(bytes).map_err(|_| "Write failed; storage may be full.")
}

pub fn copy(from: &Path, to: &Path, move_file: bool) -> Result<(), &'static str> {
    if to.symlink_metadata().is_ok() { return Err("The destination already exists. Rename it first."); }
    if from == to || to.starts_with(from) { return Err("A folder cannot be copied or moved into itself."); }
    if move_file { return fs::rename(from, to).map_err(|_| "Move failed."); }
    // Preflight the whole tree before creating anything, so a refused
    // symlink never leaves a silently incomplete folder copy.
    let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
    let mut entries = Vec::new();
    while let Some((source, target)) = pending.pop() {
        let md = source.symlink_metadata().map_err(|_| "Could not inspect source.")?;
        if md.file_type().is_symlink() || !(md.is_dir() || md.is_file()) { return Err("Copying links or special files is not supported."); }
        if md.is_dir() {
            for item in fs::read_dir(&source).map_err(|_| "Could not read folder.")? {
                let item = item.map_err(|_| "Could not read folder entry.")?;
                pending.push((item.path(), target.join(item.file_name())));
            }
        }
        entries.push((source, target, md.is_dir()));
        if entries.len() + pending.len() > 20_000 { return Err("Select fewer than 20,000 files at a time."); }
    }
    for (source, target, dir) in entries {
        if dir { fs::create_dir(target).map_err(|_| "Folder copy failed; a partial copy may remain.")?; }
        else {
            let mut input = fs::File::open(source).map_err(|_| "Could not open source.")?;
            let mut output = OpenOptions::new().write(true).create_new(true).open(target).map_err(|_| "Copy failed; a partial copy may remain.")?;
            std::io::copy(&mut input, &mut output).map_err(|_| "Copy failed; storage may be full and a partial copy may remain.")?;
        }
    }
    Ok(())
}

pub fn remove(root: &Path, path: &str) -> Result<(), &'static str> {
    let target = destination(root, path)?;
    if target.is_dir() { fs::remove_dir_all(target).map_err(|_| "Could not delete this folder.") }
    else { fs::remove_file(target).map_err(|_| "Could not delete this file.") }
}
