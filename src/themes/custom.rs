use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::colors::{Color, ColorCode, TextAttrs};
use crate::modules::{
    BatteryScheme, CargoScheme, ClaudeCodeScheme, CmdScheme, CwdScheme, DiffScheme,
    ErrorMessageScheme, ExitCodeScheme, GitScheme, HostScheme, JavaScheme, JobsScheme,
    KubernetesScheme, LastCmdDurationScheme, LocalIpScheme, MemoryUsageScheme, NodeScheme, OsKind,
    OsScheme, PrScheme, PythonScheme, ReadOnlyScheme, ShellScheme, SpacerScheme, SudoScheme,
    TailscaleScheme, TimeScheme, UnknownScheme, UsageScheme, UserScheme,
};
use crate::themes::{bundled_theme, theme_path, CompleteTheme, DefaultColors, RAINBOW};
use crate::update::UpdateScheme;

/// The theme prompts are drawn with: a theme file, loaded once per process by
/// [`CustomTheme::load`] or [`CustomTheme::load_for_config`].
#[derive(Clone)]
pub struct CustomTheme;

static THEME: OnceLock<CustomThemeImpl> = OnceLock::new();

#[derive(Debug, Error)]
pub enum CustomThemeError {
    #[error("could not open theme file {}", path.display())]
    Open {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("theme file {} could not be parsed", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("theme file {} has invalid values: {details}", path.display())]
    Invalid { path: PathBuf, details: String },
}

#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum ColorsJson {
    Named(String),
    Code(u8),
}

#[derive(Deserialize)]
struct DefaultColorsJson {
    fg: ColorsJson,
    bg: ColorsJson,
}

#[derive(Deserialize)]
struct CustomThemeImpl {
    defaults: DefaultColorsJson,
    modules: HashMap<String, HashMap<String, Value>>,
}

impl CustomThemeImpl {
    fn get_property(&self, module: &str, property: &str) -> Option<&Value> {
        self.modules
            .get(module)
            .and_then(|module| module.get(property))
    }

    fn text_attrs(&self, modules: &[&str], fg_property: &str) -> TextAttrs {
        let [bold, italic, underline] = TEXT_ATTRIBUTES.map(|attr| {
            text_attribute_key(fg_property, attr)
                .and_then(|key| {
                    modules
                        .iter()
                        .find_map(|module| self.get_property(module, &key)?.as_bool())
                })
                .unwrap_or(false)
        });
        TextAttrs {
            bold,
            italic,
            underline,
        }
    }

    fn validate(&self) -> Result<(), String> {
        validate_color_json("defaults.fg", &self.defaults.fg)?;
        validate_color_json("defaults.bg", &self.defaults.bg)?;

        for (module, properties) in &self.modules {
            for (property, value) in properties {
                let path = format!("modules.{module}.{property}");
                match infer_theme_property_kind(property) {
                    Some(ThemePropertyKind::Color) => validate_color_value(&path, value)?,
                    Some(ThemePropertyKind::ColorList) => validate_color_list(&path, value)?,
                    Some(ThemePropertyKind::String) => validate_string(&path, value)?,
                    Some(ThemePropertyKind::Bool) => validate_bool(&path, value)?,
                    None => {}
                }
            }
        }

        Ok(())
    }
}

impl CustomTheme {
    pub fn load(path: impl AsRef<Path>) -> Result<(), CustomThemeError> {
        let path = path.as_ref();
        let file = File::open(path).map_err(|source| CustomThemeError::Open {
            path: path.to_path_buf(),
            source,
        })?;
        let theme: CustomThemeImpl =
            serde_json::from_reader(file).map_err(|source| CustomThemeError::Parse {
                path: path.to_path_buf(),
                source,
            })?;

        theme
            .validate()
            .map_err(|details| CustomThemeError::Invalid {
                path: path.to_path_buf(),
                details,
            })?;

        let _ = THEME.set(theme);
        Ok(())

        // todo: figure out why this is being set twice...
        // match THEME.set(theme) {
        //     Ok(()) => {
        //         println!("{:?} | finish custom theme load {x}", thread_id);
        //     }
        //     Err(e) => {
        //         println!("{:?} | failed to set custom theme? {:?}, {x}", thread_id, e);
        //     }
        // }
    }

    /// Loads the theme file a config's `theme` value names (see
    /// [`theme_path`]), or the bundled theme of that name when its file is not
    /// in the config directory.
    pub fn load_for_config(config_dir: &Path, theme: &str) -> Result<(), CustomThemeError> {
        let path = theme_path(config_dir, theme);
        if let Some(bundled) = bundled_theme(config_dir, &path) {
            if path.symlink_metadata().is_err() {
                Self::set_bundled(bundled);
                return Ok(());
            }
        }
        Self::load(&path)
    }

    /// Loads the bundled rainbow theme, which a prompt falls back to when its
    /// config or theme can't be loaded.
    pub fn load_fallback() {
        Self::set_bundled(RAINBOW);
    }

    fn set_bundled(text: &str) {
        let theme: CustomThemeImpl =
            serde_json::from_str(text).expect("bundled themes are valid theme files");
        let _ = THEME.set(theme);
    }

