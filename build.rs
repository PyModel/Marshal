use std::{fs, io, path::Path};

fn check(dir: &Path) -> io::Result<()> {
    println!("cargo:rerun-if-changed={}", dir.display());
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            check(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && fs::read_to_string(&path)?.lines().count() > 1000
        {
            return Err(io::Error::other(format!(
                "{} exceeds 1000 lines",
                path.display()
            )));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    check(Path::new("src"))?;
    check(Path::new("tests"))?;
    assets()
}

fn bundle(root: &Path, directory: &Path, output: &mut fs::File) -> io::Result<()> {
    use std::io::Write;
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut entries = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some(".DS_Store" | "__pycache__" | "node_modules" | "results")
        ) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            bundle(root, &path, output)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root).expect("asset below root");
            #[cfg(unix)]
            let executable =
                std::os::unix::fs::PermissionsExt::mode(&entry.metadata()?.permissions()) & 0o111
                    != 0;
            #[cfg(not(unix))]
            let executable = false;
            println!("cargo:rerun-if-changed={}", path.display());
            writeln!(
                output,
                "({relative:?}, include_bytes!({path:?}), {executable}),"
            )?;
        }
    }
    Ok(())
}

/// Embed the whole plugin, so that no manifest in a standalone build names a missing file.
fn assets() -> io::Result<()> {
    use std::io::Write;
    let root = Path::new("plugins/marshal").canonicalize()?;
    let mut output =
        fs::File::create(Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("assets.rs"))?;
    writeln!(output, "&[")?;
    bundle(&root, &root, &mut output)?;
    writeln!(output, "]")
}
