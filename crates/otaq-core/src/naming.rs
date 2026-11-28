//! The product's names, in one place (d0028, d0076).
//!
//! The product name spreads into the command, the plugin namespace (`/otaq:work-ticket`), branch names and
//! environment variables (`OTAQ_TICKET`). Every crate builds these strings from the constants below, so a
//! forced rename later means changing only this file. A test (`tests/suite/naming_literals.rs`) fails if another source
//! file spells one of them out.

/// The product name shown to people.
pub const PRODUCT_NAME: &str = "Otaq";

/// The command-line binary.
pub const COMMAND_NAME: &str = "otaq";

/// The releases on GitHub (d0140): each version's page holds its setup files.
pub const RELEASES_URL: &str = "https://github.com/otaq-io/otaq/releases";

/// Where tuq's installer is published, without its extension (`install.sh`, `install.ps1`; tuq decision 106): the one
/// place Otaq names it ([`crate::tuq::Installer::Published`]).
pub const TUQ_INSTALLER_URL: &str = "https://raw.githubusercontent.com/otaq-io/tuq/main/install";

/// A version's release page: `https://github.com/otaq-io/otaq/releases/tag/v0.2.0`.
pub fn release_page(version: &str) -> String {
    format!("{RELEASES_URL}/tag/v{version}")
}

/// The plugin namespace: the name of Otaq's hooks plugin for each tool (`otaq@otaq-local` in Codex).
pub const PLUGIN_NAMESPACE: &str = "otaq";

/// One of Otaq's workflow skills named in its namespace ([`PLUGIN_NAMESPACE`]), as a constant:
/// `own_skill!("validate")` is `otaq:validate` (tuq decision 063).
#[macro_export]
macro_rules! own_skill {
    ($name:literal) => {
        concat!("otaq", ":", $name)
    };
}

/// The palette key of the bundled Otaq themes, Otaq Dark and Otaq Light, as the design has it and as
/// d0069's settings stored both (d0070 stores `otaq-dark` and `otaq-light`).
pub const THEME_KEY: &str = "otaq";

/// The stored names of Otaq Dark and Otaq Light (d0070).
pub const THEME_DARK: &str = "otaq-dark";
pub const THEME_LIGHT: &str = "otaq-light";

/// The URL scheme the desktop app serves a comment's images on (tuq 004); `tauri.conf.json`'s CSP and the page's
/// `tauri.ts` spell it too.
pub const ATTACHMENT_SCHEME: &str = "otaq-attachment";

/// The prefix of every environment variable Otaq reads or sets.
pub const ENV_PREFIX: &str = "OTAQ_";

/// An environment variable name: `env_var("HOME")` → `OTAQ_HOME`.
pub fn env_var(suffix: &str) -> String {
    format!("{ENV_PREFIX}{suffix}")
}

/// The variable that tells an agent session which ticket it works on: `OTAQ_TICKET`.
pub fn ticket_env_var() -> String {
    env_var("TICKET")
}

/// The variable that says what an agent session is for when it isn't the ticket's agent: `OTAQ_ROLE`
/// (`validator`, `project_agent`). Hooks and the CLI read it (d0063, d0068).
pub fn role_env_var() -> String {
    env_var("ROLE")
}

/// [`role_env_var`]'s value in a validator session.
pub const ROLE_VALIDATOR: &str = "validator";
/// [`role_env_var`]'s value in a Project agent session.
pub const ROLE_PROJECT_AGENT: &str = "project_agent";
/// The ticket resource's database name, set where a project has ticket resources (d0087): `OTAQ_DB_NAME`.
pub fn db_name_env_var() -> String {
    env_var("DB_NAME")
}

/// The project's template database name (d0087): `OTAQ_DB_TEMPLATE`.
pub fn db_template_env_var() -> String {
    env_var("DB_TEMPLATE")
}

/// The ticket's own resource folder in the data folder (d0087): `OTAQ_RESOURCE_DIR`.
/// `OTAQ_PORT_<NAME>`: the port of the project's app `name` in a ticket (agents run the app), set in every app's command and in the
/// Shell. The name upper-cased, every character other than A–Z and 0–9 replaced by `_`: `web-admin` → `OTAQ_PORT_WEB_ADMIN`.
pub fn app_port_env_var(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    env_var(&format!("PORT_{name}"))
}

pub fn resource_dir_env_var() -> String {
    env_var("RESOURCE_DIR")
}

/// The data folder's folder of ticket resource folders: `res` (`res/<repo>/<KEY>`, d0087).
pub fn resource_dir_name() -> &'static str {
    "res"
}

/// The first part of every database name Otaq computes: `otaq` (`otaq_shop_shop_18`, d0087).
pub fn db_prefix() -> &'static str {
    COMMAND_NAME
}