    pub fn get_color(module: &str, color: &str) -> Option<Color> {
        let theme = THEME.get().expect("custom theme not set");
        theme.get_property(module, color).and_then(color_from_value)
    }

    pub fn get_colors(module: &str, property: &str) -> Option<Vec<Color>> {
        let theme = THEME.get().expect("custom theme not set");
        let value = theme.get_property(module, property);

        value.and_then(|value| {
            value
                .as_array()
                .and_then(|array| array.iter().map(color_from_value).collect())
        })
    }

    pub fn get_str(module: &str, property: &str) -> Option<String> {
        let theme = THEME.get().expect("custom theme not set");
        theme
            .get_property(module, property)
            .and_then(|value| value.as_str())
            .map(|s| s.to_string())
    }

    /// The attributes set for the text drawn in `fg_property`, e.g.
    /// `clean_bold` for `clean_fg`. Each is read from the first of `modules`
    /// that sets it, so a renamed module's old key still counts.
    pub fn get_text_attrs(modules: &[&str], fg_property: &str) -> TextAttrs {
        let theme = THEME.get().expect("custom theme not set");
        theme.text_attrs(modules, fg_property)
    }
}

impl DefaultColors for CustomTheme {
    fn default_bg() -> Color {
        let theme = THEME.get().expect("custom theme not set");
        color_from_json(&theme.defaults.bg).unwrap_or(Color(0))
    }

    fn default_fg() -> Color {
        let theme = THEME.get().expect("custom theme not set");
        color_from_json(&theme.defaults.fg).unwrap_or(Color(15))
    }
}

impl CompleteTheme for CustomTheme {}

/// A string property such as an icon, falling back to `default` when the
/// theme does not set it. An empty string is kept, so a theme can hide the
/// icon.
fn icon_from_json(module: &str, property: &str, default: &'static str) -> &'static str {
    CustomTheme::get_str(module, property)
        .map(|str| str.leak() as &'static str)
        .unwrap_or(default)
}

/// Per-module override of the marker shown next to a mise-managed version,
/// falling back to the shared default when the theme does not set one.
fn mise_icon_from_json(module: &str) -> &'static str {
    icon_from_json(module, "mise_icon", crate::mise::DEFAULT_ICON)
}

/// Like [`icon_from_json`], also checking the key a renamed module used to be
/// themed under.
fn icon_from_json_or(
    module: &str,
    old_module: &str,
    property: &str,
    default: &'static str,
) -> &'static str {
    CustomTheme::get_str(module, property)
        .or_else(|| CustomTheme::get_str(old_module, property))
        .map(|str| str.leak() as &'static str)
        .unwrap_or(default)
}

/// Like [`mise_icon_from_json`], also checking the key a renamed module used
/// to be themed under.
fn mise_icon_from_json_or(module: &str, old_module: &str) -> &'static str {
    icon_from_json_or(module, old_module, "mise_icon", crate::mise::DEFAULT_ICON)
}

macro_rules! color_from_json {
    ($function:ident, $module:ident, $property:ident, $default:ident) => {
        fn $function() -> Color {
            Self::get_color(stringify!($module), stringify!($property))
                .unwrap_or_else(Self::$default)
                .with_attrs(Self::get_text_attrs(
                    &[stringify!($module)],
                    stringify!($property),
                ))
        }
    };
}

/// Defines an icon getter that reads `$module.$property` and falls back to the
/// scheme's `$default` constant.
macro_rules! icon_from_json {
    ($function:ident, $module:ident, $property:ident, $default:ident) => {
        fn $function() -> &'static str {
            icon_from_json(stringify!($module), stringify!($property), Self::$default)
        }
    };
}

impl BatteryScheme for CustomTheme {
    color_from_json!(battery_fg, battery, fg, alert_fg);
    color_from_json!(battery_bg, battery, bg, alert_bg);

    icon_from_json!(battery_full_icon, battery, full_icon, BATTERY_FULL_ICON);
    icon_from_json!(
        battery_charging_icon,
        battery,
        charging_icon,
        BATTERY_CHARGING_ICON
    );
    icon_from_json!(
        battery_discharging_icon,
        battery,
        discharging_icon,
        BATTERY_DISCHARGING_ICON
    );
    icon_from_json!(
        battery_unknown_icon,
        battery,
        unknown_icon,
        BATTERY_UNKNOWN_ICON
    );
    icon_from_json!(battery_empty_icon, battery, empty_icon, BATTERY_EMPTY_ICON);
}

impl JavaScheme for CustomTheme {
    // `sdkman` is the name this module had before it learned about mise; it is
    // still honoured so existing theme files keep working.
    fn java_fg() -> Color {
        Self::get_color("java", "fg")
            .or_else(|| Self::get_color("sdkman", "fg"))
            .unwrap_or_else(Self::default_fg)
            .with_attrs(Self::get_text_attrs(&["java", "sdkman"], "fg"))
    }

    fn java_bg() -> Color {
        Self::get_color("java", "bg")
            .or_else(|| Self::get_color("sdkman", "bg"))
            .unwrap_or_else(Self::default_bg)
    }

