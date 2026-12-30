use std::{fs, io::Read, process::Command};

#[test]
fn qoder_zip_contains_manifest_and_canonical_skill() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let result = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .args(["package-qoder-plugin", "--output-dir"])
        .arg(dir.path())
        .output()?;
    assert!(result.status.success(), "{result:?}");
    let path =
        dir.path()
            .canonicalize()?
            .join(concat!("marshal-", env!("CARGO_PKG_VERSION"), ".zip"));
    assert_eq!(
        String::from_utf8(result.stdout)?,
        format!("{}\n", path.display())
    );
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let names: Vec<_> = zip
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    assert!(names.is_sorted());
    for name in [
        ".qoder-plugin/plugin.json",
        "skills/marshal/SKILL.md",
        "README.md",
        "LICENSE",
        "INSTALL.md",
    ] {
        let mut data = Vec::new();
        zip.by_name(name)?.read_to_end(&mut data)?;
        assert_eq!(
            data,
            fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("plugins/marshal")
                    .join(name)
            )?
        );
    }
    Ok(())
}

#[test]
fn copied_binary_uses_embedded_assets_and_keeps_outputs() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let binary = dir.path().join("marshal");
    fs::copy(env!("CARGO_BIN_EXE_marshal"), &binary)?;
    for args in [
        &["run-evals", "validate"][..],
        &["manage-install", "export"],
        &["package-qoder-plugin"],
    ] {
        let result = Command::new(&binary)
            .env_remove("MARSHAL_ROOT")
            .env("TMPDIR", dir.path())
            .args(args)
            .current_dir(dir.path())
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(!result.stdout.is_empty());
    }
    assert!(
        dir.path()
            .join(concat!(
                "dist/qoder/marshal-",
                env!("CARGO_PKG_VERSION"),
                ".zip"
            ))
            .is_file()
    );
    assert_eq!(fs::read_dir(dir.path())?.count(), 2);
    Ok(())
}
