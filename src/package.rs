use anyhow::{Result, ensure};
use serde::Deserialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
mod files;
use files::package_files;
use zip::{CompressionMethod, DateTime, ZipWriter, write::SimpleFileOptions};

#[derive(Deserialize)]
struct Manifest {
    name: String,
    version: String,
}

fn write_archive(root: &Path, output: &Path) -> Result<PathBuf> {
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(root.join(".qoder-plugin/plugin.json"))?)?;
    let name = format!("{}-{}.zip", manifest.name, manifest.version);
    ensure!(!name.contains(['/', '\\']), "invalid archive name");
    fs::create_dir_all(output)?;
    let path = output.canonicalize()?.join(name);
    let mut archive = ZipWriter::new(fs::File::create(&path)?);
    for file in package_files(root)? {
        let metadata = fs::metadata(&file)?;
        let modified = time::OffsetDateTime::from(metadata.modified()?)
            .to_offset(time::UtcOffset::current_local_offset()?);
        let timestamp = DateTime::from_date_and_time(
            modified.year().try_into()?,
            modified.month() as u8,
            modified.day(),
            modified.hour(),
            modified.minute(),
            modified.second(),
        )?;
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(9))
            .last_modified_time(timestamp);
        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            options.unix_permissions(metadata.permissions().mode())
        };
        archive.start_file(
            file.strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/"),
            options,
        )?;
        io::copy(&mut fs::File::open(file)?, &mut archive)?;
    }
    archive.finish()?;
    Ok(path)
}

pub fn run(args: &[String]) -> Result<i32> {
    let root = crate::root();
    let usage = "usage: marshal package-qoder-plugin [-h] [--output-dir OUTPUT_DIR]";
    let mut output = crate::assets::output_root().join("dist/qoder");
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{}", include_str!("../help/package-qoder-plugin.txt"));
                return Ok(0);
            }
            "--output-dir" if args.clone().next().is_some_and(|s| !s.starts_with('-')) => {
                output = PathBuf::from(args.next().expect("checked argument"))
            }
            "--output-dir" => {
                eprintln!(
                    "{usage}\nmarshal package-qoder-plugin: error: argument --output-dir: expected one argument"
                );
                return Ok(2);
            }
            _ if arg.starts_with("--output-dir=") => output = PathBuf::from(&arg[13..]),
            _ => {
                eprintln!(
                    "{usage}\nmarshal package-qoder-plugin: error: unrecognized arguments: {arg}"
                );
                return Ok(2);
            }
        }
    }
    println!("{}", write_archive(&root, &output)?.display());
    Ok(0)
}