    fn mise_icon() -> &'static str {
        mise_icon_from_json("java")
    }

    fn icon() -> &'static str {
        icon_from_json_or("java", "sdkman", "icon", Self::JAVA_ICON)
    }
}

impl NodeScheme for CustomTheme {
    // `nvm` is the name this module had before it was renamed; it is still
    // honoured so existing theme files keep working.
    fn node_fg() -> Color {
        Self::get_color("node", "fg")
            .or_else(|| Self::get_color("nvm", "fg"))
            .unwrap_or_else(Self::default_fg)
            .with_attrs(Self::get_text_attrs(&["node", "nvm"], "fg"))
    }

    fn node_bg() -> Color {
        Self::get_color("node", "bg")
            .or_else(|| Self::get_color("nvm", "bg"))
            .unwrap_or_else(Self::default_bg)
    }

    fn node_inactive_bg() -> Color {
        Self::get_color("node", "inactive_bg")
            .or_else(|| Self::get_color("nvm", "inactive_bg"))
            .unwrap_or_else(Self::default_bg)
    }

    fn mise_icon() -> &'static str {
        mise_icon_from_json_or("node", "nvm")
    }

    fn icon() -> &'static str {
        icon_from_json_or("node", "nvm", "icon", Self::NODE_ICON)
    }
}

impl CargoScheme for CustomTheme {
    color_from_json!(cargo_fg, cargo, fg, default_fg);
    color_from_json!(cargo_bg, cargo, bg, default_bg);

    fn mise_icon() -> &'static str {
        mise_icon_from_json("cargo")
    }

    icon_from_json!(icon, cargo, icon, CARGO_ICON);
}

impl ClaudeCodeScheme for CustomTheme {
    color_from_json!(claude_model_fg, claude_model, fg, default_fg);
    color_from_json!(claude_model_bg, claude_model, bg, default_bg);
    color_from_json!(
        claude_model_effort_fg,
        claude_model,
        effort_fg,
        claude_model_fg
    );
    icon_from_json!(claude_model_icon, claude_model, icon, CLAUDE_MODEL_ICON);
    icon_from_json!(claude_fast_icon, claude_model, fast_icon, CLAUDE_FAST_ICON);

    color_from_json!(claude_context_fg, claude_context, fg, default_fg);
    color_from_json!(claude_context_bg, claude_context, bg, default_bg);
    color_from_json!(
        claude_context_threshold_bg,
        claude_context,
        threshold_bg,
        alert_bg
    );
    icon_from_json!(
        claude_context_icon,
        claude_context,
        icon,
        CLAUDE_CONTEXT_ICON
    );

    color_from_json!(claude_cost_fg, claude_cost, fg, default_fg);
    color_from_json!(claude_cost_bg, claude_cost, bg, default_bg);

    color_from_json!(claude_duration_fg, claude_duration, fg, default_fg);
    color_from_json!(claude_duration_bg, claude_duration, bg, default_bg);
    icon_from_json!(
        claude_duration_icon,
        claude_duration,
        icon,
        CLAUDE_DURATION_ICON
    );

    color_from_json!(claude_cache_fg, claude_cache, fg, default_fg);
    color_from_json!(claude_cache_warm_bg, claude_cache, warm_bg, default_bg);
    color_from_json!(
        claude_cache_cold_bg,
        claude_cache,
        cold_bg,
        claude_cache_warm_bg
    );
    icon_from_json!(claude_cache_icon, claude_cache, icon, CLAUDE_CACHE_ICON);

    color_from_json!(claude_vim_fg, claude_vim, fg, default_fg);
    color_from_json!(claude_vim_normal_bg, claude_vim, normal_bg, default_bg);
    color_from_json!(
        claude_vim_insert_bg,
        claude_vim,
        insert_bg,
        claude_vim_normal_bg
    );
    color_from_json!(
        claude_vim_visual_bg,
        claude_vim,
        visual_bg,
        claude_vim_normal_bg
    );
    icon_from_json!(claude_vim_icon, claude_vim, icon, CLAUDE_VIM_ICON);

    color_from_json!(claude_agent_fg, claude_agent, fg, default_fg);
    color_from_json!(claude_agent_bg, claude_agent, bg, default_bg);
    icon_from_json!(claude_agent_icon, claude_agent, icon, CLAUDE_AGENT_ICON);

    color_from_json!(claude_session_fg, claude_session, fg, default_fg);
    color_from_json!(claude_session_bg, claude_session, bg, default_bg);
    icon_from_json!(
        claude_session_icon,
        claude_session,
        icon,
        CLAUDE_SESSION_ICON
    );
}

impl ErrorMessageScheme for CustomTheme {
    color_from_json!(error_message_fg, error, fg, alert_fg);
    color_from_json!(error_message_bg, error, bg, alert_bg);
}

impl UnknownScheme for CustomTheme {
    color_from_json!(unknown_fg, unknown, fg, alert_fg);
    color_from_json!(unknown_bg, unknown, bg, alert_bg);
}

impl UpdateScheme for CustomTheme {
    color_from_json!(update_fg, update, fg, default_fg);
    color_from_json!(update_bg, update, bg, default_bg);

