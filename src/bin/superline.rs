extern crate superline;

use std::fs::{create_dir_all, File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, io};

use clap::{Args, Parser, Subcommand, ValueEnum};
use thiserror::Error;

use superline::claude_code::{self as claude, ClaudeCodeStatus, Installed};
use superline::config::{CommandLine, Config, LineSegment, TerminalRuntimeMetadata};
use superline::debug;
use superline::editor::Scope;
use superline::terminal::{Shell, SHELL};
use superline::themes::{CustomTheme, CustomThemeError};
use superline::upgrade::{self, Installation, Step, UpgradeError};
use superline::{update, Powerline};

const FISH_CONF: &str = r#"
set -gx SUPERLINE_FISH 1

function __pl_cache_duration --on-event fish_postexec
  set -gx __pl_duration $CMD_DURATION
end

function fish_prompt
  set -l __pl_status $status
  set -l __pl_jobs (jobs 2>/dev/null | string match -r --entire '\trunning\t' | count)
  superline show -s $__pl_status -c $COLUMNS fish $__pl_duration --jobs $__pl_jobs
end

function fish_right_prompt
  set -l __pl_status $status
  set -l __pl_jobs (jobs 2>/dev/null | string match -r --entire '\trunning\t' | count)
  superline show-right -s $__pl_status -c $COLUMNS fish $__pl_duration --jobs $__pl_jobs
end
"#;

const FISH_INSTALL: &str = r#"
# automatically added by superline
superline init fish | source
"#;

const ZSH_CONF: &str = r#"
export SUPERLINE_ZSH=1
zmodload zsh/parameter

function preexec() {
    if command -v gdate >/dev/null 2>&1; then
        __pl_timer=$(($(gdate +%s%0N)/1000000))
    fi
}

