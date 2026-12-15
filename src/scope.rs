//! Canonical project identity fingerprinting.
//! Salvaged from Tell-Tail v0.7 (MIT) and fixed so Git submodules inside a
//! monorepo still associate with the enclosing checkout when watching the root.

use crate::platform;
use std::path::{Path, PathBuf};

/// Returns `true` when `path` resolves to the current user's home directory.
pub fn is_home_dir(path: &Path) -> bool {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    platform::home_dir()
        .ok()
        .map(|h| h.canonicalize().unwrap_or(h))
        .is_some_and(|home_canon| canon == home_canon)
}

/// Returns `true` when `path` is a broad/system directory (filesystem root,
/// `$HOME`, OS user folders directly under `$HOME` such as `~/Desktop`,
/// `~/Documents`, `~/Downloads`, `~/Music`, `~/Pictures`, `~/Movies`,
/// macOS `~/Library/**`, `/Users`, `/home`, `/tmp`, `/Volumes`, etc.)
/// that should never be recursively crawled for `.log` files or treated as a
/// single project workspace by default.
pub fn is_broad_non_project_dir(path: &Path) -> bool {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    // Filesystem roots (`/` on Unix, `C:\` / `\\server\share` on Windows).
    if canon.parent().is_none() {
        return true;
    }
    if let Ok(home) = platform::home_dir() {
        let home_canon = home.canonicalize().unwrap_or(home);
        if canon == home_canon {
            return true;
        }
        // Standard OS user folders directly under `$HOME` (exact match so a real
        // project like `~/Documents/my-repo` still scopes normally while `~/Documents`
        // itself never triggers macOS TCC prompts or broad crawls).
        for user_dir in [
            "Desktop",
            "Documents",
            "Downloads",
            "Music",
            "Pictures",
            "Movies",
            "Applications",
            "Public",
        ] {
            if canon == home_canon.join(user_dir) {
                return true;
            }
        }
        #[cfg(target_os = "macos")]
        {
            if canon.starts_with(home_canon.join("Library")) {
                return true;
            }
        }
    }
    #[cfg(unix)]
    {
        let is_unix_broad = |p: &Path| {
            matches!(
                p.to_string_lossy().as_ref(),
                "/Users"
                    | "/home"
                    | "/System/Volumes/Data"
                    | "/System/Volumes/Data/home"
                    | "/Volumes"
                    | "/mnt"
                    | "/media"
                    | "/tmp"
                    | "/private/tmp"
                    | "/var"
                    | "/private/var"
                    | "/etc"
                    | "/private/etc"
                    | "/usr"
                    | "/System"
                    | "/Library"
                    | "/Applications"
                    | "/opt"
                    | "/srv"
                    | "/proc"
                    | "/sys"
                    | "/dev"
            )
        };
        if is_unix_broad(path) || is_unix_broad(&canon) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        let norm = canon
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        if let Some((_, rest)) = norm.split_once(':')
            && matches!(
                rest,
                "" | r"\users"
                    | r"\windows"
                    | r"\program files"
                    | r"\program files (x86)"
                    | r"\programdata"
            )
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectId(pub String);

fn canonical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.as_os_str().len() > 4096 {
        return None;
    }
    #[cfg(unix)]
    if path.as_os_str().as_encoded_bytes().starts_with(b"//") {
        return None;
    }
    path.canonicalize().ok().filter(|p| p.is_dir())
}

impl ProjectId {
    #[cfg(test)]
    pub fn at(root: &Path) -> Option<Self> {
        Self::directory(&canonical(root)?)
    }

    fn directory(path: &Path) -> Option<Self> {
        let meta = path.metadata().ok()?;
        let (dev, ino) = platform::file_identity(&meta);
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"tt-project-root-v2");
        hasher.update(&dev.to_be_bytes());
        hasher.update(&ino.to_be_bytes());
        hasher.update(path.to_string_lossy().as_bytes());
        Some(Self(hasher.finalize().to_hex()[..24].to_string()))
    }
}

/// Verified ancestor project identities for a working directory.
/// Traverses upward through nested directories and Git submodules (`.git` files
/// pointing to `modules/`) while stopping at independent worktrees/checkouts.
/// If no enclosing `.git` repository exists, `primary_id()` stays anchored on
/// the directory itself (NEVER walking up to `/`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectScope {
    pub ids: Vec<ProjectId>,
    pub worktree_name: Option<String>,
    worktree_root: Option<PathBuf>,
    has_git_root: bool,
}