    icon_from_json!(update_icon, update, icon, DEFAULT_ICON);
}

impl CmdScheme for CustomTheme {
    color_from_json!(cmd_passed_fg, cmd, passed_fg, default_fg);
    color_from_json!(cmd_passed_bg, cmd, passed_bg, default_bg);

    // An unset failure style inverts the default colours.
    color_from_json!(cmd_failed_bg, cmd, failed_bg, default_fg);
    color_from_json!(cmd_failed_fg, cmd, failed_fg, default_bg);

    icon_from_json!(cmd_user_symbol, cmd, user_symbol, DEFAULT_USER_SYMBOL);
    icon_from_json!(cmd_root_symbol, cmd, root_symbol, DEFAULT_ROOT_SYMBOL);
}

impl CwdScheme for CustomTheme {
    color_from_json!(path_fg, cwd, path_fg, default_fg);
    fn path_bg_colors() -> Vec<Color> {
        Self::get_colors("cwd", "bg_colors").unwrap_or(vec![Self::default_bg()])
    }

    icon_from_json!(cwd_home_icon, cwd, home_icon, CWD_HOME_ICON);
    icon_from_json!(cwd_root_icon, cwd, root_icon, CWD_ROOT_ICON);
    icon_from_json!(cwd_ellipsis_icon, cwd, ellipsis_icon, CWD_ELLIPSIS_ICON);
}

impl LastCmdDurationScheme for CustomTheme {
    color_from_json!(time_bg, last_cmd_duration, bg, default_bg);
    color_from_json!(time_fg, last_cmd_duration, fg, default_fg);

    icon_from_json!(time_icon, last_cmd_duration, time_icon, DEFAULT_TIME_ICON);
}

impl ExitCodeScheme for CustomTheme {
    color_from_json!(exit_code_bg, exit_code, bg, default_bg);
    color_from_json!(exit_code_fg, exit_code, fg, default_fg);
}

impl GitScheme for CustomTheme {
    color_from_json!(git_remote_bg, git, remote_bg, default_bg);
    color_from_json!(git_remote_fg, git, remote_fg, default_fg);
    color_from_json!(git_staged_bg, git, staged_bg, default_bg);
    color_from_json!(git_staged_fg, git, staged_fg, default_fg);
    color_from_json!(git_notstaged_bg, git, notstaged_bg, default_bg);
    color_from_json!(git_notstaged_fg, git, notstaged_fg, default_fg);
    color_from_json!(git_untracked_bg, git, untracked_bg, default_bg);
    color_from_json!(git_untracked_fg, git, untracked_fg, default_fg);
    color_from_json!(git_conflicted_bg, git, conflicted_bg, default_bg);
    color_from_json!(git_conflicted_fg, git, conflicted_fg, default_fg);
    color_from_json!(git_repo_clean_bg, git, clean_bg, default_bg);
    color_from_json!(git_repo_clean_fg, git, clean_fg, default_fg);
    color_from_json!(git_repo_dirty_bg, git, dirty_bg, default_bg);
    color_from_json!(git_repo_dirty_fg, git, dirty_fg, default_fg);

    icon_from_json!(git_worktree_icon, git, worktree_icon, DEFAULT_WORKTREE_ICON);
    icon_from_json!(git_branch_icon, git, branch_icon, DEFAULT_BRANCH_ICON);
    icon_from_json!(
        git_linked_worktree_icon,
        git,
        linked_worktree_icon,
        DEFAULT_LINKED_WORKTREE_ICON
    );
    icon_from_json!(git_detached_icon, git, detached_icon, DEFAULT_DETACHED_ICON);
    icon_from_json!(git_notstaged_icon, git, notstaged_icon, NOT_STAGED_SYMBOL);
    icon_from_json!(git_untracked_icon, git, untracked_icon, UNTRACKED_SYMBOL);
    icon_from_json!(git_staged_icon, git, staged_icon, STAGED_SYMBOL);
    icon_from_json!(git_conflicted_icon, git, conflicted_icon, CONFLICTED_SYMBOL);
    icon_from_json!(git_remote_icon, git, remote_icon, DEFAULT_REMOTE_ICON);
    icon_from_json!(git_ahead_icon, git, ahead_icon, DEFAULT_AHEAD_ICON);
    icon_from_json!(git_behind_icon, git, behind_icon, DEFAULT_BEHIND_ICON);
}

impl PrScheme for CustomTheme {
    color_from_json!(pr_draft_bg, pr, draft_bg, default_bg);
    color_from_json!(pr_draft_fg, pr, draft_fg, default_fg);
    color_from_json!(pr_open_bg, pr, open_bg, default_bg);
    color_from_json!(pr_open_fg, pr, open_fg, default_fg);
    color_from_json!(pr_merged_bg, pr, merged_bg, default_bg);
    color_from_json!(pr_merged_fg, pr, merged_fg, default_fg);
    color_from_json!(pr_closed_bg, pr, closed_bg, default_bg);
    color_from_json!(pr_closed_fg, pr, closed_fg, default_fg);