function _update_ps1() {
    __pl_status=$?
    if [ $__pl_timer ]; then
        _now=$(($(gdate +%s%0N)/1000000))
        if [ $_now -ge $__pl_timer ]; then
            _elapsed=$(($_now-$__pl_timer))
        fi
    fi
    # jobstates values look like `running:+:4242=running` or
    # `suspended:+:4242=suspended (signal)`. Keep the running ones: a suspended
    # job can sit in the table indefinitely.
    __pl_running=(${(M)${(@v)jobstates}:#running*})
    __pl_jobs=${#__pl_running}
    # Keep the rendered prompt in an indirection variable when PROMPT_SUBST
    # is enabled. Zsh expands the variable once, but does not re-expand text
    # returned by it, so literal `$()` and backticks in a Text widget remain
    # literal instead of becoming commands.
    __pl_prompt="$(superline show -s $__pl_status -c $COLUMNS zsh $_elapsed --jobs $__pl_jobs)"
    __pl_right_prompt="$(superline show-right -s $__pl_status -c $COLUMNS zsh $_elapsed --jobs $__pl_jobs)"
    if [[ -o promptsubst ]]; then
        PS1='$__pl_prompt'
        RPS1='$__pl_right_prompt'
    else
        PS1="$__pl_prompt"
        RPS1="$__pl_right_prompt"
    fi
    unset __pl_status __pl_jobs __pl_running __pl_timer _elapsed _now
}

precmd_functions=(_update_ps1)
"#;

const ZSH_INSTALL: &str = r#"
# automatically added by superline
source <(superline init zsh)
"#;

// note: does not support showing last cmd duration
const BASH_CONF: &str = r#"
export SUPERLINE_BASH=1

# bash 3.2 leaves checkwinsize off, so $COLUMNS stays unset until it is on.
shopt -s checkwinsize

function _update_ps1() {
    local __pl_status=$?
    local __pl_jobs=$(jobs -pr 2>/dev/null | wc -l)
    local __pl_columns=${COLUMNS:-$(tput cols 2>/dev/null || echo 80)}
    PS1="$(superline show -s $__pl_status -c $__pl_columns bash --jobs $__pl_jobs)"
}

if [ "$TERM" != "linux" ]; then
    PROMPT_COMMAND="_update_ps1; $PROMPT_COMMAND"
fi
"#;

// bash 3.2 (the macOS /bin/bash) does not `source` process substitutions, so
// bash uses `eval` instead of `source <(...)`.
const BASH_INSTALL: &str = r#"
# automatically added by superline
eval "$(superline init bash)"
"#;

const PWSH_CONF: &str = r#"
$env:SUPERLINE_PWSH = 1

# superline emits UTF-8: powerline separators and Nerd Font icons live in the
# Unicode private-use area. PowerShell decodes a native command's stdout using
# [Console]::OutputEncoding, which on Windows defaults to the legacy OEM code
# page - so the bytes get re-read as that code page and the glyphs turn to
# mojibake (e.g. the U+E0B0 separator shows as "ee 82 b0" decoded to "εé░").
# Force UTF-8 so the captured output decodes correctly. Wrapped in try/catch
# for hosts without a real console (remoting, redirected output, some IDEs).
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}

function global:prompt {
    # Capture command state first: every statement below (even an assignment)
    # resets $?, so read it before anything else - including before reading
    # $LASTEXITCODE, which a plain assignment would otherwise flip back to true.
    $__pl_ok = $?
    $__pl_exit = $LASTEXITCODE

    # Mirror the bash/zsh convention: 0 on success, otherwise the native exit
    # code (falling back to 1 for cmdlet failures that leave $LASTEXITCODE unset).
    if ($__pl_ok) {
        $__pl_status = 0
    } elseif ($__pl_exit) {
        $__pl_status = $__pl_exit
    } else {
        $__pl_status = 1
    }

    $__pl_cols = 0
    try { $__pl_cols = $Host.UI.RawUI.WindowSize.Width } catch {}
    if (-not $__pl_cols -or $__pl_cols -le 0) { $__pl_cols = 80 }

    # PowerShell tracks its location per runspace and never updates the PWD
    # environment variable, so on Unix a value inherited from the launching
    # login shell would otherwise take precedence over the real location.
    try { $env:PWD = $ExecutionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath } catch {}

    $__pl_args = @('show', '-s', $__pl_status, '-c', $__pl_cols, 'pwsh')
    # Count only running jobs, like the Unix shell initializers do. PowerShell
    # keeps completed, failed and stopped jobs in the table until Remove-Job,
    # so counting every job would pin the widget to the prompt forever.
    $__pl_jobs = @(Get-Job | Where-Object { $_.State -eq 'Running' }).Count
    $__pl_args += "--jobs=$__pl_jobs"

    # Duration of the last command, in milliseconds, from session history.
    $__pl_last = Get-History -Count 1
    if ($__pl_last) {
        $__pl_ms = [long][math]::Round(($__pl_last.EndExecutionTime - $__pl_last.StartExecutionTime).TotalMilliseconds)
        if ($__pl_ms -ge 0) { $__pl_args += $__pl_ms }
    }

    # Join lines with `n (not Out-String, which can wrap/pad to the host width).
    $__pl_out = (& superline @__pl_args) -join "`n"

    # Restore $LASTEXITCODE so our own commands don't clobber the user's value.
    $global:LASTEXITCODE = $__pl_exit

    $__pl_out
}
"#;

const PWSH_INSTALL: &str = r#"
# automatically added by superline
(& superline init pwsh) -join "`n" | Invoke-Expression
"#;

const NU_CONF: &str = r#"
$env.SUPERLINE_NU = 1

# superline draws its own prompt character, so drop nushell's default "> ".
$env.PROMPT_INDICATOR = ""

# superline renders every row but the last itself and leaves the right side of
# the last row to the shell. reedline puts the right prompt on the first line
# by default, which superline has already filled, so move it to the last line.
$env.config.render_right_prompt_on_last_line = true

def __pl_prompt [subcommand: string]: nothing -> string {
    let __pl_status = ($env.LAST_EXIT_CODE? | default 0)
    let columns = (term size).columns
    # `job list` reports a Ctrl-Z'd job with type "frozen"; it stays listed
    # until it is unfrozen, so leave those out. The optional cell path keeps
    # this working on nushell versions without a type column.
    let jobs = (try { job list | where {|j| $j.type? != "frozen" } | length } catch { 0 })
    # nushell seeds CMD_DURATION_MS with the placeholder "0823" before the first
    # command runs; real durations never carry a leading zero.
    let duration = ($env.CMD_DURATION_MS? | default "0823")
    if $duration == "0823" {
        ^superline $subcommand -s $__pl_status -c $columns nu --jobs $jobs
    } else {
        ^superline $subcommand -s $__pl_status -c $columns nu $duration --jobs $jobs
    }
}

$env.PROMPT_COMMAND = {|| __pl_prompt show }
$env.PROMPT_COMMAND_RIGHT = {|| __pl_prompt show-right }
"#;

// nushell resolves `source` paths at parse time, so the init output cannot be
// piped into it directly. Instead the loader regenerates a script in nushell's
// vendor autoload directory, which nushell sources after config.nu.
const NU_INSTALL: &str = r#"
# automatically added by superline
mkdir ($nu.data-dir | path join "vendor/autoload")
superline init nu | save -f ($nu.data-dir | path join "vendor/autoload/superline.nu")
"#;

#[derive(Debug, Parser)]
#[command(version, about, long_about = None)]
enum PowerlineArgs {
    #[command(subcommand)]
    Init(ShellSubcommand),
    Show(ShowArgs),
    ShowRight(ShowArgs),
    /// Draw a Claude Code status line from the session data on stdin. Set it
    /// up with `superline install claude-code`.
    ClaudeCode(ClaudeCodeArgs),
    Install(InstallArgs),
    /// Edit the config in an interactive editor with a live prompt preview.
    Config(ConfigArgs),
    /// Remove all cached data (git status, PR lookups, AI usage, sudo,
    /// Tailscale and update checks) so the next prompt starts from a cold
    /// cache.
    ClearCaches,
    /// Replace this binary with the latest release's prebuilt one.
    #[command(visible_alias = "update")]
    Upgrade(UpgradeArgs),
    /// Internal: refresh one cached lookup (git status, PR, AI usage, sudo,
    /// ...).
    /// Spawned in the background by `superline::cache` - not intended to be
    /// called by hand.
    #[command(hide = true)]
    Refresh(RefreshArgs),
    /// Internal: print every row in full, left and right, for the
    /// `superline config` preview. Errors go to stderr instead of the prompt.
    #[command(hide = true)]
    Preview(ShowArgs),
}

#[derive(Debug, Clone, Subcommand)]
enum ShellSubcommand {
    Bash,
    Zsh,
    Fish,
    Pwsh,
    #[command(alias = "nushell")]
    Nu,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
enum ShellArg {
    Bash,
    Zsh,
    Fish,
    Pwsh,
    #[value(alias = "nushell")]
    Nu,
}

impl ShellArg {
    fn name(&self) -> &'static str {
        match self {
            ShellArg::Bash => "bash",
            ShellArg::Zsh => "zsh",
            ShellArg::Fish => "fish",
            ShellArg::Pwsh => "pwsh",
            ShellArg::Nu => "nu",
        }
    }
}

#[derive(Debug, Args)]
struct ShowArgs {
    #[arg(value_enum)]
    shell: ShellArg,
    // not an arg to allow passing a variable that may be empty
    duration: Option<u64>,
    #[arg(short, long)]
    columns: usize,
    // nushell reports a command killed by a signal as a negative status, so
    // `-s -2` must parse as a value and not as a flag.
    #[arg(short, long, allow_negative_numbers = true)]
    status: String,
    /// Number of background jobs reported by the shell.
    #[arg(long, default_value_t = 0)]
    jobs: usize,
    #[arg(long, value_parser = absolute_path)]
    config: Option<PathBuf>,
}

/// A config path made absolute against the directory superline started in,
/// so its theme resolves next to it even after `claude-code` changes into the
/// session's directory.
fn absolute_path(path: &str) -> io::Result<PathBuf> {
    std::path::absolute(path)
}

#[derive(Debug, Args)]
struct ConfigArgs {
    /// Edit this file instead of `~/.config/superline/config.json`.
    #[arg(long, value_parser = absolute_path)]
    config: Option<PathBuf>,
    /// Edit the Claude Code status line layout,
    /// `~/.config/superline/claude-code.json`.
    #[arg(long)]
    claude_code: bool,
}

#[derive(Debug, Args)]
struct ClaudeCodeArgs {
    /// Use this layout instead of `~/.config/superline/claude-code.json`.
    #[arg(long, value_parser = absolute_path)]
    config: Option<PathBuf>,
    /// Width to right-align the right side to, instead of `$COLUMNS` less
    /// `--margin`.
    #[arg(short, long)]
    columns: Option<usize>,
    /// Columns to leave free when the width comes from `$COLUMNS`. Claude Code
    /// indents its status line, so a right side drawn to the full width would
    /// wrap.
    #[arg(long, default_value_t = 4)]
    margin: usize,
    /// Draw sample session data instead of reading it from stdin.
    #[arg(long)]
    sample: bool,
    /// Internal: report a broken layout on stderr, for the `superline config`
    /// preview, instead of drawing it in the status line.
    #[arg(long, hide = true)]
    preview: bool,
}

#[derive(Debug, Args)]
struct RefreshArgs {
    /// The `Source::KIND` to refresh.
    kind: String,
    /// The source's parameters as JSON.
    source: String,
}

#[derive(Debug, Args)]
struct UpgradeArgs {
    /// Install this release instead of the latest, e.g. `0.20.1`. May be older
    /// than the running version.
    version: Option<String>,
    /// Only report whether a newer release is available.
    #[arg(long)]
    check: bool,
    /// Reinstall even when already on that version.
    #[arg(long)]
    force: bool,
}

#[derive(Debug, Args)]
struct InstallArgs {
    #[arg(value_enum)]
    target: InstallTarget,
    /// Install again even when already installed; for Claude Code, replace
    /// another status line command.
    #[arg(long, action)]
    force: bool,
}

/// A shell's profile, or Claude Code's settings.
#[derive(Debug, Copy, Clone, PartialEq, Eq, ValueEnum)]
enum InstallTarget {
    Bash,
    Zsh,
    Fish,
    Pwsh,
    #[value(alias = "nushell")]
    Nu,
    #[value(alias = "claude")]
    ClaudeCode,
}

impl InstallTarget {
    fn shell(self) -> Option<ShellArg> {
        match self {
            InstallTarget::Bash => Some(ShellArg::Bash),
            InstallTarget::Zsh => Some(ShellArg::Zsh),
            InstallTarget::Fish => Some(ShellArg::Fish),
            InstallTarget::Pwsh => Some(ShellArg::Pwsh),
            InstallTarget::Nu => Some(ShellArg::Nu),
            InstallTarget::ClaudeCode => None,
        }
    }
}

impl TerminalRuntimeMetadata for &ShowArgs {
    fn shell_name(&self) -> String {
        self.shell.name().to_string()
    }

    fn total_columns(&self) -> usize {
        self.columns
    }

    fn last_command_duration(&self) -> Option<Duration> {
        self.duration.map(Duration::from_millis)
    }

    fn last_command_status(&self) -> &str {
        self.status.as_str()
    }

    fn job_count(&self) -> usize {
        self.jobs
    }
}

fn main() {
    debug::init();
    let args = PowerlineArgs::parse();

    // Only the subcommands that can end up running a git status need this, and
    // it has to happen here: it sets an environment variable, so it is only
    // safe while the process is still single-threaded.
    if matches!(
        args,
        PowerlineArgs::Show(_)
            | PowerlineArgs::ShowRight(_)
            | PowerlineArgs::Refresh(_)
            | PowerlineArgs::Preview(_)
    ) {
        superline::modules::preresolve_system_gitconfig();
    }

    match args {
        PowerlineArgs::Init(shell) => print_shell_conf(shell),
        PowerlineArgs::Show(args) => show(args, false),
        PowerlineArgs::ShowRight(args) => show(args, true),
        PowerlineArgs::ClaudeCode(args) => claude_code(args),
        PowerlineArgs::Install(args) => install(args),
        PowerlineArgs::Config(args) => edit_config(args),
        PowerlineArgs::Preview(args) => preview(args),
        PowerlineArgs::ClearCaches => clear_caches(),
        PowerlineArgs::Upgrade(args) => {
            if let Err(error) = upgrade_binary(args) {
                eprintln!("superline upgrade: {error}");
                std::process::exit(1);
            }
        }
        PowerlineArgs::Refresh(args) => {
            superline::modules::run_refresh(&args.kind, &args.source);
        }
    }
}

fn clear_caches() {
    let Some(dir) = superline::platform::cache_dir().map(|base| base.join("superline")) else {
        eprintln!("Could not determine the cache directory");
        std::process::exit(1);
    };

    match std::fs::remove_dir_all(&dir) {
        Ok(()) => println!("Removed {}", dir.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("No caches to remove ({} does not exist)", dir.display())
        }
        Err(e) => {
            eprintln!("Failed to remove {}: {e}", dir.display());
            std::process::exit(1);
        }
    }
}

fn upgrade_binary(args: UpgradeArgs) -> Result<(), UpgradeError> {
    let current = env!("CARGO_PKG_VERSION");
    let explicit = args.version.is_some();
    let release = upgrade::find_release(args.version.as_deref())?;
    let version = release.version();
    if !upgrade::should_install(&release, explicit, args.force) {
        if explicit {
            println!("superline {current} is already installed");
        } else {
            println!("superline {current} is up to date");
        }
        return Ok(());
    }
    if args.check {
        println!("superline {version} is available (running {current})");
        match Installation::current() {
            Ok(_) => println!("Run `superline upgrade` to install it."),
            Err(error) => println!("{error}"),
        }
        return Ok(());
    }

    let installation = Installation::current()?;
    println!(
        "Upgrading superline {current} -> {version} ({})",
        installation.target()
    );
    let mut steps = StepPrinter {
        tty: io::stdout().is_terminal(),
        download: None,
    };
    let installed = installation.install(&release, |step| steps.print(step));
    steps.end_download();
    installed?;
    println!(
        "Installed superline {version} to {}\nRelease notes: {}",
        installation.exe().display(),
        release.url
    );
    Ok(())
}

/// Prints each step of `superline upgrade` on its own line. On a terminal the
/// download line counts up in place; elsewhere it is printed once the
/// download ends.
struct StepPrinter {
    tty: bool,
    /// How far the download has got, until it ends.
    download: Option<String>,
}

impl StepPrinter {
    fn print(&mut self, step: Step) {
        let line = format!("  {step}");
        if let Step::Downloading { .. } = step {
            if self.tty && self.download.as_ref() != Some(&line) {
                print!("\r{line}");
                let _ = io::stdout().flush();
            }
            self.download = Some(line);
        } else {
            self.end_download();
            println!("{line}");
        }
    }

    /// Finishes the download line, so what follows starts on a line of its
    /// own.
    fn end_download(&mut self) {
        match self.download.take() {
            Some(_) if self.tty => println!(),
            Some(line) => println!("{line}"),
            None => {}
        }
    }
}

fn install(args: InstallArgs) {
    let Some(shell) = args.target.shell() else {
        install_claude_code(args.force);
        return;
    };

    let (conf_path, conf_contents) = match shell {
        ShellArg::Fish => (home_config(".config/fish/config.fish"), FISH_INSTALL),
        ShellArg::Zsh => (home_config(".zshrc"), ZSH_INSTALL),
        ShellArg::Bash => (home_config(".bashrc"), BASH_INSTALL),
        ShellArg::Pwsh => (powershell_profile_path(), PWSH_INSTALL),
        ShellArg::Nu => (nushell_config_path(), NU_INSTALL),
    };

    // Skip re-appending when the snippet is already present. This replaces the
    // old guard, which checked the `SUPERLINE_<SHELL>` runtime marker - a marker
    // only set once the snippet has been *sourced*, never in the shell that runs
    // `install` itself. As a result repeated installs (e.g. when the first one
    // wrote to a profile the user's shell doesn't load) stacked duplicate blocks
    // instead of being recognised as already done.
    if !args.force && already_installed(&conf_path, shell) {
        println!(
            "superline already installed for {} in {}",
            shell.name(),
            conf_path.display()
        );
        return;
    }

    println!("Installing superline for {} shell", shell.name());
    append_conf(&conf_path, conf_contents);
    println!(
        "Done - added superline to {}.\nPlease restart your shell for changes to take effect.",
        conf_path.display()
    );
}

/// Whether `conf_path` already contains superline's init line for `shell`, used
/// to keep `install` idempotent. A missing or unreadable file counts as "not
/// installed" so the install proceeds and surfaces any real error on write.
fn already_installed(conf_path: &Path, shell: ShellArg) -> bool {
    std::fs::read_to_string(conf_path)
        .map(|contents| contents_have_install(&contents, shell))
        .unwrap_or(false)
}

/// Whether `contents` already includes the `superline init <shell>` invocation
/// that the install snippet adds.
fn contents_have_install(contents: &str, shell: ShellArg) -> bool {
    contents.contains(&format!("superline init {}", shell.name()))
}

/// Resolve a path inside the user's home directory used by the bash/zsh/fish
/// config files.
fn home_config(rel: &str) -> PathBuf {
    let home_dir = superline::platform::home_dir().expect("could not determine home directory");
    assert!(home_dir.is_dir(), "home directory does not exist");
    home_dir.join(rel)
}

/// Ask PowerShell itself for the current-user profile path: it varies per
/// platform/edition and avoids relying on `$HOME`, which Windows does not set.
///
/// Windows ships two PowerShells side by side - PowerShell Core (`pwsh`, v6+)
/// and Windows PowerShell (`powershell`, v5.1) - and each keeps its profile in
/// a *different* folder (`Documents\PowerShell` vs `Documents\WindowsPowerShell`).
/// We therefore query whichever edition the user ran `install` from first
/// (inferred from `$PSModulePath`) and only fall back to the other when the
/// preferred one isn't on PATH. Querying the wrong edition writes the snippet to
/// a profile the user's shell never loads, so the prompt silently never updates.
fn powershell_profile_path() -> PathBuf {
    let run = |cmd: &str| {
        Command::new(cmd)
            .args(["-NoProfile", "-Command", "$PROFILE.CurrentUserCurrentHost"])
            .output()
    };

    let [preferred, fallback] = powershell_executables();
    let output = run(preferred).or_else(|_| run(fallback)).expect(
        "could not run pwsh/powershell to locate the profile - is PowerShell installed and on PATH?",
    );

    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(
        !path.is_empty(),
        "PowerShell returned an empty profile path"
    );
    PathBuf::from(path)
}

/// The order in which to try the two PowerShell executables when locating the
/// profile, preferring the edition `superline install pwsh` was launched from.
fn powershell_executables() -> [&'static str; 2] {
    if invoked_from_powershell_core(env::var("PSModulePath").ok().as_deref()) {
        ["pwsh", "powershell"]
    } else {
        ["powershell", "pwsh"]
    }
}

/// Heuristic for "was `install` launched from PowerShell Core (`pwsh`, v6+)
/// rather than Windows PowerShell (`powershell`, v5.1)".
///
/// The two editions store modules under differently named folders: Core uses a
/// path component named exactly `PowerShell` (e.g. the install dir
/// `...\powershell\7\Modules` or the user dir `...\Documents\PowerShell\Modules`),
/// whereas Windows PowerShell only ever uses `WindowsPowerShell`. Child
/// processes inherit `$PSModulePath`, so its entries reveal which one launched
/// us. Matching the bare `PowerShell` component (rather than a version number)
/// keeps this correct for PowerShell 8 and beyond, and splitting on both path
/// separators handles the `/`-delimited paths used by `pwsh` on macOS/Linux.
fn invoked_from_powershell_core(ps_module_path: Option<&str>) -> bool {
    ps_module_path
        .unwrap_or("")
        .split(';')
        .flat_map(|entry| entry.split(['\\', '/']))
        .any(|segment| segment.eq_ignore_ascii_case("powershell"))
}

/// Ask nushell for its config file (`$nu.config-path`): the location is
/// platform specific (`~/.config/nushell` on Linux, `~/Library/Application
/// Support/nushell` on macOS, `%APPDATA%\nushell` on Windows) and honours
/// `XDG_CONFIG_HOME`, so nushell itself is the only reliable source.
fn nushell_config_path() -> PathBuf {
    let output = Command::new("nu")
        .args(["--no-config-file", "--commands", "$nu.config-path"])
        .output()
        .expect("could not run nu to locate the config file - is nushell installed and on PATH?");

    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(!path.is_empty(), "nushell returned an empty config path");
    PathBuf::from(path)
}

fn append_conf(conf_path: &Path, conf_contents: &str) {
    if let Some(parent) = conf_path.parent() {
        create_dir_all(parent).unwrap_or_else(|e| {
            panic!(
                "could not create config directory {}: {e}",
                parent.display()
            )
        });
    }

    let mut conf = OpenOptions::new()
        .create(true)
        .append(true)
        .open(conf_path)
        .unwrap_or_else(|_| {
            panic!(
                "could not open shell config file: {}",
                conf_path.to_str().unwrap_or("")
            )
        });

    conf.write_all(conf_contents.as_bytes())
        .expect("failed to append to config");
}

fn edit_config(args: ConfigArgs) {
    use std::io::IsTerminal;

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("superline config: needs an interactive terminal");
        std::process::exit(1);
    }
    let path = match args.config {
        Some(path) => Ok(path),
        None if args.claude_code => get_or_create_claude_code_conf_file(),
        None => get_or_create_conf_file(),
    };
    let path = match path {
        Ok(path) => path,
        Err(error) => {
            eprintln!("superline config: {error}");
            std::process::exit(1);
        }
    };
    let target = if args.claude_code {
        Scope::ClaudeCode
    } else {
        Scope::Prompt
    };
    if let Err(error) = superline::editor::run(&path, target) {
        eprintln!("superline config: {error}");
        std::process::exit(1);
    }
}

fn preview(args: ShowArgs) {
    SHELL.set(Shell::Bare).expect("failed to set shell");
    let result = load_config(args.config.clone()).and_then(|(conf, conf_root)| {
        load_theme(&conf, &conf_root)?;
        Ok(conf)
    });
    let conf = match result {
        Ok(loaded) => loaded,
        Err(error) => {
            match &error {
                PowerlineError::InvalidConfig(inner) => eprintln!("{error}: {inner}"),
                _ => eprintln!("{error}"),
            }
            std::process::exit(1);
        }
    };
    for prompt in &conf.rows {
        let mut powerline = powerline_from_conf(prompt, &args);
        powerline.print_left();
        powerline.print_padding(args.columns);
        powerline.print_right();
        println!();
    }
}

/// What `superline claude-code` hands the widgets in place of a shell's state.
struct ClaudeCodeRuntime {
    status: Option<ClaudeCodeStatus>,
    columns: usize,
}

impl TerminalRuntimeMetadata for &ClaudeCodeRuntime {
    fn shell_name(&self) -> String {
        "claude".to_string()
    }

    fn total_columns(&self) -> usize {
        self.columns
    }

    fn last_command_duration(&self) -> Option<Duration> {
        None
    }

    fn last_command_status(&self) -> &str {
        "0"
    }

    fn claude_code(&self) -> Option<&ClaudeCodeStatus> {
        self.status.as_ref()
    }

    fn hover_text(&self) -> bool {
        false
    }
}

/// Claude Code blanks its status line when the command fails or prints
/// nothing, so problems are drawn as an error segment instead, and the exit
/// code is always 0.
fn claude_code(args: ClaudeCodeArgs) {
    let (status, status_error) = if args.sample {
        (Some(ClaudeCodeStatus::sample()), None)
    } else {
        read_claude_code_status()
    };

    // The widgets that look at the working directory (git, cwd, pr, ...)
    // should see the session's, which can differ from the one Claude Code
    // started the command in. This sets environment variables, so it happens
    // while the process is still single-threaded.
    if let Some(dir) = status.as_ref().and_then(ClaudeCodeStatus::current_dir) {
        if env::set_current_dir(dir).is_ok() {
            env::set_var("PWD", dir);
        }
    }
    superline::modules::preresolve_system_gitconfig();
    SHELL.set(Shell::Bare).expect("failed to set shell");
    superline::cache::prune_stale();

    let columns = args.columns.unwrap_or_else(|| {
        env::var("COLUMNS")
            .ok()
            .and_then(|columns| columns.trim().parse::<usize>().ok())
            .unwrap_or(80)
            .saturating_sub(args.margin)
    });
    let runtime = ClaudeCodeRuntime { status, columns };

    let path = match args.config {
        Some(path) => Ok(path),
        None => get_or_create_claude_code_conf_file(),
    };
    let loaded = path.and_then(|path| load_config(Some(path)));
    let mut conf = match loaded {
        Ok((mut conf, conf_root)) => match load_theme(&conf, &conf_root) {
            Ok(()) => conf,
            Err(error) => {
                if args.preview {
                    exit_with_preview_error(&error);
                }
                prepend_error_module(&mut conf, fallback_message(&error));
                CustomTheme::load_fallback();
                conf
            }
        },
        Err(error) => {
            if args.preview {
                exit_with_preview_error(&error);
            }
            let mut conf = Config::claude_code_default();
            prepend_error_module(&mut conf, fallback_message(&error));
            CustomTheme::load_fallback();
            conf
        }
    };
    if let Some(message) = status_error {
        prepend_error_module(&mut conf, message.to_string());
    }

    let mut powerlines: Vec<Powerline> = conf
        .rows
        .iter()
        .map(|row| Powerline::from_conf::<CustomTheme>(row, &runtime))
        .collect();
    if let Some(message) = fixture_error() {
        let mut conf = error_only_config();
        prepend_error_module(&mut conf, message);
        powerlines = conf
            .rows
            .iter()
            .map(|row| Powerline::from_conf::<CustomTheme>(row, &runtime))
            .collect();
    }
    for mut powerline in powerlines {
        // A row whose widgets have nothing to show would be a blank line.
        if !powerline.has_segments() {
            continue;
        }
        powerline.print_left();
        powerline.print_padding(columns);
        powerline.print_right();
        println!();
    }
    let _ = io::stdout().flush();
}

/// The session data on stdin. Run by hand from a terminal there is none, and
/// the Claude Code widgets stay empty.
fn read_claude_code_status() -> (Option<ClaudeCodeStatus>, Option<&'static str>) {
    use std::io::Read;

    let stdin = io::stdin();
    if stdin.is_terminal() {
        return (None, None);
    }
    let mut text = String::new();
    if stdin.lock().read_to_string(&mut text).is_err() {
        return (None, Some("status data not read"));
    }
    if text.trim().is_empty() {
        return (None, None);
    }
    match ClaudeCodeStatus::parse(&text) {
        Ok(status) => (Some(status), None),
        Err(_) => (None, Some("status data not parsed")),
    }
}

fn exit_with_preview_error(error: &PowerlineError) -> ! {
    match error {
        PowerlineError::InvalidConfig(inner) => eprintln!("{error}: {inner}"),
        _ => eprintln!("{error}"),
    }
    std::process::exit(1);
}

/// Points Claude Code's status line at superline in its settings file, and
/// writes the default layout so it can be edited straight away.
fn install_claude_code(force: bool) {
    let fail = |message: String| -> ! {
        eprintln!("superline install claude-code: {message}");
        std::process::exit(1);
    };
    let settings_path =
        claude_settings_path().unwrap_or_else(|| fail("home directory not found".into()));
    let mut settings = match std::fs::read_to_string(&settings_path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            fail(format!(
                "{} is not valid JSON: {e}",
                settings_path.display()
            ))
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => fail(format!("could not read {}: {e}", settings_path.display())),
    };
    let outcome = claude::install_status_line(&mut settings, force)
        .unwrap_or_else(|e| fail(format!("{}: {e}", settings_path.display())));

    if outcome != Installed::AlreadyPresent {
        let text = serde_json::to_string_pretty(&settings).expect("settings serialize") + "\n";
        if let Some(parent) = settings_path.parent() {
            let _ = create_dir_all(parent);
        }
        let temp = settings_path.with_extension(format!("json.{}.tmp", std::process::id()));
        let written =
            std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, &settings_path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&temp);
            fail(format!("could not write {}: {e}", settings_path.display()));
        }
    }
    match outcome {
        Installed::Added => println!(
            "Set the Claude Code status line to `{}` in {}",
            claude::STATUS_LINE_COMMAND,
            settings_path.display()
        ),
        Installed::Replaced(previous) => println!(
            "Replaced the Claude Code status line `{previous}` with `{}` in {}",
            claude::STATUS_LINE_COMMAND,
            settings_path.display()
        ),
        Installed::AlreadyPresent => println!(
            "Claude Code already uses superline for its status line ({})",
            settings_path.display()
        ),
    }
    match get_or_create_claude_code_conf_file() {
        Ok(layout) => println!(
            "Edit the layout with `superline config --claude-code` ({})",
            layout.display()
        ),
        Err(error) => fail(error.to_string()),
    }
}