impl ProjectScope {
    pub fn from_cwd(cwd: &Path) -> Self {
        let Some(path) = canonical(cwd) else {
            return Self::default();
        };
        let home = platform::home_dir()
            .ok()
            .and_then(|h| h.canonicalize().ok());
        let mut ids = Vec::new();
        let mut has_git_root = false;
        let mut worktree_name = None;
        let mut worktree_root = None;

        for (idx, dir) in path.ancestors().take(32).enumerate() {
            // Never walk up to filesystem root `/` or above `$HOME` unless `cwd` itself is that dir.
            if idx > 0 {
                if dir.parent().is_none() {
                    break;
                }
                if home.as_deref() == Some(dir) {
                    break;
                }
            }
            let Some(id) = ProjectId::directory(dir) else {
                break;
            };
            ids.push(id);
            let dot_git = dir.join(".git");
            if let Ok(meta) = std::fs::symlink_metadata(&dot_git) {
                // Stop at a standalone `.git` directory or non-submodule worktree,
                // while:
                // 1) crossing submodule `.git` files (`gitdir: .../modules/...`) so a
                //    monorepo root sees calls inside its submodules;
                // 2) mapping agent-managed worktrees (`.claude/worktrees/<name>`,
                //    `~/.claude-worktrees/...`, `.worktrees/<name>`) back to their
                //    enclosing main repository while keeping manual sibling worktrees
                //    isolated (recording `worktree_root` so direct worktree queries
                //    match calls whose `cwd` ran inside that worktree).
                if meta.is_dir() {
                    has_git_root = true;
                    break;
                }
                if is_submodule_gitfile(&dot_git) {
                    continue;
                }
                if is_linked_worktree_gitfile(&dot_git) {
                    worktree_root = Some(dir.to_path_buf());
                }
                if let Some((main_repo, wt_name)) = resolve_managed_worktree_repo(dir, &dot_git) {
                    worktree_name = Some(wt_name);
                    if let Some(repo_id) = ProjectId::directory(&main_repo)
                        && !ids.contains(&repo_id)
                    {
                        ids.push(repo_id);
                    }
                    has_git_root = true;
                    break;
                }
                has_git_root = true;
                break;
            }
        }
        Self {
            ids,
            worktree_name,
            worktree_root,
            has_git_root,
        }
    }

    pub fn matches(&self, root: &ProjectId) -> bool {
        self.ids.contains(root)
    }

    pub fn has_git_root(&self) -> bool {
        self.has_git_root
    }

    /// Directory prefix for indexed `events.cwd` matching in `tt query` / `tt watch` / `--web`:
    /// - Non-Git directories match events under `canonical_target`.
    /// - Linked Git worktrees match events whose `cwd` ran inside the canonical `worktree_root`
    ///   (so watching/querying a linked worktree sees subagent/worktree calls even when their
    ///   `project_id` is anchored onto the main repo, without leaking main-repo calls!).
    pub fn cwd_match_prefix(&self, canonical_target: &Path) -> Option<String> {
        if let Some(wt_root) = &self.worktree_root {
            return Some(wt_root.to_string_lossy().into_owned());
        }
        (!self.has_git_root && canonical_target.is_dir())
            .then(|| canonical_target.to_string_lossy().into_owned())
    }

    /// Anchor this scope on an enclosing main repository (e.g. a Claude Desktop Code
    /// manifest's `originCwd`) while keeping any existing worktree `ProjectId`s in `self.ids`
    /// so watching either the main repository OR the custom worktree matches.
    pub fn merge_origin_repo(&mut self, origin_repo: &Path, worktree_name: Option<String>) {
        let origin = Self::from_cwd(origin_repo);
        let Some(origin_primary) = origin.primary_id() else {
            return;
        };
        for id in origin.ids {
            if !self.ids.contains(&id) {
                self.ids.push(id);
            }
        }
        let primary_pid = ProjectId(origin_primary);
        if let Some(pos) = self.ids.iter().position(|x| x == &primary_pid) {
            let item = self.ids.remove(pos);
            self.ids.push(item);
        }
        self.has_git_root = true;
        if self.worktree_name.is_none() {
            self.worktree_name = worktree_name;
        }
    }

    /// Primary project ID: the enclosing Git repo root when inside a repo, or
    /// the directory itself when outside any Git repository (never `/`).
    pub fn primary_id(&self) -> Option<String> {
        if self.has_git_root {
            self.ids.last().map(|p| p.0.clone())
        } else {
            self.ids.first().map(|p| p.0.clone())
        }
    }
}

