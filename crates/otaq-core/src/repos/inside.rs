//! The git repos inside a home's folder (121): picking a home in Add project offers them as the project's repos. Only
//! folders with a `.git` folder of their own count, so a submodule or a worktree (whose `.git` is a file) isn't
//! offered; folders that aren't git repos aren't either. Read only: nothing is written.

use std::path::{Path, PathBuf};

/// How deep under the home the search goes: `shop/backend` is 1, `shop/services/api` is 2.
const DEPTH: usize = 3;

/// Folders never looked into: tool and build output, where a repo is never the user's own.
const SKIPPED: &[&str] = &["node_modules", "target", "vendor", "dist", "build"];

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
}