/// Claude Code's user settings, under `$CLAUDE_CONFIG_DIR` when it is set.
fn claude_settings_path() -> Option<PathBuf> {
    let dir = match env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => superline::platform::home_dir()?.join(".claude"),
    };
    Some(dir.join("settings.json"))
}

fn print_shell_conf(shell: ShellSubcommand) {
    let conf = match shell {
        ShellSubcommand::Bash => BASH_CONF,
        ShellSubcommand::Zsh => ZSH_CONF,
        ShellSubcommand::Fish => FISH_CONF,
        ShellSubcommand::Pwsh => PWSH_CONF,
        ShellSubcommand::Nu => NU_CONF,
    };
    // The shell may close the pipe without reading it (bash 3.2 does with
    // `source <(superline init bash)`); exit quietly rather than panic.
    let _ = writeln!(io::stdout(), "{conf}");
}

fn show(args: ShowArgs, right_only: bool) {
    ignore_ctrl_c_for_powershell_prompt(args.shell);
    let span = debug::span("prune caches");
    superline::cache::prune_stale();
    span.finish();

    match args.shell {
        ShellArg::Bash => SHELL.set(Shell::Bash),
        ShellArg::Zsh => SHELL.set(Shell::Zsh),
        ShellArg::Fish => SHELL.set(Shell::Bare),
        // PowerShell's PSReadLine handles raw ANSI escapes itself, so it
        // uses the same bare escapes as fish (no non-printing markers).
        ShellArg::Pwsh => SHELL.set(Shell::Bare),
        // reedline (nushell's line editor) also parses ANSI escapes itself.
        ShellArg::Nu => SHELL.set(Shell::Bare),
    }
    .expect("failed to set shell");

    let span = debug::span("config");
    let config = load_config(args.config.clone());
    span.finish();

    match config {
        Ok((mut conf, conf_root)) => {
            let span = debug::span("theme");
            let theme = load_theme(&conf, &conf_root);
            span.finish();

            match theme {
                Ok(()) => render_prompt(&args, conf, right_only),
                Err(error @ PowerlineError::InvalidTheme(_)) => {
                    prepend_error_module(&mut conf, fallback_message(&error));
                    CustomTheme::load_fallback();
                    render_prompt(&args, conf, right_only);
                }
                Err(error) => show_fallback(&args, &error, right_only),
            }
        }
        Err(e) => {
            show_fallback(&args, &e, right_only);
        }
    }

    // The report's total should cover writing the prompt, which is otherwise
    // flushed at exit.
    let _ = io::stdout().flush();
    debug::report();
}

