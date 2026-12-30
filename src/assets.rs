//! Keep plugin files available when the executable is copied out of its checkout.
use std::{
    env, fs, io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};
use tempfile::TempDir;

/// Path below the plugin root, content, and whether the file is executable.
const FILES: &[(&str, &[u8], bool)] = include!(concat!(env!("OUT_DIR"), "/assets.rs"));

static BUNDLE: Mutex<Option<TempDir>> = Mutex::new(None);

/// The plugin directory of a development build, or an explicit root.
fn checkout() -> Option<PathBuf> {
    if let Some(root) = env::var_os("MARSHAL_ROOT").filter(|root| !root.is_empty()) {
        return Some(PathBuf::from(root));
    }
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .ok()?;
    let root = workspace.join("plugins/marshal");
    let built_here = env::current_exe()
        .ok()?
        .starts_with(workspace.join("target"));
    ((built_here || cfg!(test)) && root.join("skills/marshal/SKILL.md").is_file()).then_some(root)
}

pub fn is_checkout() -> bool {
    checkout().is_some()
}

fn extract() -> io::Result<TempDir> {
    let dir = tempfile::Builder::new().prefix("marshal-").tempdir()?;
    for (relative, bytes, executable) in FILES {
        let file = dir.path().join(relative);
        fs::create_dir_all(file.parent().expect("asset inside private directory"))?;
        fs::write(&file, bytes)?;
        #[cfg(unix)]
        if *executable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(not(unix))]
        let _ = executable;
    }
    Ok(dir)
}

/// Extract the bundle once when no checkout serves the files.
pub fn prepare() -> io::Result<PathBuf> {
    if let Some(root) = checkout() {
        return Ok(root);
    }
    let mut bundle = BUNDLE.lock().unwrap_or_else(PoisonError::into_inner);
    if bundle.is_none() {
        *bundle = Some(extract()?);
    }
    Ok(bundle.as_ref().expect("bundle extracted").path().to_owned())
}

pub fn root() -> PathBuf {
    prepare().expect("plugin assets are available")
}

/// Remove the extracted bundle. A static value has no destructor at exit.
pub fn cleanup() {
    BUNDLE.lock().unwrap_or_else(PoisonError::into_inner).take();
}

pub fn output_root() -> PathBuf {
    checkout().unwrap_or_else(|| PathBuf::from("."))
}