    color_from_json!(pr_status_success_fg, pr, status_success_fg, default_fg);
    color_from_json!(pr_status_failure_fg, pr, status_failure_fg, default_fg);
    color_from_json!(pr_status_pending_fg, pr, status_pending_fg, default_fg);
    color_from_json!(pr_review_pending_fg, pr, review_pending_fg, default_fg);
    color_from_json!(pr_review_commented_fg, pr, review_commented_fg, default_fg);
    color_from_json!(
        pr_review_changes_requested_fg,
        pr,
        review_changes_requested_fg,
        default_fg
    );
    color_from_json!(pr_review_approved_fg, pr, review_approved_fg, default_fg);
    fn pr_diff_added_fg() -> Color {
        Self::get_color("pr_diff", "added_fg")
            .unwrap_or(Self::PR_DIFF_ADDED_FG)
            .with_attrs(Self::get_text_attrs(&["pr_diff"], "added_fg"))
    }
    fn pr_diff_removed_fg() -> Color {
        Self::get_color("pr_diff", "removed_fg")
            .unwrap_or(Self::PR_DIFF_REMOVED_FG)
            .with_attrs(Self::get_text_attrs(&["pr_diff"], "removed_fg"))
    }
    color_from_json!(pr_diff_bg, pr_diff, bg, default_bg);
    icon_from_json!(pr_diff_icon, pr_diff, icon, PR_DIFF_ICON);

    icon_from_json!(pr_icon, pr, icon, PR_ICON);
    icon_from_json!(pr_status_icon, pr, status_icon, PR_STATUS_ICON);
    icon_from_json!(
        pr_review_pending_icon,
        pr,
        review_pending_icon,
        PR_REVIEW_PENDING_ICON
    );
    icon_from_json!(
        pr_review_commented_icon,
        pr,
        review_commented_icon,
        PR_REVIEW_COMMENTED_ICON
    );
    icon_from_json!(
        pr_review_changes_requested_icon,
        pr,
        review_changes_requested_icon,
        PR_REVIEW_CHANGES_REQUESTED_ICON
    );
    icon_from_json!(
        pr_review_approved_icon,
        pr,
        review_approved_icon,
        PR_REVIEW_APPROVED_ICON
    );
}

impl PythonScheme for CustomTheme {
    // `py` is the key this module had before it was renamed; it is still
    // honoured so existing theme files keep working.
    fn pyenv_fg() -> Color {
        Self::get_color("python", "env_fg")
            .or_else(|| Self::get_color("py", "env_fg"))
            .unwrap_or_else(Self::default_fg)
            .with_attrs(Self::get_text_attrs(&["python", "py"], "env_fg"))
    }

    fn pyenv_bg() -> Color {
        Self::get_color("python", "env_bg")
            .or_else(|| Self::get_color("py", "env_bg"))
            .unwrap_or_else(Self::default_bg)
    }

    fn pyver_fg() -> Color {
        Self::get_color("python", "version_fg")
            .or_else(|| Self::get_color("py", "version_fg"))
            .unwrap_or_else(Self::default_fg)
            .with_attrs(Self::get_text_attrs(&["python", "py"], "version_fg"))
    }

    fn pyver_bg() -> Color {
        Self::get_color("python", "version_bg")
            .or_else(|| Self::get_color("py", "version_bg"))
            .unwrap_or_else(Self::default_bg)
    }

    fn mise_icon() -> &'static str {
        mise_icon_from_json_or("python", "py")
    }

    fn python_icon() -> &'static str {
        icon_from_json_or("python", "py", "icon", Self::PYTHON_ICON)
    }

    fn python_pyproject_icon() -> &'static str {
        icon_from_json_or(
            "python",
            "py",
            "pyproject_icon",
            Self::PYTHON_PYPROJECT_ICON,
        )
    }
}

impl ReadOnlyScheme for CustomTheme {
    color_from_json!(readonly_fg, readonly, fg, default_fg);
    color_from_json!(readonly_bg, readonly, bg, default_bg);

    icon_from_json!(readonly_symbol, readonly, icon, READONLY_ICON);
}

impl SpacerScheme for CustomTheme {
    color_from_json!(color_fg, spacer, fg, default_fg);
    color_from_json!(color_bg, spacer, bg, default_bg);
}

impl HostScheme for CustomTheme {
    color_from_json!(hostname_bg, hostname, bg, default_bg);
    color_from_json!(hostname_fg, hostname, fg, default_fg);
}

// `claude_lines` is the name this module had before it also showed the
// working tree's diff; it is still honoured so existing theme files keep
// working.
impl DiffScheme for CustomTheme {
    fn diff_added_fg() -> Color {
        Self::get_color("diff", "added_fg")
            .or_else(|| Self::get_color("claude_lines", "added_fg"))
            .unwrap_or(Self::DIFF_ADDED_FG)
            .with_attrs(Self::get_text_attrs(&["diff", "claude_lines"], "added_fg"))
    }

    fn diff_removed_fg() -> Color {
        Self::get_color("diff", "removed_fg")
            .or_else(|| Self::get_color("claude_lines", "removed_fg"))
            .unwrap_or(Self::DIFF_REMOVED_FG)
            .with_attrs(Self::get_text_attrs(
                &["diff", "claude_lines"],
                "removed_fg",
            ))
    }