/// Keep a Windows Ctrl-C event from terminating the short-lived PowerShell
/// prompt renderer before it can return any output. PowerShell substitutes its
/// emergency `PS>` prompt when the custom `prompt` function returns nothing.
///
/// Limit this to PowerShell on Windows: the other CLI commands should remain
/// interruptible, and Unix shells already isolate foreground process groups.
#[cfg(windows)]
fn ignore_ctrl_c_for_powershell_prompt(shell: ShellArg) {
    if shell == ShellArg::Pwsh {
        // There is only one `show` invocation per process. If registration
        // fails, keep rendering instead of turning that failure into `PS>`.
        let _ = ctrlc::set_handler(|| {});
    }
}

#[cfg(not(windows))]
fn ignore_ctrl_c_for_powershell_prompt(_shell: ShellArg) {}

fn render_prompt(args: &ShowArgs, conf: Config, right_only: bool) {
    let span = debug::span(if right_only { "render right" } else { "render" });
    if right_only {
        render_right(args, conf);
    } else {
        render_normal(args, conf);
    }
    span.finish();
}

fn render_right(args: &ShowArgs, conf: Config) {
    if let Some(prompt) = conf.rows.last() {
        let span = debug::span(format!("row {}", conf.rows.len()));
        let powerline = powerline_from_conf(prompt, args);
        span.finish();
        if fixture_error().is_some() {
            std::process::exit(1);
        }
        powerline.print_right();
    }
}