/// The longest name a skill may have (the skill format's limit).
pub const SKILL_NAME_MAX: usize = 64;

/// The prefix of branches Otaq creates: `otaq/`.
pub fn branch_prefix() -> String {
    format!("{COMMAND_NAME}/")
}

/// The data folder's name in the user's home folder: `.otaq` (d0055).
pub fn data_dir_name() -> String {
    format!(".{COMMAND_NAME}")
}

/// The desktop app's binary, installed next to the command: `otaq-app`.
pub fn app_binary_name() -> String {
    format!("{COMMAND_NAME}-app{}", std::env::consts::EXE_SUFFIX)
}

/// The app's identifier (d0072): the macOS bundle's ID and the Windows Start-menu shortcut's AppUserModelID, under
/// which each shows its notifications (d0090).
pub const BUNDLE_ID: &str = "io.otaq.desktop";

/// What the app's update check asks for (UPD-04): the newest release's `latest.json`. Also the updater's endpoint in
/// `tauri.conf.json`, which a test keeps the same.
pub const LATEST_JSON_URL: &str =
    "https://github.com/otaq-io/otaq/releases/latest/download/latest.json";

/// The macOS bundle's folder name: `Otaq.app` (d0072).
pub fn bundle_folder_name() -> String {
    format!("{PRODUCT_NAME}.app")
}

/// The default flow's file (STG-03, d0108), shipped embedded; its contents are [`DEFAULT_FLOW_YAML`].
pub const DEFAULT_FLOW_FILE: &str = "otaq-default.yaml";
/// The contents of [`DEFAULT_FLOW_FILE`], read by [`crate::flow::default`].
pub const DEFAULT_FLOW_YAML: &str = include_str!("../flows/otaq-default.yaml");

/// A branch Otaq names: `branch("SHOP-40")` → `otaq/SHOP-40`.
pub fn branch(name: &str) -> String {
    format!("{}{name}", branch_prefix())
}

/// Where Otaq's index of the repos starts and ends in a home's `AGENTS.md` (tuq 121, [`crate::repos::home`]).
pub const REPOS_BLOCK_START: &str = "<!-- otaq:repos -->";
pub const REPOS_BLOCK_END: &str = "<!-- /otaq:repos -->";
/// The same markers in the home's `.gitignore`.
pub const REPOS_IGNORE_START: &str = "# otaq:repos";
pub const REPOS_IGNORE_END: &str = "# /otaq:repos";

/// The git identity of Otaq's own commits in a home it makes, when the user has none: `-c user.name=Otaq -c
/// user.email=otaq@localhost`.
pub fn git_identity_args() -> [String; 4] {
    [
        "-c".to_owned(),
        format!("user.name={PRODUCT_NAME}"),
        "-c".to_owned(),
        format!("user.email={COMMAND_NAME}@localhost"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants() {
        assert_eq!(PRODUCT_NAME, "Otaq");
        assert_eq!(COMMAND_NAME, "otaq");
        assert_eq!(PLUGIN_NAMESPACE, "otaq");
        assert_eq!(ENV_PREFIX, "OTAQ_");
        assert_eq!(
            own_skill!("validate"),
            format!("{PLUGIN_NAMESPACE}:validate")
        );
    }

    #[test]
    fn env_var_adds_the_prefix() {
        assert_eq!(env_var("HOME"), "OTAQ_HOME");
    }

    #[test]
    fn ticket_env_var_name() {
        assert_eq!(ticket_env_var(), "OTAQ_TICKET");
        assert_eq!(role_env_var(), "OTAQ_ROLE");
    }

    #[test]
    fn branch_names() {
        assert_eq!(branch_prefix(), "otaq/");
        assert_eq!(branch("SHOP-40"), "otaq/SHOP-40");
    }

    #[test]
    fn app_binary() {
        assert!(app_binary_name().starts_with("otaq-app"));
    }

    #[test]
    fn resource_names() {
        assert_eq!(db_name_env_var(), "OTAQ_DB_NAME");
        assert_eq!(db_template_env_var(), "OTAQ_DB_TEMPLATE");
        assert_eq!(resource_dir_env_var(), "OTAQ_RESOURCE_DIR");
        assert_eq!(app_port_env_var("api"), "OTAQ_PORT_API");
        assert_eq!(app_port_env_var("web-admin"), "OTAQ_PORT_WEB_ADMIN");
        assert_eq!(app_port_env_var("Web.2"), "OTAQ_PORT_WEB_2");
        assert_eq!(resource_dir_name(), "res");
        assert_eq!(db_prefix(), "otaq");
    }

    #[test]
    fn data_dir_name_is_hidden() {
        assert_eq!(data_dir_name(), ".otaq");
    }
}
