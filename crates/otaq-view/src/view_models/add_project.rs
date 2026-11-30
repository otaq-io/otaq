//! Adding a project (UI-08, PRJ-01…PRJ-03; *14 · First run & onboarding → 3 · Add project*, *Not a git repo*,
//! *Already added*, *Adding a second project later*). The service checks the folder (`project.probe`): a git
//! repository, not added yet; it suggests the key and detects the base branch. The key validates live (format,
//! not used by another project) and can't be changed later; the base branch can be changed before adding.
//! Nothing is written into the repository (d0023). Adding the project records the folder trust of each connected
//! tool that keeps one (PRJ-06, PRJ-07, d0085, d0086): the form names those tools, and when a tool's trust fails the
//! project is still added and the form says why, per tool, before it closes.

use otaq_core::board::Refusal;
use otaq_core::board::projects::{FolderProbe, FoundRepo};
use otaq_core::board::snapshot::ProjectInfo;
use otaq_core::domain::ProjectKey;
use otaq_core::naming;

use otaq_core::agent_tools::Tool;

use crate::key_labels::KeyLabels;
use crate::keymap::KeyAction;
use crate::shell::tilde;
use crate::view_models::agent_tools_page::and_list;

/// An error under the folder picker: a title and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderError {
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddProjectModel {
    /// The folder the user picked, as picked.
    pub folder: Option<String>,
    pub probe: Option<FolderProbe>,
    pub folder_error: Option<FolderError>,
    pub probing: bool,
    pub key: String,
    /// The user typed in the key field (the suggestion no longer replaces it).
    pub key_edited: bool,
    pub base_branch: String,
    /// An error from `project.add` for the key (e.g. taken meanwhile).
    pub key_server_error: Option<String>,
    /// Any other error from `project.add`.
    pub add_error: Option<String>,
    pub adding: bool,
    /// The connected tools that keep folder trust, in d0086's order: the line names them.
    pub trust_tools: Vec<Tool>,
    /// The project was added, but these tools' trust couldn't be recorded for its folder: why (a sentence without
    /// its final period). The form waits for Continue.
    pub trust_failed: Vec<(Tool, String)>,
    /// The git repos inside the picked folder (121): with some, the form offers the folder as the project's home.
    pub found: Vec<FoundRepo>,
    /// The user marked the picked folder as the home: the repos found inside it are added too, but those left out.
    pub home: bool,
    /// The found repos the user unticked, by path.
    pub left_out: Vec<String>,
    /// The picked folder isn't a git repo but holds the repos found (134, refined 2026-11-30): it is the repos' shared
    /// folder. The ticked ones are the project's, the first of them added as its first repo, and the project is named
    /// after the folder; with several, the guide then offers Otaq making the folder the home.
    pub shared: bool,
}

impl AddProjectModel {
    pub fn pick(&mut self, folder: String) {
        self.folder = Some(folder);
        self.probe = None;
        self.folder_error = None;
        self.add_error = None;
        self.probing = true;
        self.found.clear();
        self.home = false;
        self.shared = false;
    }

    /// The probe's answer: the detected values, or the refusal (code and message) for the folder.
    pub fn probed(
        &mut self,
        result: Result<FolderProbe, (Option<String>, String)>,
        projects: &[ProjectInfo],
        keys: &KeyLabels,
    ) {
        self.probing = false;
        match result {
            Ok(mut probe) => {
                if self.shared {
                    // The project is the shared folder's ("product"), not its first repo's (134).
                    probe.name =
                        otaq_core::repos::folder_name(self.folder.as_deref().unwrap_or_default());
                    let taken: Vec<String> = projects.iter().map(|p| p.key.clone()).collect();
                    probe.suggested_key =
                        otaq_core::board::projects::suggest_key(&probe.name, &taken);
                }
                if !self.key_edited {
                    self.key = probe.suggested_key.clone();
                }
                self.base_branch = probe.base_branch.clone();
                self.probe = Some(probe);
            }
            Err((code, message)) => {
                let folder = self.folder.clone().unwrap_or_default();
                self.folder_error = Some(folder_error(
                    code.as_deref(),
                    &message,
                    &folder,
                    projects,
                    keys,
                ));
            }
        }
    }