fn render_normal(args: &ShowArgs, conf: Config) {
    let notice = (!conf.update.disable).then(|| {
        let span = debug::span("update notice");
        let notice = update::notice::<CustomTheme>(conf.update.auto);
        span.finish();
        notice
    });

    let mut powerlines = conf
        .rows
        .into_iter()
        .enumerate()
        .map(|(row, prompt)| {
            let span = debug::span(format!("row {}", row + 1));
            let powerline = powerline_from_conf(&prompt, args);
            span.finish();
            powerline
        })
        .collect::<Vec<Powerline>>();

    if let Some(message) = fixture_error() {
        let mut conf = error_only_config();
        prepend_error_module(&mut conf, message);
        if let Some(row) = conf.rows.first() {
            powerline_from_conf(row, args).print_left();
            println!();
        }
        std::process::exit(1);
    }
    if let Some(notice) = notice.flatten() {
        println!("{notice}");
    }

    let span = debug::span("print");
    if let Some((last, all_bar_last)) = powerlines.split_last_mut() {
        for powerline in all_bar_last {
            powerline.print_left();
            powerline.print_padding(args.columns);
            powerline.print_right();
            println!();
        }
        // the shell handles printing the final right prompt
        last.print_left();
        println!();
    }
    span.finish();
}

/// Loads the theme file the config names, relative to the config directory.
fn load_theme(conf: &Config, conf_root: &Path) -> Result<(), PowerlineError> {
    CustomTheme::load_for_config(conf_root, &conf.theme)?;
    Ok(())
}

