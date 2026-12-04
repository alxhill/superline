# superline

[![crates.io](https://img.shields.io/crates/v/superline.svg)](https://crates.io/crates/superline)

A fast, opinionated powerline-style prompt written in Rust. It understands git and GitHub, detects Rust, Python,
Node and Java project environments, and can show your Claude or Codex subscription usage, with async rendering
support for the slower lookups. It can draw Claude Code's status line too.

See the [website](https://alxhill.github.io/superline/) for a tour of the features.

![Shell with pyenv showing](https://raw.githubusercontent.com/alxhill/superline/main/with_pyenv.png)

With the [`gh`](https://cli.github.com) CLI installed, it also links to the current branch's pull request and shows
its CI status:

![Shell with PR link and status check](https://raw.githubusercontent.com/alxhill/superline/main/with_status.png)

superline started as a fork of [cirho/powerline-rust](https://github.com/cirho/powerline-rust), itself a pure-Rust
take on [powerline-shell](https://github.com/b-ryan/powerline-shell), and has since grown a set of opinionated but
configurable modules and themes.

## Highlights

- **Fast**: a few tens of milliseconds per prompt, git status included.
- **Lazy**: backends only run when needed, so there is no git cost outside a git repo and no Python cost outside a
  project.
- **Never blocks**: slow lookups (git status on big repos, PR status, AI usage) are refreshed in the background and
  served from a cache.
- **Flexible layout**: multiple rows, each with an optional right-aligned side.
- **Themeable**: themes are JSON files. Start from one of the two that come with superline, or write your own.
- **Any shell**: fish, zsh, bash, PowerShell and nushell are all supported by `superline install`.
- **Claude Code too**: the same widgets and themes can draw Claude Code's status line, alongside widgets for the
  session's model, context window, cost and more.

## Installation

### 1. Install a Nerd Font

superline relies on [Nerd Font](https://www.nerdfonts.com/) glyphs. Configure your terminal to use one, otherwise
most segments will not render correctly. Meslo LG S is recommended and can be downloaded in patched form
[here](https://github.com/ryanoasis/nerd-fonts/releases/download/v3.2.1/Meslo.zip).

If you run into alignment issues in iTerm2, try enabling "Use built-in Powerline glyphs" in the profile's text
settings, even when using a Nerd Font:

![iTerm2 Profile configuration](https://raw.githubusercontent.com/alxhill/superline/main/iterm_config.png)

### 2. Install the binary

With Homebrew:

```bash
brew install alxhill/superline/superline
```

With [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), which downloads a prebuilt binary and needs no
Rust toolchain:

```bash
cargo binstall superline
```

Prebuilt binaries are published for macOS (Apple Silicon), Linux (x86-64, arm64 and 32-bit ARM) and Windows (x86-64).

The Linux gnu builds run on any distro with glibc 2.17 or newer. The x86-64 Linux and Windows builds need a CPU with AVX2
(Haswell or newer). For older CPUs, NASes such as Synology, or musl distros like Alpine, download the static
`x86_64-unknown-linux-musl` build from the
[releases page](https://github.com/alxhill/superline/releases), or run
`cargo binstall superline --targets x86_64-unknown-linux-musl`.

On a Raspberry Pi, a musl distro, or a 32-bit ARM OS, use one of the static ARM builds:

| Board and OS | Target |
|--------------|--------|
| Pi 3, 4, 5 or Zero 2 W, 64-bit OS | `aarch64-unknown-linux-musl` |
| Pi 2, 3, 4, 5 or Zero 2 W, 32-bit OS | `armv7-unknown-linux-musleabihf` |
| Pi 1, Zero or Zero W | `arm-unknown-linux-musleabihf` |

Install with `cargo binstall superline --targets <target>`, or download the archive from the releases page and put `superline` on
your `$PATH`.

Or build from source via crates.io (cargo's bin directory must be on your `$PATH`):

```bash
cargo install superline
```

Once a day superline checks for a new release. A prebuilt binary (from cargo-binstall, the releases page, or
`superline upgrade`) installs it in the background, showing how far it has got above each prompt drawn meanwhile, and
says so once the new version is running. Anything else prints a notice above the prompt instead: a binary built from
source keeps doing so until `superline upgrade` swaps in the prebuilt one, and Homebrew installs update with
`brew upgrade superline`. Set `"update": {"auto": false}` in the config to only be notified, or
`"update": {"disable": true}` to turn the check off entirely.


### 3. Hook it into your shell

```bash
superline install <shell>
```

Then reload your shell config. Supported shells are `fish`, `zsh`, `bash`, `pwsh` (PowerShell) and `nu` (nushell).
The command appends a loader to the shell's default config file and is safe to run more than once.

- **PowerShell** - appends to `$PROFILE`, creating it if needed. Windows PowerShell works but sees far less testing
  than the Unix shells and Git Bash, so expect rougher edges; [`docs/powershell-testing.md`](docs/powershell-testing.md)
  lists the known caveats.
- **nushell** - appends a loader to `config.nu` (found via `$nu.config-path`) that regenerates the prompt script into
  nushell's vendor autoload directory on startup. Requires nushell 0.96 or newer.

If you'd rather manage the loader yourself, `superline init <shell>` prints the snippet without touching any files.

Contributors can exercise those integrations in real interactive shells and
generate reviewable PNGs with the VHS-based
[`terminal-snapshot` rig](docs/terminal-snapshots.md). CI publishes macOS and
Windows captures for every pull request.

## Configuration

Run `superline config` to set up the prompt in the terminal. The editor lists every row's widgets, shows a live
preview of the prompt as you change them, and saves back to `$HOME/.config/superline/config.json`, which superline
writes with the default config on first run, along with the `rainbow` theme it names as `rainbow.json` next to it.
Saved changes take effect on the next prompt - no reload needed.

![Adding widgets in superline config](https://raw.githubusercontent.com/alxhill/superline/main/site/img/editor-widgets.gif)

The keys:

- `a` adds a widget below the cursor from a filterable list, `d` removes one and `c` duplicates it.
- `J`/`K` (or shift-arrows) move a widget, crossing between the left and right sides and between rows; on a row
  they move the whole row. `n` adds a row.
- `Enter` opens a widget's options: `Enter` or `space` toggles and cycles values or types a new one, `←`/`→` cycle
  choices, and `x` resets an option to its default. An unset `padding` shows the widget's own default instead, such as
  `left` for `cwd`.
- `2` (or `t`) switches to the Theme page, which edits the theme file the config names. Pick a module to see
  each of its theme properties with a colour swatch and what it falls back to. `Enter` on a colour opens a 256-colour
  picker (with a `none` cell for the terminal's own colour) that previews as you move, and on an icon or symbol it opens a searchable browser of every Nerd Font glyph
  (search by name or code point). `←`/`→` step a colour by one code, `i` types a value, and `x` resets a
  property. Each text colour is followed by its `bold`, `italic` and `underline` switches, which `Enter` or `space`
  turns on and off. The switch under the cursor shows a sample of its text, since the preview only draws text the
  prompt shows in the current directory (git's unstaged count needs unstaged changes). `c` (or `n`) duplicates the
  theme into a new theme file next to the config and points the config at it. `1` returns to the layout.
- `p` on the Theme page, or `Enter` on `theme` under Settings, opens the theme picker: the bundled themes and the theme
  files next to the config, each with a strip of its colours. The preview draws your prompt in whichever theme is
  highlighted, and `Enter` switches to it. A bundled theme gets a file in the config directory only once you edit and
  save it. `c` duplicates the highlighted theme into a new file (named `<theme>-copy.json` unless you change it) to edit, `i` types any other
  theme file name, and `←`/`→` on the setting still step through the themes without the picker.
- `Enter` on a colour list such as `cwd.bg_colors` shows its colours one per line with a swatch. `Enter` picks a colour
  in the picker, `←`/`→` step it and `i` types it; `a`/`I` add a colour after or before it, `d` deletes it, `c` copies
  it and `J`/`K` (or shift-arrows) move it. `i` on the list's own row still types the whole list.
- `u` undoes, `U` redoes, `s` saves the config and any changed theme, `e` opens the config in `$EDITOR`, `q` quits
  and `?` lists every key.

Widgets superline doesn't recognise, and options or theme properties the editor doesn't know, are kept as written.
The [editor guide](https://alxhill.github.io/superline/config.html#editor) on the website shows each page in action.

To edit the JSON by hand instead, [`example_config.json`](example_config.json) shows a complete setup,
`src/config.rs` is the authoritative definition of every option, and the
[configuration reference](https://alxhill.github.io/superline/config.html#reference) documents each one with
examples. A config has a `theme` and a list of `rows`:

```json
{
  "theme": "rainbow",
  "rows": [
    {
      "left": [
        "read_only",
        { "cwd": { "max_length": 60, "wanted_seg_num": 5 } },
        "git",
        "pr"
      ],
      "right": [
        "python",
        "cargo"
      ]
    },
    {
      "left": [
        "shell",
        "cmd"
      ]
    }
  ]
}
```

Each row has a required `left` array and an optional `right` array of segments. superline prints every row but the
last in full, left and right. The last row's `right` is drawn by the shell's own right-prompt mechanism
(`fish_right_prompt`, `RPS1` in zsh, `PROMPT_COMMAND_RIGHT` in nushell), so it stays put as you type. Bash and
PowerShell have no right prompt, so on those shells the last row's `right` is not shown.

Every module can be written either as a bare string or as an object with options, so `"git"` and `{ "git": {} }`
are equivalent. Modules with required options (`cwd`, `last_cmd_duration`, `ai_usage`, `padding`, `separator`, `text`) must
use the object form.

Every module except `text`, `separator` and `padding` also takes a `padding` option: where each segment it draws gets a
space beside its text. `"small"` adds none, `"large"` one on each side, and `"left"` or `"right"` one on that side only,
as in `{ "git": { "padding": "small" } }`. It overrides the module's own spacing: `large` for most modules, `small`
for `cmd`, `shell` and `small_spacer`, and `left` for `cwd` and `last_cmd_duration`. The
[configuration reference](https://alxhill.github.io/superline/config.html) lists each module's.

### Layout

Three special segments control how modules are grouped and joined. They can appear anywhere in a `left` or `right`
array.

#### separator

Sets the shape used between segments. Options are `"chevron"` (the default), `"round"` and `"none"`
(no separator glyph, segments sit flush against each other). It is stateful: the style applies to every following
segment on the same side until changed again.

```json
{ "separator": "round" }
```

#### small_spacer / large_spacer

Insert a blank segment with a black background as part of the current block.

```json
"small_spacer"
```

#### padding

Ends the current block of segments and clears the background. The next module starts a new block with a reversed
separator. The number is the gap width in cells; `0` is common at the end of a `right` array.

```json
{ "padding": 2 }
```

### Modules

#### cwd

The current working directory, shortened to `wanted_seg_num` path components and at most `max_length` characters.
Both are required. Set `resolve_symlinks` to `true` to show the real path instead of the one you `cd`'d into.

```json
{ "cwd": { "max_length": 60, "wanted_seg_num": 5, "resolve_symlinks": false } }
```

#### read_only

Shows a lock icon when the current directory is not writable.

```json
"read_only"
```

#### cmd

The prompt character shown before your input. It turns red and shows the exit code when the previous command failed.

```json
"cmd"
```

#### last_cmd_duration

How long the previous command took, shown only when it ran for at least `min_run_time` milliseconds. The option is
required.

```json
{ "last_cmd_duration": { "min_run_time": 50 } }
```

#### shell

The name of the running shell (`fish`, `zsh`, ...).

```json
"shell"
```

#### hostname and username

The hostname and the current username. The username uses the root color when
the prompt is running as root. On macOS the hostname is the Local Hostname from
System Settings > General > Sharing (`scutil --get LocalHostName`), which,
unlike `hostname`, does not change with the network's DHCP or DNS answers.

```json
"hostname"
```

`"host"` remains accepted as a compatibility alias.

```json
"username"
```

`"user"` remains accepted as a compatibility alias.

#### local_ip

The primary non-loopback IPv4 address. superline reads the host's network
interfaces directly, so rendering this segment does not open a socket or make
a network request. If no usable address is available, the segment is hidden.
Private and public unicast addresses are both eligible; only non-host address
categories such as loopback, multicast, and broadcast are filtered out.
`"localip"` is accepted as a legacy spelling.

```json
"local_ip"
```

#### memory_usage

Shows a compact memory percentage. If swap is at least 1% used, its percentage
is shown alongside RAM. The lookup is a small local read, so it does not use
the background cache. Set `threshold` to hide the segment below a percentage;
without a threshold it is always shown.

```json
"memory_usage"
```

```json
{ "memory_usage": { "threshold": 75 } }
```

The segment is available on Linux, macOS and Windows; it is omitted when the
operating system cannot provide a memory reading.

#### os

Shows a compact Nerd Font icon for the current operating-system family. It
recognizes Linux, macOS, Windows, Android and the common BSD/Unix targets
without reading distro files or spawning a command, so it adds no prompt
latency. The bundled themes use the Linux, Apple and Windows icons; other
themes may override the colors and symbol in their os module.

```json
"os"
```

#### jobs

Shows a gears icon and the number of running background jobs owned by the
current shell. It is hidden when nothing is running. Stopped jobs are not
counted: several shells keep them in the job table indefinitely, which would
leave the icon on the prompt for good.

```json
"jobs"
```

#### text

Adds literal text to the prompt using the theme's default colors. Text is required and is supplied as a JSON string;
printable Unicode and punctuation are preserved. Terminal control characters and line separators are shown as visible
escape sequences so a value in the config cannot reset the prompt or inject another prompt line. Shell prompt syntax
such as Bash command substitutions and zsh percent escapes is quoted before the value is returned.

```json
{ "text": "hello 🌈" }
```

#### battery

Shows a low-battery warning with the current charge percentage and charging
state. It appears when the aggregate charge is 10% or lower and stays hidden
when no battery is available or the charge is above that threshold.

```json
"battery"
```

#### sudo

Shows `⚿` when the current user's sudo credentials are already cached. The
check is non-interactive (`sudo -Nnv`) and runs through superline's background
cache, so it never asks for a password, runs a privileged command, or blocks
prompt rendering. `-N` is important: it prevents the prompt from extending the
sudo timestamp on every refresh. Systems or sudo policies without `-N` support
leave the widget hidden rather than falling back to a timestamp-extending
probe. It is also hidden when sudo is unavailable or credentials are not
cached.

Because the probe deliberately does not refresh sudo's timestamp, a cached
marker can remain visible for up to the widget's 10-second refresh interval
after authorization expires. That short stale window is the tradeoff for
keeping a prompt renderer from extending administrative access.

```json
"sudo"
```

#### kubernetes

The active Kubernetes context and, when it is set in that context, its namespace. The module reads
`$KUBECONFIG` (a platform-separated list of kubeconfig files) or `$HOME/.kube/config`, so a
`kubectl config use-context` shows on the next prompt. A kubeconfig that takes longer than 50ms to read is served
from the cache and refreshed in the background. It is hidden when there is no readable kubeconfig or no current
context.

```json
"kubernetes"
```

The default label is `󱃾 context` or `󱃾 context (namespace)`, using the Nerd Font `nf-md-kubernetes` glyph (U+F10FE).
Set `modules.kubernetes.icon` in a custom theme to change the marker or set it to an empty string to hide it.

#### tailscale

This machine's name in your tailnet (the first label of its MagicDNS name), followed by a dot coloured by the
connection: green when connected, yellow while connecting or when it needs to log in or be approved, and red when
Tailscale is stopped or `tailscaled` is not running. In iTerm2, hovering over the dot shows the tailnet, the full
MagicDNS name and the Tailscale IP; set `hover` to `false` to leave that out.

The status is read with `tailscale status --json` (or the CLI inside `/Applications/Tailscale.app` on macOS when
`tailscale` is not on `PATH`) in the background and cached for five seconds, so `tailscale up` and `tailscale down`
show within a few prompts. The widget is hidden when Tailscale is not installed.

```json
"tailscale"
```

The theme's `modules.tailscale` takes `fg` and `bg` for the segment, `connected_fg`, `connecting_fg`,
`disconnected_fg` and `needs_login_fg` for the dot, and `icon` (`nf-md-vpn`, U+F0582) and `status_icon` (`●`);
set either icon to `""` to hide it.

#### time

The current time. `format` is a [strftime](https://docs.rs/chrono/latest/chrono/format/strftime/index.html)
string and defaults to `%H:%M:%S`.

```json
{ "time": { "format": "%H:%M" } }
```

#### git

The current branch and working-tree status: modified, staged and untracked counts, plus ahead/behind counts against
the upstream. A GitHub logo appears whenever the repo has a remote, and links to the repository's web page (derived
from the `origin` fetch URL); the ahead/behind counts beside it need an
upstream tracking ref that still resolves, so they are absent on a branch that was never pushed or whose remote
branch has been deleted. `"repo": false` hides the whole remote segment, logo and counts; add
[`git_remote`](#git_remote) to draw it somewhere else instead.

A detached HEAD shows the short commit hash. When that commit is the tip of a branch (a worktree created with
`git worktree add --detach`, or `git checkout origin/main`) the branch follows it, as `1a2b3c4 → main`; local
branches take precedence over remote-tracking ones, and `main`/`master` over other names.

When the repo has linked worktrees (`git worktree add`), their count follows the branch. Inside a linked worktree
it reads `index/count` instead, such as `3/15`, so worktrees can be told apart: they are numbered in
`git worktree list` order, which puts the main checkout first and sorts the linked ones by path. Worktrees whose
directory has been deleted are left out of both numbers unless locked. The theme's `git.worktree_icon` sets the
icon in front (`""` shows just the numbers), and `"worktrees": false` turns it off.

Status collection waits up to `status_timeout_ms` (250 by default). If it takes longer, the last cached result is
shown while a refresh continues in the background for the next prompt. Before anything is cached the segment shows
`loading…`.

```json
{ "git": { "status_timeout_ms": 250, "backend": "auto", "worktrees": true, "repo": true } }
```

Status is produced by one of two backends, chosen with `backend`:

- `cli` shells out to the `git` binary. It is the fastest option on large working trees because it is the only
  backend that uses git's own [untracked cache](https://git-scm.com/docs/git-update-index#_untracked_cache) and
  fsmonitor; enabling `core.untrackedCache` in a big repo typically cuts status time by two thirds. It needs `git` on
  your `PATH`.
- `gitoxide` walks the working tree in-process with pure Rust. It needs no external binary, and is faster on small
  repos where the CLI's process-spawn overhead dominates.
- `auto` (the default) picks between them from the size of `.git/index`: the CLI for large working trees, gitoxide
  for small ones. It falls back to gitoxide whenever `git` isn't on `PATH`.

#### git_remote

The remote segment of [`git`](#git) as a widget of its own, so it can sit anywhere in the prompt: the GitHub logo
linking to the repository, then the commits ahead of and behind the upstream. Pair it with `"repo": false` on `git`
so the segment isn't drawn twice; `git` followed by `git_remote` that way draws exactly what `git` alone does. It
reads the same status lookup as `git`, which the prompt makes once for both, using the row's `git` widget's
`status_timeout_ms` and `backend` (the defaults when the row has none). Until the status is in it draws nothing.
`"ahead_behind": false` leaves just the logo. Its colors and icons are the theme's `git.remote_fg`,
`git.remote_bg`, `git.remote_icon`, `git.ahead_icon` and `git.behind_icon`.

```json
[{ "git": { "repo": false } }, "pr", "pr_diff", { "git_remote": { "ahead_behind": true } }]
```

#### pr

A clickable link to the GitHub pull request for the current branch, looked up via the `gh` CLI. The segment color
reflects the PR state (draft, open, merged, closed). With `status` on (the default) a colored dot follows the PR
number showing CI check status: green for success, red for failure, yellow for pending.

With `review` on (off by default) an icon after that shows where the review stands, by whose turn it is: a person with
a clock while requested reviews are outstanding, a speech bubble once reviewed with comments only, a red person with a
cross when a reviewer asked for changes, and a green person with a check once approved. Nothing shows until someone
has been asked to review. On branches that don't require a review it only shows once someone has actually reviewed,
with that review's state (changes requested over approved over commented). Both markers are only shown while the PR is
open or a draft. Their colors and glyphs are the theme's `pr.review_<state>_fg` and `pr.review_<state>_icon`, where
`<state>` is `pending`, `commented`, `changes_requested` or `approved`.

**Hover text.** The dot carries an iTerm2 hidden annotation: hover over it to see each check by name, grouped by
outcome with the worst first, such as `1 failed: test (macos) · 1 pending: e2e · 3 passed: lint, build, docs`. Set
`hover` to `false` to leave it out. Other terminals ignore the escape. Inside tmux it only reaches iTerm2 with
`allow-passthrough` on and the sequence wrapped for passthrough, which superline doesn't do.

The lookup runs in the background and is cached, so it never blocks the prompt - the link appears on a later prompt
once the result is ready. The module is skipped entirely on `main`, `master` and `develop`.

```json
{ "pr": { "status": false, "review": true } }
```

#### pr_checks

The CI dot of [`pr`](#pr) as a segment of its own, linking to the PR's checks page. It sits on the PR state's
background, so right after `{ "pr": { "status": false } }` it reads as part of the PR, and it can also go anywhere
else in the prompt. Like the dot it only shows while the PR is open or a draft and has checks, and it reads the same
cached `gh` lookup as `pr`. It uses the theme's `pr.status_icon` and `pr.status_*_fg` colors. Set `review` to
`true` to add the review icon described under `pr` after the dot. Its padding defaults to `small`.

```json
[{ "pr": { "status": false } }, { "pr_checks": { "review": true } }]
```

#### pr_diff

The lines added and deleted in the current branch's pull request, such as `+426 -35`, in a segment of its own. It
reads the same cached `gh` lookup as `pr`, so it costs no extra requests and appears once that lookup is ready. The
theme's `pr_diff.added_fg` and `pr_diff.removed_fg` default to green and red, and `pr_diff.icon` (a
git-compare glyph) comes first; `""` hides it.

```json
"pr_diff"
```

#### diff

Lines added and removed, such as `+412 -87`, in the theme's `diff.added_fg` (green by default) and
`diff.removed_fg` (red). In a shell prompt it counts the working tree's uncommitted changes against `HEAD`, staged or
not (untracked files aren't counted), looked up in the background like `git`'s status. In `superline claude-code` it
shows the lines the Claude Code session has changed instead. Nothing shows when both are zero. `claude_lines` is an
older name for it, and themes' `claude_lines` colors still apply. `diff.icon` (a diff glyph, distinct from
`pr_diff`'s) comes first; `""` hides it.

```json
"diff"
```

#### ai_usage

Claude or Codex subscription usage, read via the provider's CLI on `PATH`. superline refreshes it in the background
and caches the result, so rendering never waits on a provider request. For Claude, it runs `/usage` in a private
directory without loading your Claude Code settings, so your hooks and Remote Control at startup
don't apply to the probe. Add the module more than once to show both
providers, or the same provider with different windows and styles. Provider labels use the Nerd Font
[`cod-openai`](https://www.nerdfonts.com/cheat-sheet?q=cod-openai) (`U+EC81`) and
[`cod-claude`](https://www.nerdfonts.com/cheat-sheet?q=cod-claude) (`U+EC82`) glyphs.

![Claude and Codex usage widgets using the sparkline display](https://raw.githubusercontent.com/alxhill/superline/main/ai_usage.png)

`provider` is required and is `"claude"` or `"codex"`. Everything else is optional.

**Windows.** `session` and `weekly` (both default `true`) toggle the five-hour and seven-day rate-limit windows.
Codex plans without a five-hour limit leave the session window out and show only the weekly one.
`fable` adds the Claude-only weekly Fable window and is ignored for Codex. Labels default to `"5h "`, `" 7d "` and
`" F "`, with the spaces keeping adjacent windows apart; override them with `session_label`, `weekly_label` and
`fable_label`, or set one to `""` to drop a label.

```json
{ "ai_usage": { "provider": "claude", "fable": true, "session_label": "" } }
```

**Display styles.** `display` picks how each window is drawn. The examples show the five-hour window at 61% used with its default label.

| Style | Aliases | Example | Rendering |
|-------|---------|---------|-----------|
| `"percentage"` (default) | `percent`, `percents`, `percentages`, `pct` | `5h 61%` | Percent used as a number. |
| `"bar"` | `bars` | `5h ▄▄▄▁▁` | A five-cell half-height bar that fills left to right. |
| `"capped_bar"` | `capped_bars`, `capped` | `5h ▗▄▄▄▁▁▖` | The same bar with end caps. |
| `"block"` | `blocks` | `5h ███░░` | Five full-height cells, shaded when empty, filling in half-cell steps: a cell the reading ends halfway into is drawn `▒`, so 50% is `██▒░░`. |
| `"sparkline"` | `sparklines`, `spark`, `sparks` | `5h ▅` | One glyph per window. |
| `"numeric"` | `number`, `numbers`, `num` | `5h 61%` | Raw figures for the credits lane; same as `percentage` for the rate-limit windows. |

```json
{ "ai_usage": { "provider": "codex", "display": "bar" } }
```

**Width.** `width` sets how many cells the `bar`, `capped_bar` and `block` styles draw, from `1` to `50` (default
`5`). The other styles ignore it.

```json
{ "ai_usage": { "provider": "claude", "display": "block", "width": 10 } }
```

**Hover text.** With any `display` except `"percentage"` and `"numeric"`, which already print the figures, the
whole widget carries an iTerm2 hidden annotation: hover anywhere over it to see every window that has a reading, drawn or
not, such as `5h: 61% used · 7d: 41% used · Fable: 22% used`. Set `hover` to `false` to leave it out. Other terminals
ignore the escape. Inside tmux it only reaches iTerm2 with `allow-passthrough` on and the sequence wrapped for
passthrough, which superline doesn't do. The Claude Code status line leaves it out, since Claude Code drops it.

**Threshold.** `threshold` is a percent-used warning level. When any visible lane crosses it, the whole widget
background switches to the theme's `modules.ai_usage.threshold_bg` color.

```json
{ "ai_usage": { "provider": "claude", "display": "sparkline", "threshold": 80 } }
```

**Credits.** `credits` adds a lane for usage credits: Claude reports dollars spent against the credit limit and Codex
reports the per-seat budget as a plain count. `credits_display` accepts the same styles as `display` plus
`"numeric"` for raw figures such as `$50/$100` or `411/12000`, and follows `display` when unset. `credits_label`
defaults to `" C "`. Set `credits_only_when_limited` to show the lane only once a session or weekly window has hit
100%, which is when the provider starts drawing on credits. A visible credits lane counts towards `threshold`.

```json
{ "ai_usage": { "provider": "claude", "credits": true, "credits_display": "numeric", "credits_only_when_limited": true } }
```

**Session countdown.** `session_time_remaining` shows how long until the session window resets. To show it only once
the session is nearly full, set `session_time_remaining_only_at_limit` to a fraction from `0` to `1`; `0.8` shows it
at 80% and above.

```json
{ "ai_usage": { "provider": "claude", "session_time_remaining": true, "session_time_remaining_only_at_limit": 0.8 } }
```

**States.** Until the first reading is cached the widget shows `…`. If the provider CLI isn't on `PATH` it shows `?`.
If the CLI is installed but not logged in it shows a logged-out user icon (``) until you log in. A cached reading
more than 12 hours old is not shown: the widget shows `…` while it refreshes, and a user icon with a question mark
(`󰭙`) if the CLI fails to report usage.

### Language modules

`python`, `node`, `java` and `cargo` share one behavior and differ only in how they detect a project and
which files can pin a version. Each shows its language icon when the current directory belongs to a project, and
adds the version when one is pinned. Every one takes a `version` option; it defaults to `true`, and setting it to
`false` leaves just the icon. `python` and `node` were previously called `python_env` and `nvm`; the old names
still work in both the config and theme files.

```json
{ "node": { "version": false } }
```

Versions come first from [mise](https://mise.jdx.dev) configs (`mise.toml`, `.mise.toml`,
`.config/mise/config.toml`, `.tool-versions` and their `.local` variants), searched from the current directory
upwards with the nearest declaration winning. A mise version beats one from a language-specific file such as
`.sdkmanrc`, since mise is what actually puts the tool on the path. The global mise config in `$HOME` is
deliberately ignored: these modules report what a project pins, and a global `python` entry would otherwise light
them up in every directory.

A `󱁤` marker (the Nerd Font
[`md-tools`](https://www.nerdfonts.com/cheat-sheet?q=md-tools) glyph, `U+F1064`) follows any version that came
from mise. Themes can change or hide it with each module's `mise_icon`
property. The marker stays even when `version` is `false`, since it says who manages the tool rather than which
one is pinned.

#### python

- **Detects** an active virtual env (venv, conda or mamba), or a directory pinned by `.python-version` or containing
  a `pyproject.toml`.
- **Shows** the virtual env name when one is active; `venv: false` hides it.
- **`version`** defaults to `true`. Inside a venv it reports the interpreter the env was built from, read from the
  env's `pyvenv.cfg` (venv, uv, virtualenv) or `conda-meta`. An env with neither is asked directly: the interpreter
  runs in the background and its answer is cached, with `…` shown until it lands. Outside a venv it reports the
  pinned version.

```json
{ "python": { "version": true, "venv": false } }
```

#### node

- **Detects** the Node version nvm has activated, or one pinned by `.nvmrc`.

#### java

- **Detects** a version pinned by `.sdkmanrc`.
- **Shows** the JDK distribution (corretto, Temurin, ...) as well as the major version; `jdk: false` hides it, and
  with `version` also off only the icon remains.
- Also accepted under its former name, `sdkman`.

```json
{ "java": { "jdk": false } }
```

#### cargo

- **Detects** a `Cargo.toml` in the current directory.
- **Pins** via `rust-toolchain.toml` or the legacy `rust-toolchain`, searched upwards from the current directory as
  rustup does, so workspace members pick up the pin at the workspace root.

### Themes

`theme` is a path to a theme JSON file, and `.json` is optional: `"rainbow"` is `rainbow.json`. Paths starting with
`/` are absolute; anything else is resolved relative to the config directory (`$HOME/.config/superline/`). If the
theme fails to load, superline falls back to `rainbow`.

superline comes with three themes, [`rainbow`](themes/rainbow.json), [`simple`](themes/simple.json) and
[`gruvbox`](themes/gruvbox.json). When the config names one of them and its file isn't in the config directory,
superline uses the copy built into the binary and writes nothing. A file of that name in the config directory takes
its place: editing a bundled theme on the Theme page and saving writes one, and deleting it gets the original back.
The theme picker in `superline config` (`p` on the Theme page) previews each theme on your
own prompt before you switch, and the Theme page edits a theme file with a live preview.

A theme file has two keys, `defaults` and `modules`:

```json
{
  "defaults": { "fg": "green", "bg": "black" },
  "modules": {
    "cargo": { "fg": "black", "bg": "burnt_orange" },
    "cwd": { "path_fg": "white", "bg_colors": ["red", "orange", "yellow", "green"] },
    "readonly": { "fg": 254, "bg": 124 }
  }
}
```

- **defaults** - the `fg` and `bg` used for anything a module doesn't set.
- **modules** - per-module overrides. Most modules accept `fg` and `bg`; some have extra colors (`git` has
  `staged_bg`, `pr` has `open_bg`, `cwd` takes a `bg_colors` array). Every icon a widget draws is a string property
  that defaults to its usual glyph (`cmd.user_symbol`, `git.branch_icon`, `git.staged_icon`, `battery.charging_icon`,
  `python.icon`, `mise_icon` on the language modules, and so on) - set one to `""` to hide it along with the space
  beside it. Anything omitted falls back to `defaults`. Padding is set with the module option above, not in
  the theme, which ignores a `padding` property.

Note that the `read_only` module is themed as `readonly`. The `node` and `python` modules also still accept their
old theme keys, `nvm` and `py`.

Colors are a name from `src/colors.rs` (for example `"green"` or `"warning_red"`), an ANSI 256-color code from
`0` to `255`, or `"none"` for the terminal's own color. [`themes/rainbow.json`](themes/rainbow.json) is a full
example, and `src/themes/custom.rs` lists every module name and property.

`"none"` as a background draws the segment on the terminal's own background, which suits transparent terminals and
minimal themes that only color the text; as a text color it is the terminal's default foreground:

```json
{ "defaults": { "fg": "green", "bg": "none" }, "modules": { "git": { "clean_bg": 29, "clean_fg": 255 } } }
```

Next to a clear segment there is no background to draw the separator arrow in, so: a colored segment going into a
clear one ends with its usual arrow; a clear segment going into a colored one opens it with the reverse arrow (like
right-side segments start); two clear segments are split by the outline separator (U+E0B1, or U+E0B5 when round)
in the text color; and a clear segment that ends a side gets a blank column, so the prompt keeps its width.

Every text color (`fg`, or a property ending in `_fg`) can also make its text bold, italic or underlined, with
`true`/`false` properties named the same way: `bold`, `italic` and `underline` go with `fg`, and `clean_bold`,
`clean_italic` and `clean_underline` with `clean_fg`. So `"git": { "clean_bold": true }` draws the branch name in
bold while the working tree is clean. Separators and the rest of the prompt are never affected.

## Claude Code status line

superline can also draw the [status line](https://code.claude.com/docs/en/statusline) at the bottom of Claude Code.
Set it up with:

```bash
superline install claude-code
```

This points `statusLine` in `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`) at
`superline claude-code`, and writes the default layout to `$HOME/.config/superline/claude-code.json`. If another status
line command is already set, it is left alone unless you pass `--force`. To wire it up by hand instead:

```json
{ "statusLine": { "type": "command", "command": "superline claude-code", "padding": 0 } }
```

The layout file has the same format as `config.json` - a `theme` and a list of `rows` with `left` and `right` sides -
and its `theme` names the same kind of theme file, so the prompt and the status line can share one. Edit it with
`superline config --claude-code`, which previews it with sample session data. Every row is drawn in full, and a row
whose widgets all have nothing to show is left out rather than drawn as a blank line.

Claude Code passes the session's data to the command on stdin. superline moves into the session's working directory
before drawing, so `cwd`, `read_only`, `git`, `kubernetes` and the language modules describe the directory Claude is
working in. Two widgets also read the session data:

- `ai_usage` with `"provider": "claude"` shows the five-hour and seven-day rate limits Claude Code reports, without
  asking the `claude` CLI. The Fable window and credits lane still come from the CLI's cached reading. Claude Code only
  reports rate limits for Pro and Max subscriptions, after the first response; until then the widget falls back to the
  cached reading as in the prompt.
- `pr` falls back to the pull request (or GitLab merge request) Claude Code reports when the `gh` lookup has none yet.
  That one carries no CI status, so it shows without the status dot, and its review state only distinguishes approved
  and changes requested, so only those show a review icon.

The shell-only widgets (`cmd`, `last_cmd_duration`, `shell`, `jobs`) have no shell to read in the status line.

The right side is aligned to `$COLUMNS` less a four-column margin, since Claude Code indents its status line. If the
right side wraps or sits too far in, change the margin with `--margin <n>`, or set the width outright with
`--columns <n>`, in the `command`.

![The default Claude Code status line](https://raw.githubusercontent.com/alxhill/superline/main/site/img/config/claude_code-default.png)

### Claude Code widgets

These draw only in `superline claude-code`, and each one is left out while Claude Code has nothing for it to show
(no vim mode, no agent, no cost yet, and so on). Their theme properties are under the module's own name, e.g.
`modules.claude_model.effort_fg`.

| Widget | Shows | Options |
|--------|-------|---------|
| `claude_model` | The model name, then the reasoning effort (`low` to `max`) in the theme's `effort_fg`, with a lightning bolt while fast mode is on. | `effort` and `fast_mode` (both default `true`) hide either part. |
| `claude_context` | How full the context window is. | `display` takes the `ai_usage` styles (default `"percentage"`) and `width` sets the cells of a bar or block (default `5`); `percent: true` adds the percentage after a bar, block or sparkline; `tokens: true` adds the tokens in use out of the window size, e.g. `92k/200k`; `threshold` switches to the theme's `threshold_bg` at that percentage. |
| `claude_cost` | The session's estimated cost in USD, e.g. `$3.47`. | |
| `claude_duration` | How long the session has run, e.g. `1h 5m`. | `api: true` shows the time spent waiting on the API instead. |
| `claude_cache` | The prompt cache's hit ratio, on `warm_bg` while the cache is warm and `cold_bg` once it has expired. | |
| `claude_vim` | The vim mode while vim mode is on, on `normal_bg`, `insert_bg` or `visual_bg`. | |
| `claude_agent` | The agent name when Claude Code runs with `--agent`. | |
| `claude_session` | The session's name or generated title. | `max_length` (default `30`) cuts longer names short; `0` never does. |

```json
{
  "theme": "rainbow",
  "rows": [
    {
      "left": [
        { "separator": "round" },
        { "padding": 0 },
        "claude_model",
        { "claude_context": { "display": "bar", "threshold": 80 } },
        { "padding": 1 },
        { "cwd": { "max_length": 40, "wanted_seg_num": 4 } },
        "git",
        "pr"
      ],
      "right": ["diff", "claude_cost", { "ai_usage": { "provider": "claude" } }, { "padding": 0 }]
    }
  ]
}
```

## Commands

| Command | What it does |
|---------|--------------|
| `superline install <shell>` | Append the prompt loader to the shell's config file. |
| `superline init <shell>` | Print the loader snippet to stdout instead. |
| `superline config` | Edit the config in an interactive terminal editor with a live prompt preview. `--config <path>` edits another file, and `--claude-code` edits the Claude Code status line layout. |
| `superline install claude-code` | Point Claude Code's status line at superline. `--force` replaces another status line command. |
| `superline claude-code` | Draw the Claude Code status line from the session data on stdin. `--sample` draws sample data instead, to try a layout from the terminal. |
| `superline clear-caches` | Wipe cached git status, PR lookups and AI usage so the next prompt starts cold. |
| `superline upgrade [VERSION]` | Replace the binary with the latest (or given) release's prebuilt one. `--check` only reports whether one is available. Also available as `superline update`. |

## Debugging a slow prompt

Set `SUPERLINE_DEBUG=1` to have superline print a timing report to **stderr** after it renders. The prompt on stdout is
unchanged, so this works in a live shell as well as from a one-off `superline show`.

```console
$ SUPERLINE_DEBUG=1 superline show -s 0 -c 200 fish >/dev/null
superline debug
  startup                 0.1ms
  prune caches            0.1ms
  config                  0.7ms
  theme                   0.6ms
  render                141.7ms
    row 1               140.9ms
      Cwd                 0.0ms
      Git               133.9ms
        git             133.8ms  refresh finished during wait
      Pr                  6.8ms
      Usage               0.1ms
        usage             0.1ms  hit fresh (age 14s)
    row 2                 0.3ms
      Node                0.1ms
    print                 0.0ms
  total                 143.1ms
```

Each module is timed where the prompt draws it, and any cached lookup it made is listed underneath with how it was
served: `hit fresh`, `hit stale (…), refresh spawned`, `miss, refresh spawned`, `refresh finished during wait`, or
`wait timed out, serving cache (…)`, or `fixture`. A module with no cache line under it did all of its work inline.
Rows render one after another, so the times down the tree add up to the `total` wall clock.

## Fixtures and demos

Set `SUPERLINE_FIXTURES` to a JSON file (or the JSON itself) to have widgets draw canned values instead of asking the
machine, a CLI or the network: the hostname, battery, clock, git status, PRs, AI usage and so on. A prompt then looks
the same on every machine, whatever is installed or signed in there, which is how the website screenshots and PR demos
are made:

```bash
SUPERLINE_FIXTURES='{"hostname":"devbox","battery":{"percentage":8,"state":"discharging"}}' superline show fish
```

[docs/fixtures.md](docs/fixtures.md) lists every key and its value, and
[examples/fixtures.json](examples/fixtures.json) sets them all.

## Using superline as a library

For the fastest possible prompt you can skip the config file entirely and compile your layout into a small Rust
program. `examples/minimalistic.rs` and `examples/rainbow.rs` are complete, runnable starting points.

```rust
use superline::modules::*;
use superline::powerline::{PowerlineRightBuilder, PowerlineShellBuilder};
use superline::terminal::Shell;
use superline::themes::CustomTheme;

fn main() {
    // Any theme file, such as a copy of themes/simple.json.
    CustomTheme::load("simple.json").expect("the theme loads");

    superline::Powerline::builder()
        .set_shell(Shell::Bare)
        .add_module(Cwd::<CustomTheme>::new(45, 4, false))
        .add_module(Git::<CustomTheme>::new())
        .add_module(ReadOnly::<CustomTheme>::new())
        .add_module(Cmd::<CustomTheme>::new("0"))
        .render(0);
}
```

`CustomTheme` reads its colours from the loaded theme file. A theme can also be a type that implements each module's
`*Scheme` trait, so a theme compiled into the program is just a struct with a few impls:

```rust
use superline::modules::*;
use superline::themes::DefaultColors;
use superline::Color;

struct Theme;

impl DefaultColors for Theme {
    fn default_fg() -> Color { Color(15) }
    fn default_bg() -> Color { Color(236) }
}

impl CmdScheme for Theme {
    fn cmd_failed_bg() -> Color { Color(161) }
}

fn main() {
    let mut prompt = superline::Powerline::new();
    prompt.add_module(Cmd::<Theme>::new("0"));
    // ...
}
```
