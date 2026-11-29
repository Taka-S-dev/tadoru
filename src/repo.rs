//! The repository a folder belongs to: the nearest folder at or above it
//! that holds `.git`.
//!
//! `.git` counts whether it is a folder or a file. A worktree or a submodule
//! has a file there that points at the real one, and is a repository of its
//! own to the reader all the same.

use std::path::{Path, PathBuf};

/// The nearest folder at or above `from` holding `.git`, leaving out the
/// folders in `skip`, which the configuration says are never project roots.
pub fn root_of(from: &Path, skip: &[PathBuf]) -> Option<PathBuf> {
    from.ancestors()
        .filter(|dir| !dir.as_os_str().is_empty())
        .filter(|dir| !skip.iter().any(|skipped| same_folder(skipped, dir)))
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Where a jump to the repository root goes from `from`: its repository's
/// root, or from that root itself the next repository around it.
pub fn jump_from(from: &Path, skip: &[PathBuf]) -> Option<PathBuf> {
    match root_of(from, skip) {
        Some(root) if root == from => from.parent().and_then(|above| root_of(above, skip)),
        found => found,
    }
}

/// Whether two paths name the same folder, written either way round. Folder
/// names on Windows are compared without regard to case, as the file system
/// does, and a path typed into the settings file may use either slash.
fn same_folder(left: &Path, right: &Path) -> bool {
    let key = |path: &Path| -> Vec<String> {
        path.components()
            .map(|part| {
                let text = part.as_os_str().to_string_lossy();
                if cfg!(windows) {
                    text.to_lowercase()
                } else {
                    text.into_owned()
                }
            })
            .collect()
    };
    key(left) == key(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let root =
            crate::testing::temp_dir().join(format!("tadoru-repo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Every folder above the temporary directory, so what lies outside a
    /// test's own folders cannot answer for it.
    fn outside() -> Vec<PathBuf> {
        crate::testing::temp_dir()
            .ancestors()
            .map(Path::to_path_buf)
            .collect()
    }

    #[test]
    fn a_git_folder_or_a_git_file_marks_the_root() {
        let root = fixture("marks");
        let folder = root.join("folder");
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        std::fs::create_dir_all(folder.join("src").join("deep")).unwrap();
        let worktree = root.join("worktree");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: elsewhere\n").unwrap();

        let skip = outside();
        assert_eq!(
            root_of(&folder.join("src").join("deep"), &skip),
            Some(folder.clone())
        );
        assert_eq!(root_of(&folder, &skip), Some(folder.clone()));
        assert_eq!(root_of(&worktree.join("src"), &skip), Some(worktree));
        crate::testing::remove_tree(&root);
    }

    #[test]
    fn from_a_root_the_jump_goes_to_the_repository_around_it() {
        let root = fixture("nested");
        let outer = root.join("outer");
        let inner = outer.join("libs").join("inner");
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        std::fs::create_dir_all(inner.join("src")).unwrap();
        std::fs::write(inner.join(".git"), "gitdir: ../../.git/modules/inner\n").unwrap();

        let skip = outside();
        assert_eq!(jump_from(&inner.join("src"), &skip), Some(inner.clone()));
        assert_eq!(jump_from(&inner, &skip), Some(outer.clone()));
        assert_eq!(jump_from(&outer.join("libs"), &skip), Some(outer.clone()));
        assert_eq!(jump_from(&outer, &skip), None);
        crate::testing::remove_tree(&root);
    }

    #[test]
    fn no_repository_above_finds_nothing_and_skipped_roots_do_not_count() {
        let root = fixture("none");
        let deep = root.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(root_of(&deep, &outside()), None);

        // A root the settings rule out is passed over for the one above it,
        // however its path is written there.
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("a").join(".git")).unwrap();
        let mut skip = outside();
        let written = root.join("a").to_string_lossy().replace('\\', "/");
        skip.push(PathBuf::from(if cfg!(windows) {
            written.to_uppercase()
        } else {
            written
        }));
        assert_eq!(root_of(&deep, &skip), Some(root.clone()));
        crate::testing::remove_tree(&root);
    }
}
