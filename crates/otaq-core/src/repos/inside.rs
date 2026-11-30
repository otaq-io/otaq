//! The git repos inside a home's folder (121): picking a home in Add project offers them as the project's repos. Only
//! folders with a `.git` folder of their own count, so a submodule or a worktree (whose `.git` is a file) isn't
//! offered; folders that aren't git repos aren't either. Read only: nothing is written.

use std::path::{Path, PathBuf};

/// How deep under the home the search goes: `shop/backend` is 1, `shop/services/api` is 2.
const DEPTH: usize = 3;

/// Folders never looked into: tool and build output, where a repo is never the user's own, and the apps' own data
/// (`Library` on macOS, `AppData` on Windows) (134, refined 2026-11-30).
const SKIPPED: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "Library",
    "AppData",
];

/// Whether `folder` is too wide to look for the repos' shared folder in (134, refined 2026-11-30): the user's home
/// folder (`home`) or a filesystem root (`/`, `C:\`). Picking one that isn't a git repo is refused as before, unread.
pub fn too_wide(folder: &Path, home: Option<&Path>) -> bool {
    folder.parent().is_none() || home.is_some_and(|home| home == folder)
}

/// The git repos inside `home` (not `home` itself), by path, sorted. A repo found isn't looked into further: a repo
/// inside it belongs to it.
pub fn repos_inside(home: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    look(home, 1, &mut found);
    found.sort();
    found
}

fn look(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || SKIPPED.contains(&name.as_ref()) {
            continue;
        }
        let path = entry.path();
        if path.join(".git").is_dir() {
            found.push(path);
        } else {
            look(&path, depth + 1, found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repos_inside_a_home_are_found_and_the_rest_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for repo in [
            "backend",
            "frontend",
            "services/api",
            "backend/plugins/inner",
        ] {
            std::fs::create_dir_all(home.join(repo).join(".git")).unwrap();
        }
        std::fs::create_dir_all(home.join("docs/decisions")).unwrap();
        std::fs::create_dir_all(home.join("node_modules/pkg/.git")).unwrap();
        std::fs::create_dir_all(home.join(".cache/x/.git")).unwrap();
        std::fs::create_dir_all(home.join("a/b/c/deep/.git")).unwrap();
        // A submodule: its `.git` is a file.
        std::fs::create_dir_all(home.join("lib")).unwrap();
        std::fs::write(home.join("lib/.git"), "gitdir: ../.git/modules/lib").unwrap();

        let found: Vec<String> = repos_inside(home)
            .iter()
            .map(|p| {
                p.strip_prefix(home)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(found, ["backend", "frontend", "services/api"]);
    }

    /// 134 refined 2026-11-30: the apps' own data folders aren't looked into.
    #[test]
    fn library_and_appdata_are_not_looked_into() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for repo in ["code/backend", "Library/x/.y", "AppData/Local/z"] {
            std::fs::create_dir_all(home.join(repo).join(".git")).unwrap();
        }
        let found: Vec<String> = repos_inside(home)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(found, ["backend"]);
    }

    /// 134 refined 2026-11-30: the user's home folder and a filesystem root are too wide to look in; a folder inside
    /// either isn't.
    #[test]
    fn the_home_folder_and_a_root_are_too_wide() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        assert!(too_wide(home, Some(home)));
        assert!(!too_wide(&home.join("code"), Some(home)));
        assert!(!too_wide(&home.join("code"), None));
        let root = home.ancestors().last().unwrap();
        assert!(too_wide(root, Some(home)));
        assert!(too_wide(root, None));
    }
}