fn is_submodule_gitfile(dot_git: &Path) -> bool {
    std::fs::read_to_string(dot_git).ok().is_some_and(|text| {
        text.trim().starts_with("gitdir:")
            && (text.contains("/modules/") || text.contains("\\modules\\"))
    })
}

fn is_linked_worktree_gitfile(dot_git: &Path) -> bool {
    std::fs::read_to_string(dot_git).ok().is_some_and(|text| {
        text.trim().starts_with("gitdir:")
            && (text.contains("/worktrees/") || text.contains("\\worktrees\\"))
    })
}

fn is_managed_agent_worktree_dir(dir: &Path) -> bool {
    let comps: Vec<String> = dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if comps
        .iter()
        .any(|c| c == ".claude-worktrees" || c == ".worktrees")
    {
        return true;
    }
    comps
        .windows(2)
        .any(|w| w[0] == ".claude" && w[1] == "worktrees")
}

/// If `dir` is an agent-managed worktree (e.g. `<repo>/.claude/worktrees/<name>`,
/// `<repo>/.worktrees/<name>`, or `~/.claude-worktrees/<repo>/<name>`), resolve its
/// `.git` file (`gitdir: .../.git/worktrees/<name>`) back to `(canonical_main_repo, worktree_name)`.
fn resolve_managed_worktree_repo(dir: &Path, dot_git: &Path) -> Option<(PathBuf, String)> {
    if !is_managed_agent_worktree_dir(dir) {
        return None;
    }
    let text = std::fs::read_to_string(dot_git).ok()?;
    let raw_target = text.trim().strip_prefix("gitdir:")?.trim();
    if raw_target.is_empty() {
        return None;
    }
    let gitdir_path = {
        let p = Path::new(raw_target);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            dir.join(p)
        }
    };
    let canon_gitdir = gitdir_path.canonicalize().ok()?;
    let wt_name = canon_gitdir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())?;
    let worktrees_dir = canon_gitdir.parent()?;
    if worktrees_dir.file_name().and_then(|n| n.to_str()) != Some("worktrees") {
        return None;
    }
    let git_common_dir = worktrees_dir.parent()?;
    if git_common_dir.file_name().and_then(|n| n.to_str()) != Some(".git") {
        return None;
    }
    let main_repo = git_common_dir.parent()?.canonicalize().ok()?;
    if !main_repo.is_dir() {
        return None;
    }
    Some((main_repo, wt_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn matches_nested_dirs_and_submodules_while_isolating_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("monorepo");
        let sub = root.join("packages/submod");
        let wt = tmp.path().join("other-worktree");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join(".git"),
            "gitdir: ../../.git/modules/packages/submod\n",
        )
        .unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(
            wt.join(".git"),
            "gitdir: ../monorepo/.git/worktrees/other\n",
        )
        .unwrap();

        let root_id = ProjectId::at(&root).unwrap();
        let sub_id = ProjectId::at(&sub).unwrap();
        let wt_id = ProjectId::at(&wt).unwrap();

        let sub_scope = ProjectScope::from_cwd(&sub);
        assert!(sub_scope.matches(&sub_id));
        assert!(
            sub_scope.matches(&root_id),
            "monorepo root must see submodule calls"
        );
        assert_eq!(sub_scope.primary_id(), Some(root_id.0.clone()));

        let wt_scope = ProjectScope::from_cwd(&wt);
        assert!(wt_scope.matches(&wt_id));
        assert!(!wt_scope.matches(&root_id));

        // Non-git directory MUST anchor primary_id on itself, NEVER `/`!
        let plain = tmp.path().join("plain-project");
        fs::create_dir_all(&plain).unwrap();
        let plain_id = ProjectId::at(&plain).unwrap();
        let plain_scope = ProjectScope::from_cwd(&plain);
        assert_eq!(plain_scope.primary_id(), Some(plain_id.0.clone()));
        assert!(plain_scope.matches(&plain_id));
        assert!(!plain_scope.matches(&ProjectId::at(Path::new("/")).unwrap()));
    }

    #[test]
    fn maps_claude_managed_worktrees_to_main_repo_while_isolating_manual_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-app");
        let git_wt_meta = repo.join(".git/worktrees/feat-desktop");
        fs::create_dir_all(&git_wt_meta).unwrap();

        // 1. In-repo Claude Desktop Code worktree (`<repo>/.claude/worktrees/feat-desktop`)
        let claude_wt = repo.join(".claude/worktrees/feat-desktop");
        fs::create_dir_all(claude_wt.join("src")).unwrap();
        fs::write(
            claude_wt.join(".git"),
            format!("gitdir: {}\n", git_wt_meta.display()),
        )
        .unwrap();

        // 2. External Claude worktree (`.../.claude-worktrees/my-app/feat-ext`)
        let git_wt_ext = repo.join(".git/worktrees/feat-ext");
        fs::create_dir_all(&git_wt_ext).unwrap();
        let ext_wt = tmp.path().join(".claude-worktrees/my-app/feat-ext");
        fs::create_dir_all(&ext_wt).unwrap();
        fs::write(
            ext_wt.join(".git"),
            format!("gitdir: {}\n", git_wt_ext.display()),
        )
        .unwrap();

        let repo_id = ProjectId::at(&repo).unwrap();
        let wt1_id = ProjectId::at(&claude_wt).unwrap();

        let scope1 = ProjectScope::from_cwd(&claude_wt.join("src"));
        assert_eq!(scope1.primary_id(), Some(repo_id.0.clone()));
        assert!(
            scope1.matches(&repo_id),
            "main repo must see Claude worktree calls"
        );
        assert!(
            scope1.matches(&wt1_id),
            "watching inside worktree itself must also match"
        );
        assert_eq!(scope1.worktree_name.as_deref(), Some("feat-desktop"));

        let scope2 = ProjectScope::from_cwd(&ext_wt);
        assert_eq!(scope2.primary_id(), Some(repo_id.0.clone()));
        assert!(scope2.matches(&repo_id));
        assert_eq!(scope2.worktree_name.as_deref(), Some("feat-ext"));

        // 3. Hermes `.worktrees/<lane>` managed worktree maps back to main repo too.
        let git_wt_hermes = repo.join(".git/worktrees/lane-a");
        fs::create_dir_all(&git_wt_hermes).unwrap();
        let hermes_wt = repo.join(".worktrees/lane-a");
        fs::create_dir_all(&hermes_wt).unwrap();
        fs::write(
            hermes_wt.join(".git"),
            format!("gitdir: {}\n", git_wt_hermes.display()),
        )
        .unwrap();
        let scope3 = ProjectScope::from_cwd(&hermes_wt);
        assert_eq!(scope3.primary_id(), Some(repo_id.0.clone()));
        assert_eq!(scope3.worktree_name.as_deref(), Some("lane-a"));
        assert!(scope3.cwd_match_prefix(&hermes_wt).is_some());
    }

    #[test]
    fn identifies_broad_non_project_directories_without_flagging_repos() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-service");
        fs::create_dir_all(&repo).unwrap();
        assert!(!is_broad_non_project_dir(&repo));
        assert!(!is_broad_non_project_dir(tmp.path()));
        assert!(!is_home_dir(&repo));

        if let Ok(home) = platform::home_dir() {
            assert!(is_home_dir(&home));
            assert!(is_broad_non_project_dir(&home));
            for user_dir in [
                "Desktop",
                "Documents",
                "Downloads",
                "Music",
                "Pictures",
                "Movies",
                "Applications",
                "Public",
            ] {
                assert!(
                    is_broad_non_project_dir(&home.join(user_dir)),
                    "expected ~/{user_dir} to be classified as a broad dir"
                );
            }
            // A concrete project nested inside ~/Documents must NOT be rejected.
            assert!(!is_broad_non_project_dir(
                &home.join("Documents/tt-nonexistent-unit-test-repo")
            ));
            #[cfg(target_os = "macos")]
            {
                assert!(is_broad_non_project_dir(&home.join("Library")));
                assert!(is_broad_non_project_dir(&home.join("Library/CloudStorage")));
                assert!(is_broad_non_project_dir(
                    &home.join("Library/CloudStorage/OneDrive-Personal")
                ));
                assert!(is_broad_non_project_dir(
                    &home.join("Library/Application Support")
                ));
            }
        }

        #[cfg(unix)]
        {
            assert!(is_broad_non_project_dir(Path::new("/")));
            assert!(is_broad_non_project_dir(Path::new("/tmp")));
            assert!(is_broad_non_project_dir(Path::new("/Users")));
            assert!(is_broad_non_project_dir(Path::new("/home")));
            assert!(is_broad_non_project_dir(Path::new("/Volumes")));
        }
    }
}