    /// The git repos found inside the picked folder (`project.repos_inside`).
    pub fn found_inside(&mut self, found: Vec<FoundRepo>) {
        self.found = found;
    }

    /// The picked folder isn't a git repo (the probe refused it) but holds these git repos (134): the refusal goes,
    /// and the repos are the project's, these unticked. [`Self::first_shared`] is then probed as the project's first
    /// repo; none found leaves the refusal.
    pub fn found_shared(&mut self, found: Vec<FoundRepo>, left_out: Vec<String>) {
        if found.is_empty() {
            return;
        }
        self.found = found;
        self.left_out = left_out;
        self.shared = true;
        self.folder_error = None;
    }

    /// The shared folder's first ticked repo: the project is added with it (134).
    pub fn first_shared(&self) -> Option<&FoundRepo> {
        if !self.shared {
            return None;
        }
        self.found.iter().find(|f| !self.left_out.contains(&f.path))
    }

    /// The user's home choice: the picked folder is the home, with these found repos unticked. A shared folder that
    /// isn't a git repo can't be marked: the guide offers making it the home (134).
    pub fn set_home(&mut self, home: bool, left_out: Vec<String>) {
        self.home = home && !self.found.is_empty() && !self.shared;
        self.left_out = left_out;
    }

    /// The repos added with the project besides the picked folder: those found inside the home, ticked; for the
    /// repos' shared folder, the ticked ones after the first (134). None without a home or a shared folder.
    pub fn more_repos(&self) -> Vec<&FoundRepo> {
        if !self.home && !self.shared {
            return Vec::new();
        }
        let first = self.first_shared().map(|f| f.path.as_str());
        self.found
            .iter()
            .filter(|f| !self.left_out.contains(&f.path) && Some(f.path.as_str()) != first)
            .collect()
    }

    pub fn set_key(&mut self, key: &str) {
        self.key = key.trim().to_uppercase();
        self.key_edited = true;
        self.key_server_error = None;
    }

    pub fn set_base(&mut self, base: &str) {
        self.base_branch = base.trim().to_owned();
    }

    /// The key field's message, live: format, then uniqueness, then the service's answer.
    pub fn key_error(&self, projects: &[ProjectInfo]) -> Option<String> {
        if self.key.is_empty() {
            return Some("A project key is needed".into());
        }
        if ProjectKey::new(&self.key).is_err() {
            return Some(
                "Use uppercase letters and digits, starting with a letter (up to 10)".into(),
            );
        }
        if let Some(other) = projects.iter().find(|p| p.key == self.key) {
            return Some(format!("{} is already used by {}", self.key, other.name));
        }
        self.key_server_error.clone()
    }

    /// "SHOP-1, SHOP-2, … Can’t be changed later."
    pub fn key_hint(&self) -> String {
        let key = if self.key.is_empty() {
            "SHOP"
        } else {
            &self.key
        };
        format!("{key}-1, {key}-2, \u{2026} Can\u{2019}t be changed later.")
    }

    pub fn can_add(&self, projects: &[ProjectInfo]) -> bool {
        self.probe.is_some()
            && self.folder_error.is_none()
            && self.key_error(projects).is_none()
            && !self.base_branch.is_empty()
            && !self.adding
            && self.trust_failed.is_empty()
    }

    /// `project.add` answered that the project was added but some tools' folder trust wasn't recorded (PRJ-07).
    pub fn added_untrusted(&mut self, failed: Vec<(Tool, String)>) {
        self.adding = false;
        self.trust_failed = failed;
    }

