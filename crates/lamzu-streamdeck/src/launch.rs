//! Finding and starting lamzud when it isn't running (SPEC §10).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where to send users who don't have lamzuctl (or need a newer one).
pub const RELEASES_URL: &str = "https://github.com/DenzoNL/lamzuctl/releases";

/// Environment variable naming the lamzud executable explicitly.
pub const LAMZUD_PATH_ENV: &str = "LAMZUD_PATH";

/// The agent's file name on this platform.
pub fn exe_name() -> String {
    format!("lamzud{}", std::env::consts::EXE_SUFFIX)
}

/// Where to look for lamzud, in order:
/// 1. `LAMZUD_PATH` (the executable itself);
/// 2. the configured install path (a folder, or any file in that folder,
///    e.g. `lamzuctl.exe`);
/// 3. `%LOCALAPPDATA%\Programs\lamzuctl\lamzud.exe` (the per-user install);
/// 4. every directory on `PATH`.
pub fn candidates(
    env_path: Option<OsString>,
    install_path: Option<&Path>,
    local_app_data: Option<OsString>,
    path_var: Option<OsString>,
) -> Vec<PathBuf> {
    let name = exe_name();
    let mut out = Vec::new();
    if let Some(p) = env_path.filter(|p| !p.is_empty()) {
        out.push(PathBuf::from(p));
    }
    if let Some(p) = install_path.filter(|p| !p.as_os_str().is_empty()) {
        if p.extension().is_some() || p.file_name() == Some(OsStr::new(&name)) {
            if let Some(dir) = p.parent() {
                out.push(dir.join(&name));
            }
        } else {
            out.push(p.join(&name));
        }
    }
    if let Some(d) = local_app_data.filter(|d| !d.is_empty()) {
        out.push(
            PathBuf::from(d)
                .join("Programs")
                .join("lamzuctl")
                .join(&name),
        );
    }
    if let Some(path) = path_var {
        out.extend(std::env::split_paths(&path).map(|d| d.join(&name)));
    }
    out
}

/// The first candidate that exists, using the real environment.
pub fn find(install_path: Option<&Path>) -> Option<PathBuf> {
    candidates(
        std::env::var_os(LAMZUD_PATH_ENV),
        install_path,
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("PATH"),
    )
    .into_iter()
    .find(|p| p.is_file())
}

/// Start lamzud detached from the plugin (so it outlives it).
pub fn spawn(exe: &Path) -> std::io::Result<()> {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
    }
    cmd.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_order() {
        let name = exe_name();
        let path_var = std::env::join_paths([PathBuf::from("p1"), PathBuf::from("p2")]).unwrap();
        let got = candidates(
            Some("explicit.exe".into()),
            Some(Path::new("inst")),
            Some("lad".into()),
            Some(path_var),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from("explicit.exe"),
                Path::new("inst").join(&name),
                Path::new("lad")
                    .join("Programs")
                    .join("lamzuctl")
                    .join(&name),
                Path::new("p1").join(&name),
                Path::new("p2").join(&name),
            ]
        );
    }

    #[test]
    fn install_path_may_name_a_file() {
        let name = exe_name();
        let got = candidates(None, Some(Path::new("dir/lamzuctl.exe")), None, None);
        assert_eq!(got, vec![Path::new("dir").join(&name)]);
        let got = candidates(Some("".into()), Some(Path::new("")), Some("".into()), None);
        assert!(got.is_empty());
    }
}