fn powerline_from_conf(prompt: &CommandLine, args: &ShowArgs) -> Powerline {
    Powerline::from_conf::<CustomTheme>(prompt, args)
}

fn show_fallback(args: &ShowArgs, error: &PowerlineError, right_only: bool) {
    let conf = fallback_config(error);
    CustomTheme::load_fallback();
    render_prompt(args, conf, right_only);
}

fn fallback_config(error: &PowerlineError) -> Config {
    let mut conf = Config::default();
    prepend_error_module(&mut conf, fallback_message(error));
    conf
}

/// What to say when the fixtures have mistakes in them, after printing every
/// one to stderr. A prompt drawn from broken fixtures would quietly be missing
/// widgets, so it is replaced by this error.
fn fixture_error() -> Option<String> {
    let errors = superline::backend::fixture_errors();
    for error in &errors {
        eprintln!("superline: {error}");
    }
    match errors.as_slice() {
        [] => None,
        [error] => Some(error.clone()),
        [first, rest @ ..] => Some(format!("{first} (and {} more)", rest.len())),
    }
}

/// A config with one empty row, for drawing nothing but an error.
fn error_only_config() -> Config {
    let mut conf = Config::default();
    conf.rows.truncate(1);
    if let Some(row) = conf.rows.first_mut() {
        row.left.clear();
        row.right = None;
    }
    conf
}