    /// The line under the folder: which tools will run their hooks and settings in it once the project is added
    /// (PRJ-07, d0086); none (no connected tool keeps folder trust) leaves the line out.
    pub fn trust_line(&self) -> Option<String> {
        let names: Vec<&str> = self
            .trust_tools
            .iter()
            .map(|t| super::tool_problems::tool_word(*t))
            .collect();
        match names.as_slice() {
            [] => None,
            [one] => Some(format!(
                "{one} will run its hooks and settings in this folder."
            )),
            several => Some(format!(
                "{} will run their hooks and settings in this folder.",
                and_list(several)
            )),
        }
    }

    /// Why a tool's trust wasn't recorded, one sentence per tool.
    pub fn trust_errors(&self) -> Vec<String> {
        self.trust_failed
            .iter()
            .map(|(tool, reason)| {
                let name = tool.display_name();
                format!(
                    "{name}\u{2019}s trust couldn\u{2019}t be recorded: {reason}. Its agents will wait on {name}\u{2019}s trust screen."
                )
            })
            .collect()
    }

    /// The answer of `project.add` when it failed: a key problem goes under the key, the rest under the form.
    pub fn add_failed(&mut self, code: Option<&str>, message: String) {
        self.adding = false;
        match code {
            Some(c) if c == Refusal::KeyTaken.as_str() || c == Refusal::BadKey.as_str() => {
                self.key_server_error = Some(message)
            }
            _ => self.add_error = Some(message),
        }
    }
}

