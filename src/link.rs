//! Junctions and symbolic links that lead to folders.
//!
//! A link's own type says only that it is a link: on Windows the standard
//! library reports junctions and directory symlinks (name-surrogate reparse
//! points) as symlinks and not as directories, so a folder made with
//! `mklink /J` would otherwise be listed as a file. Cloud placeholder folders
//! are reparse points too, but not name surrogates, so they stay ordinary
//! directories and never come here.

use std::fs::FileType;
use std::path::{Path, PathBuf};

/// Where a link to a folder leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// A folder that is there, as the link records it. Empty when the link
    /// could not be read back.
    Folder(PathBuf),
    /// Nothing is there: the target was removed, or its drive is gone.
    Missing,
}

impl Link {
    /// Drawn after the name, dimmed: ` → C:\real` or ` → (missing)`.
    pub fn note(&self) -> String {
        match self {
            Self::Folder(target) if target.as_os_str().is_empty() => String::new(),
            Self::Folder(target) => format!(" → {}", target.display()),
            Self::Missing => " → (missing)".to_string(),
        }
    }
}

/// What the entry at `path` leads to, given its own type `kind` (not
/// followed). None for anything that is not a link, and for a link to a
/// file, which is listed as the file it leads to.
///
/// Costs a read of the link and a look at its target, so it is asked only of
/// entries that are links.
pub fn folder_link(path: &Path, kind: FileType) -> Option<Link> {
    if !kind.is_symlink() {
        return None;
    }
    let target = std::fs::read_link(path).ok();
    if let Some(target) = &target
        && on_network(path, target)
    {
        // Looking at a share can hang for as long as the server takes to
        // answer, so a link to one is taken at its word.
        return is_directory_link(kind).then(|| Link::Folder(target.clone()));
    }
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => Some(Link::Folder(target.unwrap_or_default())),
        Ok(_) => None,
        Err(_) => Some(Link::Missing),
    }
}

/// Whether the link says it is a folder's. Only Windows records this; a
/// Unix link is just a path.
#[cfg(windows)]
fn is_directory_link(kind: FileType) -> bool {
    use std::os::windows::fs::FileTypeExt;
    kind.is_symlink_dir()
}

#[cfg(not(windows))]
fn is_directory_link(_kind: FileType) -> bool {
    false
}

/// Whether `target`, recorded in the link at `link`, is on a share or a
/// network drive. Only the path and the drive letter are looked at.
#[cfg(windows)]
fn on_network(link: &Path, target: &Path) -> bool {
    use std::path::{Component, Prefix};
    let target = match link.parent() {
        Some(parent) if target.is_relative() => parent.join(target),
        _ => target.to_path_buf(),
    };
    let Some(Component::Prefix(prefix)) = target.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetDriveTypeW(root: *const u16) -> u32;
            }
            const DRIVE_REMOTE: u32 = 4;
            let name = [drive as u16, b':' as u16, b'\\' as u16, 0];
            // SAFETY: name is a valid, NUL-terminated UTF-16 drive root.
            unsafe { GetDriveTypeW(name.as_ptr()) == DRIVE_REMOTE }
        }
        _ => false,
    }
}

#[cfg(not(windows))]
fn on_network(_link: &Path, _target: &Path) -> bool {
    false
}

/// Makes a link to the folder `target` at `link` for a test: a junction on
/// Windows, which needs no special rights, and a symlink elsewhere.
#[cfg(test)]
pub fn make_folder_link(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J {}", link.display());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(path: &Path) -> FileType {
        std::fs::symlink_metadata(path).unwrap().file_type()
    }

    #[test]
    fn a_link_to_a_folder_leads_there_and_a_dangling_one_nowhere() {
        let root = crate::testing::temp_dir().join(format!("tadoru-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(root.join("gone")).unwrap();
        std::fs::write(root.join("file.txt"), "").unwrap();
        make_folder_link(&root.join("real"), &root.join("link"));
        make_folder_link(&root.join("gone"), &root.join("dangling"));
        std::fs::remove_dir(root.join("gone")).unwrap();

        let link = root.join("link");
        assert!(!kind(&link).is_dir(), "a link is not a directory by itself");
        assert_eq!(
            folder_link(&link, kind(&link)),
            Some(Link::Folder(root.join("real")))
        );
        assert_eq!(
            Link::Folder(root.join("real")).note(),
            format!(" → {}", root.join("real").display())
        );
        let dangling = root.join("dangling");
        assert_eq!(folder_link(&dangling, kind(&dangling)), Some(Link::Missing));
        assert_eq!(Link::Missing.note(), " → (missing)");
        for plain in [root.join("real"), root.join("file.txt")] {
            assert_eq!(folder_link(&plain, kind(&plain)), None);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