    fn diff_bg() -> Color {
        Self::get_color("diff", "bg")
            .or_else(|| Self::get_color("claude_lines", "bg"))
            .unwrap_or_else(Self::default_bg)
    }

    icon_from_json!(diff_icon, diff, icon, DIFF_ICON);
}

impl JobsScheme for CustomTheme {
    color_from_json!(jobs_bg, jobs, bg, default_bg);
    color_from_json!(jobs_fg, jobs, fg, default_fg);

    icon_from_json!(jobs_symbol, jobs, icon, JOBS_ICON);
}

impl TailscaleScheme for CustomTheme {
    color_from_json!(tailscale_bg, tailscale, bg, default_bg);
    color_from_json!(tailscale_fg, tailscale, fg, default_fg);

    icon_from_json!(tailscale_icon, tailscale, icon, TAILSCALE_ICON);
    icon_from_json!(
        tailscale_status_icon,
        tailscale,
        status_icon,
        TAILSCALE_STATUS_ICON
    );

    fn tailscale_connected_fg() -> Color {
        Self::tailscale_state_fg("connected_fg", Self::TAILSCALE_CONNECTED_FG)
    }
    fn tailscale_connecting_fg() -> Color {
        Self::tailscale_state_fg("connecting_fg", Self::TAILSCALE_CONNECTING_FG)
    }
    fn tailscale_disconnected_fg() -> Color {
        Self::tailscale_state_fg("disconnected_fg", Self::TAILSCALE_DISCONNECTED_FG)
    }
    fn tailscale_needs_login_fg() -> Color {
        Self::tailscale_state_fg("needs_login_fg", Self::TAILSCALE_NEEDS_LOGIN_FG)
    }
}

impl CustomTheme {
    fn tailscale_state_fg(property: &str, default: Color) -> Color {
        Self::get_color("tailscale", property)
            .unwrap_or(default)
            .with_attrs(Self::get_text_attrs(&["tailscale"], property))
    }
}

impl KubernetesScheme for CustomTheme {
    color_from_json!(kubernetes_bg, kubernetes, bg, default_bg);
    color_from_json!(kubernetes_fg, kubernetes, fg, default_fg);

    icon_from_json!(kubernetes_icon, kubernetes, icon, KUBERNETES_ICON);
}

impl SudoScheme for CustomTheme {
    color_from_json!(sudo_bg, sudo, bg, default_bg);
    color_from_json!(sudo_fg, sudo, fg, default_fg);

    icon_from_json!(sudo_symbol, sudo, symbol, SUDO_SYMBOL);
}

impl LocalIpScheme for CustomTheme {
    color_from_json!(local_ip_bg, local_ip, bg, default_bg);
    color_from_json!(local_ip_fg, local_ip, fg, default_fg);
}

impl OsScheme for CustomTheme {
    color_from_json!(os_bg, os, bg, default_bg);
    color_from_json!(os_fg, os, fg, default_fg);

    fn os_symbol(kind: OsKind) -> &'static str {
        CustomTheme::get_str("os", kind.theme_key())
            .or_else(|| CustomTheme::get_str("os", "symbol"))
            .map(|symbol| symbol.leak() as &'static str)
            .unwrap_or_else(|| kind.default_symbol())
    }
}

impl MemoryUsageScheme for CustomTheme {
    color_from_json!(memory_usage_fg, memory_usage, fg, default_fg);
    color_from_json!(memory_usage_bg, memory_usage, bg, default_bg);

    icon_from_json!(memory_usage_icon, memory_usage, icon, MEMORY_USAGE_ICON);
}

impl ShellScheme for CustomTheme {
    color_from_json!(shellname_bg, shell, bg, default_bg);
    color_from_json!(shellname_fg, shell, fg, default_fg);
}

impl UserScheme for CustomTheme {
    color_from_json!(username_root_bg, username, root_bg, default_bg);
    color_from_json!(username_bg, username, bg, default_bg);
    color_from_json!(username_fg, username, fg, default_fg);
}

impl TimeScheme for CustomTheme {
    color_from_json!(time_bg, time, bg, default_bg);
    color_from_json!(time_fg, time, fg, default_fg);
}

impl UsageScheme for CustomTheme {
    color_from_json!(claude_usage_bg, ai_usage, claude_bg, default_bg);
    color_from_json!(claude_usage_fg, ai_usage, claude_fg, default_fg);
    color_from_json!(codex_usage_bg, ai_usage, codex_bg, default_bg);
    color_from_json!(codex_usage_fg, ai_usage, codex_fg, default_fg);
    color_from_json!(usage_threshold_bg, ai_usage, threshold_bg, alert_bg);

    icon_from_json!(claude_usage_icon, ai_usage, claude_icon, CLAUDE_USAGE_ICON);
    icon_from_json!(codex_usage_icon, ai_usage, codex_icon, CODEX_USAGE_ICON);
    icon_from_json!(
        usage_loading_icon,
        ai_usage,
        loading_icon,
        USAGE_LOADING_ICON
    );
    icon_from_json!(
        usage_not_installed_icon,
        ai_usage,
        not_installed_icon,
        USAGE_NOT_INSTALLED_ICON
    );
    icon_from_json!(
        usage_logged_out_icon,
        ai_usage,
        logged_out_icon,
        USAGE_LOGGED_OUT_ICON
    );
    icon_from_json!(
        usage_unreadable_icon,
        ai_usage,
        unreadable_icon,
        USAGE_UNREADABLE_ICON
    );
    icon_from_json!(usage_reset_icon, ai_usage, reset_icon, USAGE_RESET_ICON);
}

