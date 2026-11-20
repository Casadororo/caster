//! The Windows shell for the launcher (docs/design/app.md §11.4): "Show in Explorer" and "Delete…", which moves a
//! project folder to the Recycle Bin. Both are confined to this file (CAP011): the app starts no other process here,
//! and never deletes a folder permanently.
//!
//! [`NativeShell`] opens Explorer on the folder and recycles with `SHFileOperationW` and `FOF_ALLOWUNDO`;
//! `FOF_WANTNUKEWARNING` makes Windows ask before it would delete instead (a drive without a Recycle Bin, a folder
//! too large for it), so an answer of No leaves the folder in place. [`FakeShell`] records the calls for the tests,
//! which never touch the owner's Recycle Bin.

use crate::projects::lock;
use caster_contracts::{CasterError, ErrorCode};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the launcher asks of the desktop shell.
pub trait Shell: Send + Sync {
    /// Opens the folder in Explorer.
    fn reveal(&self, folder: &Path) -> Result<(), CasterError>;

    /// Moves the folder to the Recycle Bin; never a permanent delete.
    fn recycle(&self, folder: &Path) -> Result<(), CasterError>;
}

/// The real shell: Explorer and the Recycle Bin.
#[derive(Debug, Clone)]
pub struct NativeShell {
    /// Explorer by its full path, never a name looked up on `PATH` or in the working directory.
    explorer: PathBuf,
}

impl NativeShell {
    /// Explorer is `%SystemRoot%\explorer.exe`, `SystemRoot` read from the app's environment facts
    /// (`C:\Windows` when it is unset). Elsewhere the desktop's opener, `/usr/bin/xdg-open`.
    pub fn new(env: &caster_op::EnvFacts) -> Self {
        let explorer = if cfg!(windows) {
            let root = env
                .get("SystemRoot")
                .map(str::trim)
                .filter(|r| !r.is_empty() && Path::new(r).is_absolute())
                .unwrap_or(r"C:\Windows");
            Path::new(root).join("explorer.exe")
        } else {
            PathBuf::from("/usr/bin/xdg-open")
        };
        Self { explorer }
    }

    /// The program Show in Explorer starts.
    pub fn explorer(&self) -> &Path {
        &self.explorer
    }
}

impl Shell for NativeShell {
    fn reveal(&self, folder: &Path) -> Result<(), CasterError> {
        if !folder.is_dir() {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("{} is missing", crate::paths::plain(folder).display()),
            ));
        }
        // Explorer exits on its own once the window shows; the child is not waited for.
        std::process::Command::new(&self.explorer)
            .arg(crate::paths::plain(folder))
            .spawn()
            .map(drop)
            .map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot open {}: {}", self.explorer.display(), e.kind()),
                )
            })
    }

    fn recycle(&self, folder: &Path) -> Result<(), CasterError> {
        recycle(&crate::paths::plain(folder))
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn recycle(folder: &Path) -> Result<(), CasterError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("{} is not a folder", folder.display()),
        ));
    }
    // The source is a list of paths, each ending with a NUL, the list with a second one.
    let mut from: Vec<u16> = folder.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: flags as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `op` is fully initialised; `from` is a double-NUL-terminated UTF-16 list that outlives the call.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!(
                "Windows did not move {} to the Recycle Bin (code {code})",
                folder.display()
            ),
        ));
    }
    if op.fAnyOperationsAborted != 0 || folder.exists() {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!(
                "{} was not moved to the Recycle Bin: the operation was cancelled",
                folder.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn recycle(folder: &Path) -> Result<(), CasterError> {
    Err(CasterError::new(
        ErrorCode::Io,
        format!("moving {} to the trash is built for Windows only", folder.display()),
    ))
}

/// A shell for tests: it records each folder and touches nothing.
#[derive(Debug, Default)]
pub struct FakeShell {
    revealed: Mutex<Vec<PathBuf>>,
    recycled: Mutex<Vec<PathBuf>>,
}

impl FakeShell {
    pub fn revealed(&self) -> Vec<PathBuf> {
        lock(&self.revealed).clone()
    }

    pub fn recycled(&self) -> Vec<PathBuf> {
        lock(&self.recycled).clone()
    }
}

impl Shell for FakeShell {
    fn reveal(&self, folder: &Path) -> Result<(), CasterError> {
        lock(&self.revealed).push(folder.to_path_buf());
        Ok(())
    }

    fn recycle(&self, folder: &Path) -> Result<(), CasterError> {
        lock(&self.recycled).push(folder.to_path_buf());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn explorer_is_started_by_its_full_path() {
        let env = |vars: &[(&str, &str)]| {
            caster_op::EnvFacts::from_vars(
                vars.iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect::<BTreeMap<_, _>>(),
                false,
                false,
            )
        };
        let shell = NativeShell::new(&env(&[("SystemRoot", r"D:\Win")]));
        assert!(shell.explorer().is_absolute() || !cfg!(windows));
        if cfg!(windows) {
            assert_eq!(shell.explorer(), Path::new(r"D:\Win\explorer.exe"));
            // Unset or relative: the default Windows folder, never a bare name.
            for vars in [&[][..], &[("SystemRoot", "Windows")][..]] {
                assert_eq!(
                    NativeShell::new(&env(vars)).explorer(),
                    Path::new(r"C:\Windows\explorer.exe")
                );
            }
        }
    }
}