fn prepend_error_module(conf: &mut Config, message: String) {
    if let Some(first_row) = conf.rows.first_mut() {
        first_row
            .left
            .insert(0, LineSegment::Error { message }.into());
        first_row.left.insert(1, LineSegment::Padding(1).into());
    }
}

fn fallback_message(error: &PowerlineError) -> String {
    match error {
        PowerlineError::HomeDirNotFound => "home directory not found".to_string(),
        PowerlineError::IoError(_) => "config file not read".to_string(),
        PowerlineError::InvalidConfig(_) => "config file not parsed".to_string(),
        PowerlineError::InvalidTheme(theme_error) => match theme_error {
            CustomThemeError::Open { .. } => "theme file not loaded".to_string(),
            CustomThemeError::Parse { .. } => "theme file not parsed".to_string(),
            CustomThemeError::Invalid { .. } => "theme file invalid".to_string(),
        },
    }
}

#[derive(Error, Debug)]
enum PowerlineError {
    #[error("could not determine home directory")]
    HomeDirNotFound,
    #[error("could not read config file")]
    IoError(#[from] io::Error),
    #[error("config file could not be parsed")]
    InvalidConfig(#[from] serde_json::Error),
    #[error(transparent)]
    InvalidTheme(#[from] CustomThemeError),
}

fn load_config(conf_file: Option<PathBuf>) -> Result<(Config, PathBuf), PowerlineError> {
    let conf_path = match conf_file {
        Some(path) => path,
        None => get_or_create_conf_file()?,
    };
    let conf_file = File::open(&conf_path)?;
    let conf: Config = serde_json::from_reader(conf_file)?;
    Ok((
        conf,
        conf_path.parent().unwrap_or_else(|| Path::new(".")).into(),
    ))
}

/// The Claude Code status line layout, written with the default layout the
/// first time. Unlike the prompt's config this is created silently: anything
/// printed would end up in the status line.
fn get_or_create_claude_code_conf_file() -> Result<PathBuf, PowerlineError> {
    let home_dir = superline::platform::home_dir().ok_or(PowerlineError::HomeDirNotFound)?;
    let config_dir = home_dir.join(".config/superline");
    create_dir_all(&config_dir)?;

    let conf_file = config_dir.join("claude-code.json");
    if !conf_file.exists() {
        let text = serde_json::to_string_pretty(&Config::claude_code_default())?;
        // Status lines can start in several sessions at once, so each writes
        // its own copy and renames it into place.
        let temp = config_dir.join(format!(".claude-code.json.{}.tmp", std::process::id()));
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, &conf_file).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })?;
    }