/// The design's wording for a folder that can't be added.
fn folder_error(
    code: Option<&str>,
    message: &str,
    folder: &str,
    projects: &[ProjectInfo],
    keys: &KeyLabels,
) -> FolderError {
    let shown = tilde(folder);
    if code == Some(Refusal::NotAGitRepo.as_str()) {
        return FolderError {
            title: "Not a git repository".into(),
            detail: format!(
                "{shown} has no .git folder. Pick the repo’s root folder, or run git init there first."
            ),
        };
    }
    if code == Some(Refusal::AlreadyAdded.as_str()) {
        let found = projects.iter().enumerate().find(|(_, p)| {
            p.repos.iter().any(|r| folder.starts_with(&r.path))
                || message.starts_with(&format!("{} ", p.name))
        });
        if let Some((i, p)) = found {
            let switch = (i < 9)
                .then(|| keys.label(KeyAction::Project(i as u8 + 1)))
                .flatten()
                .map_or_else(String::new, |k| format!("Switch to it with {k}, or pick "));
            let detail = if switch.is_empty() {
                "Pick a different folder.".to_owned()
            } else {
                format!("{switch}a different folder.")
            };
            return FolderError {
                title: format!("{} is already in {}", p.name, naming::PRODUCT_NAME),
                detail,
            };
        }
    }
    FolderError {
        title: "Can’t add this folder".into(),
        detail: message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_labels::fixtures;

    fn projects() -> Vec<ProjectInfo> {
        vec![
            ProjectInfo {
                key: "SHOP".into(),
                name: "shop-web".into(),
                repos: vec![otaq_core::repos::RepoInfo::at("/code/shop-web", "main")],
                agents_working: 0,
                needs_you: 0,
                paused_since: None,
                paused_by: None,
            },
            ProjectInfo {
                key: "BILL".into(),
                name: "billing-api".into(),
                repos: vec![otaq_core::repos::RepoInfo::at("/code/billing-api", "main")],
                agents_working: 0,
                needs_you: 0,
                paused_since: None,
                paused_by: None,
            },
        ]
    }

    fn probe(key: &str) -> FolderProbe {
        FolderProbe {
            repo_path: "/code/new-app".into(),
            name: "new-app".into(),
            suggested_key: key.into(),
            base_branch: "develop".into(),
            branches: Default::default(),
        }
    }

    #[test]
    fn valid_folder_prefills_key_and_base() {
        let mut m = AddProjectModel::default();
        assert!(!m.can_add(&projects()));
        m.pick("/code/new-app".into());
        assert!(m.probing);
        m.probed(Ok(probe("NEW")), &projects(), &fixtures::base());
        assert_eq!((m.key.as_str(), m.base_branch.as_str()), ("NEW", "develop"));
        assert_eq!(m.key_error(&projects()), None);
        assert!(m.can_add(&projects()));
        assert_eq!(
            m.key_hint(),
            "NEW-1, NEW-2, \u{2026} Can\u{2019}t be changed later."
        );
        m.set_base("release/2.3");
        assert_eq!(m.base_branch, "release/2.3");
        m.set_base("  ");
        assert!(!m.can_add(&projects()), "the base branch is needed");
    }

    #[test]
    fn key_validates_live() {
        let mut m = AddProjectModel::default();
        m.pick("/code/new-app".into());
        m.probed(Ok(probe("NEW")), &projects(), &fixtures::base());
        m.set_key("shop");
        assert_eq!(m.key, "SHOP", "typed lowercase becomes uppercase");
        assert_eq!(
            m.key_error(&projects()).as_deref(),
            Some("SHOP is already used by shop-web")
        );
        m.set_key("1AB");
        assert!(
            m.key_error(&projects())
                .unwrap()
                .starts_with("Use uppercase")
        );
        m.set_key("");
        assert!(m.key_error(&projects()).is_some());
        m.set_key("APP");
        assert!(m.can_add(&projects()));
        // A later probe keeps what the user typed.
        m.probed(Ok(probe("NEW")), &projects(), &fixtures::base());
        assert_eq!(m.key, "APP");
        m.add_failed(Some("key_taken"), "APP is already used by app".into());
        assert_eq!(
            m.key_error(&projects()).as_deref(),
            Some("APP is already used by app")
        );
    }

    #[test]
    fn not_a_git_repo_and_already_added() {
        let mut m = AddProjectModel::default();
        m.pick("/Users/me/Downloads/designs".into());
        m.probed(
            Err((
                Some("not_a_git_repo".into()),
                "… isn't a git repository".into(),
            )),
            &projects(),
            &fixtures::base(),
        );
        let e = m.folder_error.clone().unwrap();
        assert_eq!(e.title, "Not a git repository");
        assert!(e.detail.ends_with(
            "has no .git folder. Pick the repo’s root folder, or run git init there first."
        ));
        assert!(!m.can_add(&projects()));

        m.pick("/code/billing-api".into());
        m.probed(
            Err((
                Some("already_added".into()),
                "billing-api is already added as BILL".into(),
            )),
            &projects(),
            &fixtures::base(),
        );
        let e = m.folder_error.clone().unwrap();
        assert_eq!(
            e.title,
            format!("billing-api is already in {}", naming::PRODUCT_NAME)
        );
        assert_eq!(
            e.detail,
            "Switch to it with ⌘2, or pick a different folder."
        );
    }

    /// KEY-08: "Switch to it with …" names the user's key for that project, and is left out when it has none.
    #[test]
    fn already_added_names_the_users_project_key() {
        let detail = |keys: &KeyLabels| {
            let mut m = AddProjectModel::default();
            m.pick("/code/billing-api".into());
            m.probed(
                Err((
                    Some("already_added".into()),
                    "billing-api is already added as BILL".into(),
                )),
                &projects(),
                keys,
            );
            m.folder_error.unwrap().detail
        };
        assert_eq!(
            detail(&fixtures::replaced("project", Some(2), 0, "⌥2")),
            "Switch to it with ⌥2, or pick a different folder."
        );
        assert_eq!(
            detail(&fixtures::removed("project", Some(2), 0)),
            "Pick a different folder."
        );
        assert_eq!(
            detail(&fixtures::letters_off()),
            "Switch to it with ⌘2, or pick a different folder."
        );
    }
}
