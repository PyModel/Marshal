use anyhow::Result;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub(super) fn package_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![
        root.join("README.md"),
        root.join("INSTALL.md"),
        root.join("LICENSE"),
    ];
    for folder in [".qoder-plugin", "skills", "hooks"] {
        for entry in WalkDir::new(root.join(folder))
            .into_iter()
            .filter_entry(|e| e.file_name() != ".DS_Store" && e.file_name() != "__pycache__")
        {
            let path = entry?.into_path();
            if path.is_file()
                && !matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("pyc" | "pyo")
                )
            {
                files.push(path);
            }
        }
    }
    files.sort_by_cached_key(|path| path.as_os_str().to_owned());
    Ok(files)
}