    Ok(conf_file)
}

fn get_or_create_conf_file() -> Result<PathBuf, PowerlineError> {
    let home_dir = superline::platform::home_dir().ok_or(PowerlineError::HomeDirNotFound)?;
    let config_dir = home_dir.join(".config/superline");
    if !config_dir.exists() {
        create_dir_all(&config_dir)?;
    }

    let conf_file = config_dir.join("config.json");
    if !conf_file.exists() {
        println!(
            "config file not found, creating default conf at {:?}",
            conf_file
        );
        File::create(&conf_file)?
            .write_all(serde_json::to_string_pretty(&Config::default())?.as_bytes())?;
    }

    Ok(conf_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_powershell_core_from_module_path() {
        // What a child process inherits from pwsh 7 on Windows: a bare
        // `PowerShell` component appears (both the user dir and the install dir).
        let core = r"C:\Users\me\Documents\PowerShell\Modules;C:\Program Files\PowerShell\Modules;c:\program files\powershell\7\Modules;C:\WINDOWS\system32\WindowsPowerShell\v1.0\Modules";
        assert!(invoked_from_powershell_core(Some(core)));
    }

    #[test]
    fn detects_windows_powershell_from_module_path() {
        // Windows PowerShell 5.1 only ever uses `WindowsPowerShell` components.
        let desktop = r"C:\Users\me\Documents\WindowsPowerShell\Modules;C:\Program Files\WindowsPowerShell\Modules;C:\WINDOWS\system32\WindowsPowerShell\v1.0\Modules";
        assert!(!invoked_from_powershell_core(Some(desktop)));
    }

    #[test]
    fn unknown_module_path_is_not_treated_as_core() {
        // No signal -> fall back to the Windows-PowerShell-first order, which
        // still resolves correctly via `.or_else` if only `pwsh` exists.
        assert!(!invoked_from_powershell_core(None));
        assert!(!invoked_from_powershell_core(Some("")));
        assert!(!invoked_from_powershell_core(Some(
            r"C:\Some\Other\Modules"
        )));
    }

    #[test]
    fn detects_core_with_unix_style_paths() {
        // `pwsh` on macOS/Linux uses `/`-delimited, `:`-joined module paths; the
        // inner separator split still finds the `powershell` component.
        let core = "/home/me/.local/share/powershell/Modules:/usr/local/share/powershell/Modules";
        assert!(invoked_from_powershell_core(Some(core)));
    }

    #[test]
    fn install_detection_matches_each_shell_snippet() {
        // The real install snippets must be recognised by the idempotency check.
        assert!(contents_have_install(BASH_INSTALL, ShellArg::Bash));
        assert!(contents_have_install(ZSH_INSTALL, ShellArg::Zsh));
        assert!(contents_have_install(FISH_INSTALL, ShellArg::Fish));
        assert!(contents_have_install(PWSH_INSTALL, ShellArg::Pwsh));
        assert!(contents_have_install(NU_INSTALL, ShellArg::Nu));
    }

    #[test]
    fn install_detection_is_shell_specific_and_absent_by_default() {
        assert!(!contents_have_install(PWSH_INSTALL, ShellArg::Bash));
        assert!(!contents_have_install(
            "# an unrelated profile\n",
            ShellArg::Pwsh
        ));
        assert!(!contents_have_install("", ShellArg::Zsh));
    }
}