/// Checks a theme file's contents the way [`CustomTheme::load`] does.
pub(crate) fn validate_theme(value: &Value) -> Result<(), String> {
    let theme: CustomThemeImpl =
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    theme.validate()
}

/// The colour a theme colour value (a name, a number or `"none"`) stands for.
pub(crate) fn color_code(value: &Value) -> Option<ColorCode> {
    color_from_value(value).map(Color::code)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThemePropertyKind {
    Color,
    ColorList,
    String,
    Bool,
}

/// The text attributes every `fg` / `<prefix>_fg` colour can take, as
/// `bold` / `<prefix>_bold` and so on.
pub(crate) const TEXT_ATTRIBUTES: [&str; 3] = ["bold", "italic", "underline"];

/// The property that sets `attr` on the text drawn in `fg_property`, or
/// `None` when it is not a text colour.
pub(crate) fn text_attribute_key(fg_property: &str, attr: &str) -> Option<String> {
    if fg_property == "fg" {
        Some(attr.to_string())
    } else {
        fg_property
            .strip_suffix("_fg")
            .map(|prefix| format!("{prefix}_{attr}"))
    }
}

/// The text colour a `bold` / `<prefix>_bold` (and so on) property applies
/// to, or `None` when `property` is not a text attribute.
pub(crate) fn text_attribute_color(property: &str) -> Option<String> {
    TEXT_ATTRIBUTES.iter().find_map(|attr| {
        if property == *attr {
            return Some("fg".to_string());
        }
        let prefix = property.strip_suffix(attr)?.strip_suffix('_')?;
        Some(format!("{prefix}_fg"))
    })
}

fn is_text_attribute(property: &str) -> bool {
    text_attribute_color(property).is_some()
}

pub(crate) fn infer_theme_property_kind(property: &str) -> Option<ThemePropertyKind> {
    if property == "bg_colors" || property.ends_with("_colors") {
        Some(ThemePropertyKind::ColorList)
    } else if property == "icon"
        || property == "symbol"
        || property.ends_with("_icon")
        || property.ends_with("_symbol")
    {
        Some(ThemePropertyKind::String)
    } else if property == "fg"
        || property == "bg"
        || property.ends_with("_fg")
        || property.ends_with("_bg")
    {
        Some(ThemePropertyKind::Color)
    } else if is_text_attribute(property) {
        Some(ThemePropertyKind::Bool)
    } else {
        None
    }
}

fn validate_color_value(path: &str, value: &Value) -> Result<(), String> {
    let color = serde_json::from_value::<ColorsJson>(value.to_owned())
        .map_err(|_| format!("expected color name, 0-255 color code or \"none\" at {path}"))?;
    validate_color_json(path, &color)
}

fn validate_color_list(path: &str, value: &Value) -> Result<(), String> {
    let colors = value
        .as_array()
        .ok_or_else(|| format!("expected an array of colors at {path}"))?;

    if colors.is_empty() {
        return Err(format!("expected at least one color at {path}"));
    }

    for (idx, color) in colors.iter().enumerate() {
        validate_color_value(&format!("{path}[{idx}]"), color)?;
    }

    Ok(())
}

fn validate_color_json(path: &str, color: &ColorsJson) -> Result<(), String> {
    match color {
        ColorsJson::Named(name) if Color::from_name(name).is_none() => {
            Err(format!("unknown color '{name}' at {path}"))
        }
        ColorsJson::Named(_) | ColorsJson::Code(_) => Ok(()),
    }
}

fn validate_string(path: &str, value: &Value) -> Result<(), String> {
    value
        .as_str()
        .map(|_| ())
        .ok_or_else(|| format!("expected string at {path}"))
}

fn validate_bool(path: &str, value: &Value) -> Result<(), String> {
    value
        .as_bool()
        .map(|_| ())
        .ok_or_else(|| format!("expected true or false at {path}"))
}

fn color_from_value(value: &Value) -> Option<Color> {
    let color = serde_json::from_value::<ColorsJson>(value.to_owned()).ok()?;
    color_from_json(&color)
}

fn color_from_json(color: &ColorsJson) -> Option<Color> {
    match color {
        ColorsJson::Named(name) => Color::from_name(name),
        ColorsJson::Code(code) => Some(Color(*code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_theme_property_kind_from_property_name() {
        assert_eq!(
            infer_theme_property_kind("remote_bg"),
            Some(ThemePropertyKind::Color)
        );
        assert_eq!(
            infer_theme_property_kind("status_success_fg"),
            Some(ThemePropertyKind::Color)
        );
        assert_eq!(
            infer_theme_property_kind("bg_colors"),
            Some(ThemePropertyKind::ColorList)
        );
        assert_eq!(
            infer_theme_property_kind("status_icon"),
            Some(ThemePropertyKind::String)
        );
        assert_eq!(
            infer_theme_property_kind("user_symbol"),
            Some(ThemePropertyKind::String)
        );
        assert_eq!(infer_theme_property_kind("display_name"), None);
    }

    #[test]
    fn padding_in_a_theme_is_ignored() {
        // Themes written for v0.23.0 may set `padding`, a widget option.
        assert_eq!(infer_theme_property_kind("padding"), None);
        for padding in [
            Value::from("small"),
            Value::from("wide"),
            Value::from(1),
            Value::Null,
        ] {
            let file = theme(serde_json::json!({
                "git": { "padding": padding.clone() },
                "py": { "padding": padding },
            }));
            assert!(validate_theme(&file).is_ok(), "{file}");
        }
    }

    #[test]
    fn text_attributes_are_booleans_named_after_their_colour() {
        for property in [
            "bold",
            "italic",
            "underline",
            "clean_bold",
            "status_success_italic",
        ] {
            assert_eq!(
                infer_theme_property_kind(property),
                Some(ThemePropertyKind::Bool),
                "{property}"
            );
        }
        assert_eq!(infer_theme_property_kind("unbold"), None);
        assert_eq!(infer_theme_property_kind("bolder"), None);

        assert_eq!(text_attribute_key("fg", "bold").as_deref(), Some("bold"));
        assert_eq!(
            text_attribute_key("clean_fg", "underline").as_deref(),
            Some("clean_underline")
        );
        assert_eq!(text_attribute_key("clean_bg", "bold"), None);
        assert_eq!(text_attribute_key("icon", "bold"), None);

        assert_eq!(text_attribute_color("italic").as_deref(), Some("fg"));
        assert_eq!(
            text_attribute_color("status_success_underline").as_deref(),
            Some("status_success_fg")
        );
        assert_eq!(text_attribute_color("unbold"), None);
        assert_eq!(text_attribute_color("clean_fg"), None);
    }

    fn theme(modules: Value) -> Value {
        serde_json::json!({ "defaults": { "fg": 15, "bg": 0 }, "modules": modules })
    }

    #[test]
    fn none_is_a_colour_anywhere_a_colour_goes() {
        let file = serde_json::json!({
            "defaults": { "fg": "green", "bg": "none" },
            "modules": {
                "git": { "clean_bg": "none", "dirty_fg": "none" },
                "cwd": { "bg_colors": ["none", 31, "blue"] },
            }
        });
        assert_eq!(validate_theme(&file), Ok(()));
        assert_eq!(color_code(&Value::from("none")), Some(ColorCode::Terminal));
        assert_eq!(color_code(&Value::from(31)), Some(ColorCode::Palette(31)));

        let theme: CustomThemeImpl = serde_json::from_value(file).unwrap();
        let colors: Vec<_> = theme.modules["cwd"]["bg_colors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| color_from_value(v).map(Color::code))
            .collect();
        assert_eq!(
            colors,
            [
                Some(ColorCode::Terminal),
                Some(ColorCode::Palette(31)),
                Some(ColorCode::Palette(4))
            ]
        );

        let error = validate_theme(&theme_json("clean_bg", "nope")).unwrap_err();
        assert_eq!(error, "unknown color 'nope' at modules.git.clean_bg");
        let error = validate_theme(&theme_json("clean_bg", true)).unwrap_err();
        assert_eq!(
            error,
            "expected color name, 0-255 color code or \"none\" at modules.git.clean_bg"
        );
    }

    fn theme_json(property: &str, value: impl Into<Value>) -> Value {
        theme(serde_json::json!({ "git": { property: value.into() } }))
    }

    #[test]
    fn text_attributes_must_be_true_or_false() {
        assert!(validate_theme(&theme(serde_json::json!({
            "git": { "clean_bold": true, "dirty_italic": false, "underline": true }
        })))
        .is_ok());

        for value in [
            serde_json::json!("yes"),
            serde_json::json!(1),
            serde_json::json!(null),
        ] {
            let error = validate_theme(&theme(
                serde_json::json!({ "git": { "clean_bold": value } }),
            ))
            .unwrap_err();
            assert_eq!(error, "expected true or false at modules.git.clean_bold");
        }
    }

    #[test]
    fn text_attributes_are_read_for_their_colour_and_fall_back_to_old_module_names() {
        let theme: CustomThemeImpl = serde_json::from_value(theme(serde_json::json!({
            "git": { "clean_bold": true, "clean_underline": true, "dirty_italic": true },
            "python": { "env_bold": false },
            "py": { "env_bold": true, "env_italic": true },
        })))
        .unwrap();

        let clean = theme.text_attrs(&["git"], "clean_fg");
        assert!(clean.bold && clean.underline && !clean.italic);
        assert!(theme.text_attrs(&["git"], "clean_bg").is_empty());
        assert!(theme.text_attrs(&["cargo"], "fg").is_empty());

        // The canonical module wins for each attribute it sets.
        let env = theme.text_attrs(&["python", "py"], "env_fg");
        assert!(!env.bold && env.italic);
    }
}
