use std::fmt;
use std::fmt::{Display, Write};
use std::time::Duration;

use unicode_width::UnicodeWidthStr;

use crate::colors::Color;
use crate::config;
use crate::config::{
    GitBackend, LineSegment, SegmentPadding, SeparatorStyle, TerminalRuntimeMetadata, Widget,
    DEFAULT_GIT_STATUS_TIMEOUT_MS,
};
use crate::debug;
use crate::modules::{
    Battery, Cargo, ClaudeAgent, ClaudeCache, ClaudeContext, ClaudeCost, ClaudeDuration,
    ClaudeModel, ClaudeSession, ClaudeVim, Cmd, Cwd, DefaultPadding, Diff, ErrorMessage, Git,
    GitRemote, Hostname, Java, Jobs, Kubernetes, LastCmdDuration, LocalIp, MemoryUsage, Module,
    Node, Os, Pr, PrChecks, PrDiff, Python, ReadOnly, ShellName, Spacer, Sudo, Tailscale, Text,
    Time, Unknown, Usage, UsageWindows, Username,
};
use crate::terminal::*;
use crate::themes::{CompleteTheme, DefaultColors};

/// A coloured glyph drawn after a hyperlink segment's label, on the same
/// background, such as the PR's CI status dot.
#[derive(Clone, Copy)]
pub struct Marker<'a> {
    pub glyph: &'a str,
    pub color: Color,
    /// What iTerm2 shows when hovering over the glyph.
    pub note: Option<&'a str>,
}

impl<'a> Marker<'a> {
    pub fn new(glyph: &'a str, color: Color) -> Self {
        Marker {
            glyph,
            color,
            note: None,
        }
    }

    pub fn with_note(self, note: Option<&'a str>) -> Self {
        Marker { note, ..self }
    }
}

#[derive(Clone)]
pub struct Style {
    pub fg: FgColor,
    pub bg: BgColor,
    pub sep_fg: FgColor,
}

impl Style {
    /// Text in `fg`, with its text attributes, on `bg`. The separator is drawn
    /// in `bg` without attributes.
    pub fn simple(fg: Color, bg: Color) -> Style {
        Style {
            fg: fg.into(),
            bg: bg.into(),
            sep_fg: BgColor::from(bg).transpose(),
        }
    }
}

/// Spaces drawn on each side of a segment's text.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Padding {
    left: usize,
    right: usize,
}

impl From<SegmentPadding> for Padding {
    fn from(padding: SegmentPadding) -> Padding {
        let (left, right) = match padding {
            SegmentPadding::Small => (0, 0),
            SegmentPadding::Large => (1, 1),
            SegmentPadding::Left => (1, 0),
            SegmentPadding::Right => (0, 1),
        };
        Padding { left, right }
    }
}

#[derive(Debug, Copy, Clone)]
pub enum Separator {
    Chevron,
    Round,
    None,
}

#[derive(Debug, Eq, PartialEq)]
enum Direction {
    Left,
    Right,
}

impl Separator {
    fn for_direction(&self, direction: Direction) -> &'static str {
        match (self, direction) {
            (Separator::Chevron, Direction::Right) => "\u{e0b0}",
            (Separator::Chevron, Direction::Left) => "\u{e0b2}",
            (Separator::Round, Direction::Right) => "\u{e0b4}",
            (Separator::Round, Direction::Left) => "\u{e0b6}",
            (Separator::None, _) => "",
        }
    }

    /// The outline version of the glyph, drawn in a text colour between two
    /// segments that both sit on the terminal's own background, where the
    /// filled glyph would have no colour to be drawn in.
    fn thin(&self, direction: Direction) -> &'static str {
        match (self, direction) {
            (Separator::Chevron, Direction::Right) => "\u{e0b1}",
            (Separator::Chevron, Direction::Left) => "\u{e0b3}",
            (Separator::Round, Direction::Right) => "\u{e0b5}",
            (Separator::Round, Direction::Left) => "\u{e0b7}",
            (Separator::None, _) => "",
        }
    }

    /// Blank cells as wide as the glyph, drawn where a separator would close
    /// or open a segment on the terminal's own background, so the columns
    /// stay the same.
    fn blank(&self) -> &'static str {
        match self {
            Separator::None => "",
            Separator::Chevron | Separator::Round => " ",
        }
    }

    /// Column width of the glyph itself, so a zero-character separator
    /// doesn't throw off left/right prompt alignment.
    fn width(&self) -> usize {
        self.for_direction(Direction::Left).chars().count()
    }
}

impl From<&SeparatorStyle> for Separator {
    fn from(style: &SeparatorStyle) -> Self {
        match style {
            SeparatorStyle::Chevron => Separator::Chevron,
            SeparatorStyle::Round => Separator::Round,
            SeparatorStyle::None => Separator::None,
        }
    }
}

pub struct PowerlineBuilder {
    powerline: Powerline,
}

pub trait PowerlineShellBuilder {
    fn set_shell(self, shell: Shell) -> impl PowerlineLeftBuilder;
}

pub trait PowerlineLeftBuilder: PowerlineRightBuilder {
    fn start_right(self) -> impl PowerlineRightBuilder;
}

pub trait PowerlineRightBuilder {
    fn add_module<M: Module>(self, module: M) -> Self;
    fn change_separator(self, separator: Separator) -> Self;
    fn add_padding(self, padding: usize) -> Self;

    fn render(self, columns: usize);
}

impl PowerlineShellBuilder for PowerlineBuilder {
    fn set_shell(self, shell: Shell) -> impl PowerlineLeftBuilder {
        SHELL.set(shell).expect("Failed to set shell");
        self
    }
}

impl PowerlineRightBuilder for PowerlineBuilder {
    fn add_module<M: Module>(mut self, module: M) -> Self {
        self.powerline.add_module(module);
        self
    }

    fn change_separator(mut self, separator: Separator) -> Self {
        self.powerline.set_separator(separator);
        self
    }

    fn add_padding(mut self, padding: usize) -> Self {
        self.powerline.add_padding(padding);
        self
    }

    fn render(mut self, columns: usize) {
        self.powerline.print_left();
        self.powerline.print_padding(columns);
        self.powerline.print_right();
        println!();
    }
}

impl PowerlineLeftBuilder for PowerlineBuilder {
    fn start_right(mut self) -> impl PowerlineRightBuilder {
        self.powerline.start_right();
        self
    }
}

pub struct Powerline {
    left_buffer: String,
    left_columns: usize, // counting only visible characters...hopefully
    right_buffer: String,
    right_columns: usize, // likewise for the right buffer
    last_style: Option<Style>,
    last_style_right: Option<Style>,
    separator: Separator,
    direction: Direction,
    last_padding: bool,
    /// Whether any segment has been drawn.
    drawn: bool,
    /// The configured padding of the widget being drawn, which replaces the
    /// default each of its segments asks for.
    widget_padding: Option<SegmentPadding>,
    /// The padding the module being drawn declares for its segments.
    module_padding: SegmentPadding,
    /// Set by [`default_padding`], which asks a widget's module for its
    /// padding without drawing it.
    probe: Option<Option<DefaultPadding>>,
    /// The status timeout and backend of the row's `git` widget, which
    /// `git_remote` looks the status up with should it come first.
    git_status: (Duration, GitBackend),
}

impl Default for Powerline {
    fn default() -> Self {
        Self::new()
    }
}

impl Powerline {
    pub fn new() -> Powerline {
        Powerline {
            left_buffer: String::with_capacity(512),
            left_columns: 0,
            right_buffer: String::with_capacity(512),
            right_columns: 0,
            last_style: None,
            last_style_right: None,
            separator: Separator::Chevron,
            direction: Direction::Left,
            last_padding: false,
            drawn: false,
            widget_padding: None,
            module_padding: SegmentPadding::Large,
            probe: None,
            git_status: (
                Duration::from_millis(DEFAULT_GIT_STATUS_TIMEOUT_MS),
                GitBackend::Auto,
            ),
        }
    }

    pub fn builder() -> impl PowerlineShellBuilder {
        PowerlineBuilder {
            powerline: Default::default(),
        }
    }

    pub fn from_conf<T: CompleteTheme>(
        conf: &config::CommandLine,
        runtime_data: impl TerminalRuntimeMetadata,
    ) -> Self {
        let mut powerline = Powerline::new();
        let git_status = (conf.left.iter())
            .chain(conf.right.iter().flatten())
            .find_map(|widget| git_status_settings(&widget.segment));
        if let Some(git_status) = git_status {
            powerline.git_status = git_status;
        }
        powerline.add_conf_modules::<T>(&conf.left, &runtime_data);

        if let Some(right_modules) = &conf.right {
            powerline.start_right();
            powerline.add_conf_modules::<T>(right_modules, &runtime_data);
        }

        powerline
    }

    pub fn set_separator(&mut self, separator: Separator) {
        self.separator = separator;
    }

    #[inline(always)]
    fn write_segment<D: Display>(
        &mut self,
        seg: D,
        style: Style,
        padding: Padding,
        visible_width: Option<usize>,
        note: Option<Annotation>,
    ) -> fmt::Result {
        // The foreground the separator leaves on.
        let mut drawn_fg = None;

        // After padding, the segment opens with the alternate separator in
        // its own background. A segment on the terminal's background has no
        // colour to draw it in, so it gets blank cells instead.
        if self.last_padding {
            if style.bg.is_none() {
                write!(self.left_buffer, "{}", self.separator.blank())?;
            } else {
                write!(
                    self.left_buffer,
                    "{}{}{}",
                    style.sep_fg,
                    self.separator.for_direction(Direction::Left),
                    style.bg
                )?;
                drawn_fg = Some(style.sep_fg);
            }
            self.last_padding = false;
        }

        if let Some(last) = &self.last_style {
            self.left_columns += self.separator.width();
            let (cell_bg, fg, glyph) = match (last.bg.is_none(), style.bg.is_none()) {
                // The last segment's background points into this one's,
                // which may be the terminal's own.
                (false, _) => (
                    style.bg,
                    last.sep_fg,
                    self.separator.for_direction(Direction::Right),
                ),
                // Out of the terminal's background, this segment opens with
                // the alternate separator, as it does after padding.
                (true, false) => (
                    last.bg,
                    style.sep_fg,
                    self.separator.for_direction(Direction::Left),
                ),
                // Neither has a background to draw in, so the outline glyph
                // goes in the last segment's text colour.
                (true, true) => (
                    style.bg,
                    last.fg.plain(),
                    self.separator.thin(Direction::Right),
                ),
            };
            write!(self.left_buffer, "{}{}{}", cell_bg, fg, glyph)?;
            if cell_bg != style.bg {
                write!(self.left_buffer, "{}", style.bg)?;
            }
            drawn_fg = Some(fg);
        } else {
            write!(self.left_buffer, "{}", style.bg)?;
        };

        if drawn_fg != Some(style.fg) {
            write!(self.left_buffer, "{}", style.fg)?;
        }

        // The note covers the padding too, so the whole segment shows it.
        if let Some(note) = note {
            write!(self.left_buffer, "{note}")?;
        }

        let orig_len = self.left_buffer.len();
        write!(
            self.left_buffer,
            "{:left$}{}{:right$}",
            "",
            seg,
            "",
            left = padding.left,
            right = padding.right
        )?;

        // Count terminal cells, so wide characters take two columns. When the
        // segment carries invisible escapes (e.g. a hyperlink) the caller
        // passes the real visible width instead.
        self.left_columns += visible_width
            .map(|width| width + padding.left + padding.right)
            .unwrap_or_else(|| self.left_buffer[orig_len..].width());

        // Text attributes end with the segment, before any separator.
        write!(self.left_buffer, "{}", style.fg.attrs_off())?;

        self.last_style = Some(style);
        Ok(())
    }

    fn write_segment_right<D: Display>(
        &mut self,
        seg: D,
        style: Style,
        padding: Padding,
        visible_width: Option<usize>,
        note: Option<Annotation>,
    ) -> fmt::Result {
        let last = self.last_style_right.as_ref();
        if !style.bg.is_none() {
            // write the separator directly onto the current background
            write!(
                self.right_buffer,
                "{}{}{}",
                style.bg.transpose(),
                self.separator.for_direction(Direction::Left),
                style.bg
            )?;
        } else if let Some(last) = last.filter(|last| !last.bg.is_none()) {
            // Into the terminal's background, the last segment closes with
            // the alternate separator in its own background.
            write!(
                self.right_buffer,
                "{}{}{}",
                style.bg,
                last.sep_fg,
                self.separator.for_direction(Direction::Right)
            )?;
        } else if last.is_some() {
            // Neither has a background to draw in, so the outline glyph goes
            // in this segment's text colour.
            write!(
                self.right_buffer,
                "{}{}{}",
                style.bg,
                style.fg.plain(),
                self.separator.thin(Direction::Left)
            )?;
        } else {
            write!(self.right_buffer, "{}{}", style.bg, self.separator.blank())?;
        }
        self.right_columns += self.separator.width();

        // The separator above painted this segment's background as the
        // foreground, so the foreground always needs restoring here. Skipping
        // it when it matched the previous segment's background left text
        // drawn in its own background color.
        write!(self.right_buffer, "{}", style.fg)?;

        // The note covers the padding too, so the whole segment shows it.
        if let Some(note) = note {
            write!(self.right_buffer, "{note}")?;
        }

        let orig_len = self.right_buffer.len();
        write!(
            self.right_buffer,
            "{:left$}{}{:right$}",
            "",
            seg,
            "",
            left = padding.left,
            right = padding.right
        )?;

        // Count terminal cells, so wide characters take two columns. When the
        // segment carries invisible escapes (e.g. a hyperlink) the caller
        // passes the real visible width instead.
        self.right_columns += visible_width
            .map(|width| width + padding.left + padding.right)
            .unwrap_or_else(|| self.right_buffer[orig_len..].width());

        // Text attributes end with the segment, before any separator.
        write!(self.right_buffer, "{}", style.fg.attrs_off())?;

        self.last_style_right = Some(style);
        Ok(())
    }

    fn push_segment<D: Display>(
        &mut self,
        seg: D,
        style: Style,
        default: SegmentPadding,
        visible_width: Option<usize>,
        note: Option<&str>,
    ) {
        let padding: Padding = self.widget_padding.unwrap_or(default).into();
        let note = note
            .zip(visible_width)
            .map(|(message, width)| Annotation {
                cells: width + padding.left + padding.right,
                message,
            })
            .filter(|note| note.cells > 0);
        self.drawn = true;
        let _ = match self.direction {
            Direction::Left => self.write_segment(seg, style, padding, visible_width, note),
            Direction::Right => self.write_segment_right(seg, style, padding, visible_width, note),
        };
    }

    /// Adds a segment with the padding its module declares, unless the
    /// widget's padding is configured.
    pub fn add_segment<D: Display>(&mut self, seg: D, style: Style) {
        self.push_segment(seg, style, self.module_padding, None, None);
    }

    /// Adds a segment with no padding, unless the widget's padding is
    /// configured.
    pub fn add_short_segment<D: Display>(&mut self, seg: D, style: Style) {
        self.push_segment(seg, style, SegmentPadding::Small, None, None);
    }

    /// Adds a segment with `default` padding around its text, unless the
    /// widget's padding is configured.
    pub fn add_padded_segment<D: Display>(
        &mut self,
        seg: D,
        style: Style,
        default: SegmentPadding,
    ) {
        self.push_segment(seg, style, default, None, None);
    }

    /// Adds a segment whose text is an OSC 8 terminal hyperlink, followed by
    /// any coloured marker glyphs (e.g. the PR status dot and review icon)
    /// that share this segment's background instead of getting one of their
    /// own. The OSC, annotation and colour escapes are invisible, so the
    /// visible width is computed from `label` and the marker glyphs alone to
    /// keep column accounting (and right-prompt padding) correct.
    pub fn add_hyperlink_segment<'a>(
        &mut self,
        label: &str,
        url: &str,
        style: Style,
        markers: impl IntoIterator<Item = Marker<'a>>,
    ) {
        let seg = Hyperlink { url, label }.to_string();
        self.push_marked_segment(seg, label.width(), style, markers);
    }

    /// Adds a segment of `label` followed by coloured marker glyphs on its
    /// background, as [`Self::add_hyperlink_segment`] does without the link.
    pub fn add_marked_segment<'a>(
        &mut self,
        label: &str,
        style: Style,
        markers: impl IntoIterator<Item = Marker<'a>>,
    ) {
        self.push_marked_segment(label.to_string(), label.width(), style, markers);
    }

    fn push_marked_segment<'a>(
        &mut self,
        mut seg: String,
        mut visible_width: usize,
        style: Style,
        markers: impl IntoIterator<Item = Marker<'a>>,
    ) {
        for Marker { glyph, color, note } in markers {
            let cells = glyph.width();
            // separating space + the glyph itself
            visible_width += 1 + cells;
            let note = note
                .filter(|_| cells > 0)
                .map(|message| Annotation { cells, message }.to_string())
                .unwrap_or_default();
            let _ = write!(seg, " {}{}", note, tinted(glyph, color, &style));
        }
        self.push_segment(seg, style, self.module_padding, Some(visible_width), None);
    }

    /// Adds a segment of `text` followed by `suffix` in its own colour, both
    /// on this segment's background, e.g. the model name and its effort level.
    pub fn add_two_tone_segment(
        &mut self,
        text: &str,
        suffix: &str,
        suffix_fg: Color,
        style: Style,
    ) {
        let visible_width = text.width() + 1 + suffix.width();
        let seg = format!("{} {}", text, tinted(suffix, suffix_fg, &style));
        self.push_segment(seg, style, self.module_padding, Some(visible_width), None);
    }

    /// Whether the row has any segments, as opposed to only layout entries
    /// or widgets with nothing to show.
    pub fn has_segments(&self) -> bool {
        self.drawn
    }

    /// Adds a segment with an optional note that iTerm2 shows when hovering
    /// anywhere over it, padding included. The annotation escape and its note
    /// are invisible, so the visible width is that of `text` alone.
    pub fn add_annotated_segment(&mut self, text: &str, note: Option<&str>, style: Style) {
        self.push_segment(text, style, self.module_padding, Some(text.width()), note);
    }

    pub fn start_right(&mut self) {
        assert_eq!(self.direction, Direction::Left);
        self.close_left_buffer();
        self.direction = Direction::Right;
    }

    pub fn add_module<M: Module>(&mut self, mut module: M) {
        if let Some(probe) = &mut self.probe {
            *probe = Some(module.default_padding());
            return;
        }
        let span = debug::span(debug::type_label(std::any::type_name::<M>()));
        let outer = std::mem::replace(&mut self.module_padding, module.default_padding().padding);
        module.append_segments(self);
        self.module_padding = outer;
        span.finish();
    }

    fn add_conf_modules<T: CompleteTheme>(
        &mut self,
        widgets: &[Widget],
        runtime_data: &impl TerminalRuntimeMetadata,
    ) {
        let claude = runtime_data.claude_code();
        for widget in widgets {
            self.widget_padding = widget.padding;
            let module = &widget.segment;
            match module {
                LineSegment::Battery => self.add_module(Battery::<T>::new()),
                LineSegment::SmallSpacer => self.add_module(Spacer::<T>::small()),
                LineSegment::LargeSpacer => self.add_module(Spacer::<T>::large()),
                LineSegment::Python { version, venv } => {
                    self.add_module(Python::<T>::new(*version, *venv))
                }
                LineSegment::Cmd => {
                    self.add_module(Cmd::<T>::new(runtime_data.last_command_status()))
                }
                LineSegment::Cargo { version } => self.add_module(Cargo::<T>::new(*version)),
                LineSegment::Git {
                    status_timeout_ms,
                    backend,
                    worktrees,
                    repo,
                } => self.add_module(Git::<T>::with_config(
                    Duration::from_millis(*status_timeout_ms),
                    *backend,
                    *worktrees,
                    *repo,
                )),
                LineSegment::GitRemote { ahead_behind } => {
                    let (status_timeout, backend) = self.git_status;
                    self.add_module(GitRemote::<T>::with_config(
                        status_timeout,
                        backend,
                        *ahead_behind,
                    ))
                }
                LineSegment::Pr {
                    status,
                    hover,
                    review,
                } => self.add_module(
                    Pr::<T>::new(*status, *hover, *review)
                        .with_claude_code_pr(claude.and_then(|s| s.pr.as_ref())),
                ),
                LineSegment::PrChecks { review } => self.add_module(PrChecks::<T>::new(*review)),
                LineSegment::PrDiff => self.add_module(PrDiff::<T>::new()),
                LineSegment::Separator(style) => self.set_separator(style.into()),
                LineSegment::ReadOnly => self.add_module(ReadOnly::<T>::new()),
                LineSegment::Host | LineSegment::Hostname => self.add_module(Hostname::<T>::new()),
                LineSegment::Jobs => self.add_module(Jobs::<T>::new(runtime_data.job_count())),
                LineSegment::LocalIp => self.add_module(LocalIp::<T>::new()),
                LineSegment::Os => self.add_module(Os::<T>::new()),
                LineSegment::MemoryUsage { threshold } => {
                    self.add_module(MemoryUsage::<T>::new(*threshold))
                }
                LineSegment::Sudo => self.add_module(Sudo::<T>::new()),
                LineSegment::Tailscale { hover } => {
                    self.add_module(Tailscale::<T>::new(*hover && runtime_data.hover_text()))
                }
                LineSegment::Kubernetes => self.add_module(Kubernetes::<T>::new()),
                LineSegment::Shell => {
                    self.add_module(ShellName::<T>::new(runtime_data.shell_name()))
                }
                LineSegment::Text(text) => self.add_module(Text::<T>::new(text.clone())),
                LineSegment::User | LineSegment::Username => self.add_module(Username::<T>::new()),
                LineSegment::Padding(size) => self.add_padding(*size),
                LineSegment::Time { format } => match format {
                    Some(format) => self.add_module(Time::<T>::with_time_format(format.clone())),
                    None => self.add_module(Time::<T>::new()),
                },
                LineSegment::AiUsage {
                    provider,
                    session,
                    weekly,
                    fable,
                    display,
                    threshold,
                    session_label,
                    weekly_label,
                    fable_label,
                    credits,
                    credits_display,
                    credits_label,
                    credits_only_when_limited,
                    session_time_remaining,
                    session_time_remaining_only_at_limit,
                    hover,
                    width,
                } => self.add_module(
                    Usage::<T>::new(
                        *provider,
                        UsageWindows::new(
                            UsageWindows::session(*session, session_label.clone()),
                            UsageWindows::weekly(*weekly, weekly_label.clone()),
                            UsageWindows::fable(*fable, fable_label.clone()),
                            UsageWindows::credits(
                                *credits,
                                credits_label.clone(),
                                credits_display.unwrap_or(*display),
                                *credits_only_when_limited,
                            ),
                            *provider,
                        ),
                        *display,
                        *threshold,
                        *session_time_remaining,
                        *session_time_remaining_only_at_limit,
                        *hover && runtime_data.hover_text(),
                    )
                    .with_claude_code_limits(claude.and_then(|s| s.rate_limits.as_ref()))
                    .with_width(*width),
                ),
                LineSegment::ClaudeModel { effort, fast_mode } => {
                    self.add_module(ClaudeModel::<T>::new(claude, *effort, *fast_mode))
                }
                LineSegment::ClaudeContext {
                    display,
                    percent,
                    tokens,
                    threshold,
                    width,
                } => self.add_module(ClaudeContext::<T>::new(
                    claude, *display, *width, *percent, *tokens, *threshold,
                )),
                LineSegment::ClaudeCost => self.add_module(ClaudeCost::<T>::new(claude)),
                LineSegment::ClaudeDuration { api } => {
                    self.add_module(ClaudeDuration::<T>::new(claude, *api))
                }
                LineSegment::Diff => self.add_module(Diff::<T>::new(claude)),
                LineSegment::ClaudeCache => self.add_module(ClaudeCache::<T>::new(claude)),
                LineSegment::ClaudeVim => self.add_module(ClaudeVim::<T>::new(claude)),
                LineSegment::ClaudeAgent => self.add_module(ClaudeAgent::<T>::new(claude)),
                LineSegment::ClaudeSession { max_length } => {
                    self.add_module(ClaudeSession::<T>::new(claude, *max_length))
                }
                LineSegment::LastCmdDuration { min_run_time } => {
                    self.add_module(LastCmdDuration::<T>::new(
                        runtime_data.last_command_duration(),
                        Duration::from_millis(*min_run_time),
                    ))
                }
                LineSegment::Cwd {
                    max_length,
                    wanted_seg_num,
                    resolve_symlinks,
                } => self.add_module(Cwd::<T>::new(
                    *max_length,
                    *wanted_seg_num,
                    *resolve_symlinks,
                )),
                LineSegment::Node { version } => self.add_module(Node::<T>::new(*version)),
                LineSegment::Java { version, jdk } => {
                    self.add_module(Java::<T>::new(*version, *jdk))
                }
                LineSegment::Error { message } => {
                    self.add_module(ErrorMessage::<T>::new(message.clone()))
                }
                LineSegment::Unknown { name } => self.add_module(Unknown::<T>::new(name.clone())),
            };
        }
        self.widget_padding = None;
    }

    pub fn add_padding(&mut self, len: usize) {
        let padding = vec![" "; len].join("");
        match self.direction {
            Direction::Left => {
                // close out the buffer, write the padding, and leave the next write_segment
                // to handle adding the alternate separator
                self.close_left_buffer();
                self.left_columns += len + self.separator.width();
                let _ = write!(self.left_buffer, "{}{}", Reset, padding);
            }
            Direction::Right => {
                // close out the current blob and write the padding
                if let Some(last) = &self.last_style_right {
                    let close = self.closing_separator(last);
                    write!(self.right_buffer, "{}{}", close, padding).unwrap();
                    self.right_columns += self.separator.width();
                } else {
                    write!(self.right_buffer, "{}", padding).unwrap();
                }
                self.right_columns += len;
                self.last_style_right = None;
            }
        }

        self.last_padding = true;
    }

    pub fn print_left(&mut self) {
        if let Direction::Left = self.direction {
            self.close_left_buffer();
        }

        print!("{}{}", self.left_buffer, Reset);
    }

    pub fn print_padding(&self, total_columns: usize) {
        // no padding if there's no right buffer
        if self.direction == Direction::Left || self.right_buffer.is_empty() {
            return;
        }

        // careful not to underflow
        let padding = total_columns
            .checked_sub(self.left_columns)
            .and_then(|cols| cols.checked_sub(self.right_columns))
            .and_then(|cols| cols.checked_sub(1)) // extra padding for safety
            .unwrap_or(0);

        let padding = vec![" "; padding].join("");

        print!("{}", padding);
    }

    pub fn print_right(&self) {
        // no right buffer
        if self.direction == Direction::Left {
            return;
        }

        print!("{}{}", self.right_buffer, Reset);
    }

    fn close_left_buffer(&mut self) {
        // close out the left buffer with the right separator
        if let Some(last) = &self.last_style {
            let close = self.closing_separator(last);
            self.left_buffer.push_str(&close);
            self.left_columns += self.separator.width();
        }
        self.last_style = None;
    }

    /// The separator that ends a run of segments after `last`, on the
    /// terminal's background: the glyph in `last`'s background, or blank
    /// cells when `last` is on the terminal's background itself.
    fn closing_separator(&self, last: &Style) -> String {
        if last.bg.is_none() {
            format!("{}{}", Reset, self.separator.blank())
        } else {
            format!(
                "{}{}{}{}",
                Reset,
                last.sep_fg,
                self.separator.for_direction(Direction::Right),
                Reset
            )
        }
    }
}

/// `text` in its own colour and attributes inside a segment drawn in `style`,
/// which is restored after it so the terminal state matches what the renderer
/// records for the segment.
fn tinted(text: &str, color: Color, style: &Style) -> String {
    let fg = FgColor::from(color);
    format!(
        "{}{}{}{}{}",
        style.fg.attrs_off(),
        fg,
        text,
        fg.attrs_off(),
        style.fg
    )
}

/// The status timeout and backend a `git` widget asks for.
fn git_status_settings(segment: &LineSegment) -> Option<(Duration, GitBackend)> {
    match segment {
        LineSegment::Git {
            status_timeout_ms,
            backend,
            ..
        } => Some((Duration::from_millis(*status_timeout_ms), *backend)),
        _ => None,
    }
}

/// The padding a widget's module declares, as it would draw the widget. `None`
/// for layout entries that draw no segment.
pub fn default_padding(widget: &Widget) -> Option<DefaultPadding> {
    if matches!(
        widget.segment,
        LineSegment::Separator(_) | LineSegment::Padding(_)
    ) {
        return None;
    }
    let mut probe = Powerline::new();
    probe.probe = Some(None);
    probe.add_conf_modules::<ProbeTheme>(std::slice::from_ref(widget), &NoRuntimeData);
    probe.probe.flatten()
}

/// Every scheme's defaults, for modules that are built but not drawn.
struct ProbeTheme;

impl DefaultColors for ProbeTheme {
    fn default_bg() -> Color {
        Color::from_u8(0)
    }

    fn default_fg() -> Color {
        Color::from_u8(15)
    }
}

macro_rules! probe_schemes {
    ($($scheme:path),* $(,)?) => {
        $(impl $scheme for ProbeTheme {})*
    };
}

probe_schemes!(
    crate::modules::BatteryScheme,
    crate::modules::CargoScheme,
    crate::modules::ClaudeCodeScheme,
    crate::modules::CmdScheme,
    crate::modules::ErrorMessageScheme,
    crate::modules::ExitCodeScheme,
    crate::modules::DiffScheme,
    crate::modules::GitScheme,
    crate::modules::HostScheme,
    crate::modules::JavaScheme,
    crate::modules::JobsScheme,
    crate::modules::KubernetesScheme,
    crate::modules::LastCmdDurationScheme,
    crate::modules::LocalIpScheme,
    crate::modules::MemoryUsageScheme,
    crate::modules::NodeScheme,
    crate::modules::OsScheme,
    crate::modules::PrScheme,
    crate::modules::PythonScheme,
    crate::modules::ReadOnlyScheme,
    crate::modules::ShellScheme,
    crate::modules::SpacerScheme,
    crate::modules::SudoScheme,
    crate::modules::TailscaleScheme,
    crate::modules::TimeScheme,
    crate::modules::UnknownScheme,
    crate::modules::UsageScheme,
    crate::modules::UserScheme,
    crate::update::UpdateScheme,
);

impl crate::modules::CwdScheme for ProbeTheme {
    fn path_bg_colors() -> Vec<Color> {
        vec![Self::default_bg()]
    }
}

impl CompleteTheme for ProbeTheme {}

/// Stands in for the shell when a module is built but not drawn.
struct NoRuntimeData;

impl TerminalRuntimeMetadata for NoRuntimeData {
    fn shell_name(&self) -> String {
        String::new()
    }

    fn total_columns(&self) -> usize {
        0
    }

    fn last_command_duration(&self) -> Option<Duration> {
        None
    }

    fn last_command_status(&self) -> &str {
        "0"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::{Color, TextAttrs};

    #[test]
    fn none_separator_has_no_glyph() {
        assert_eq!(Separator::None.for_direction(Direction::Left), "");
        assert_eq!(Separator::None.for_direction(Direction::Right), "");
        assert_eq!(Separator::None.width(), 0);
    }

    #[test]
    fn other_separators_are_a_single_column_wide() {
        for sep in [Separator::Chevron, Separator::Round] {
            assert_eq!(sep.width(), 1);
        }
    }

    /// A drawn cell: its character, foreground and background, with `None`
    /// for the terminal's own colour.
    type DrawnCell = (char, Option<u8>, Option<u8>);

    /// Each printed character with the colours a terminal would draw it in,
    /// reading bare escapes.
    fn drawn_colors(buffer: &str) -> Vec<DrawnCell> {
        let (mut fg, mut bg) = (None, None);
        let mut drawn = Vec::new();
        let mut chars = buffer.chars();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                drawn.push((c, fg, bg));
                continue;
            }
            if chars.next() != Some('[') {
                continue;
            }
            let params: String = chars.by_ref().take_while(|c| *c != 'm').collect();
            let mut codes = params.split(';');
            while let Some(code) = codes.next() {
                match code {
                    "" | "0" => (fg, bg) = (None, None),
                    "39" => fg = None,
                    "49" => bg = None,
                    "38" | "48" => {
                        codes.next();
                        let color = codes.next().and_then(|n| n.parse().ok());
                        if code == "38" {
                            fg = color;
                        } else {
                            bg = color;
                        }
                    }
                    _ => {}
                }
            }
        }
        drawn
    }

    /// The cells of a separator glyph or blank in `buffer`, in order: every
    /// cell that is not part of a segment's ` x ` text.
    fn separators(buffer: &str) -> Vec<DrawnCell> {
        let drawn = drawn_colors(buffer);
        let mut out = Vec::new();
        let mut i = 0;
        while i < drawn.len() {
            // A padded one-letter segment: " x ".
            if i + 2 < drawn.len()
                && drawn[i].0 == ' '
                && drawn[i + 1].0.is_ascii_alphabetic()
                && drawn[i + 2].0 == ' '
            {
                i += 3;
            } else {
                out.push(drawn[i]);
                i += 1;
            }
        }
        out
    }

    const BLUE: u8 = 31;
    const GREEN: u8 = 2;
    const YELLOW: u8 = 3;

    fn coloured() -> Style {
        Style::simple(Color(15), Color(BLUE))
    }

    fn clear(fg: u8) -> Style {
        Style::simple(Color(fg), Color::NONE)
    }

    #[test]
    fn left_separators_next_to_the_terminal_background() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.add_segment("a", coloured());
        powerline.add_segment("b", clear(GREEN));
        powerline.add_segment("c", clear(YELLOW));
        powerline.add_segment("d", coloured());
        powerline.add_segment("e", clear(GREEN));
        powerline.close_left_buffer();

        let (right, left) = ('\u{e0b0}', '\u{e0b2}');
        assert_eq!(
            separators(&powerline.left_buffer),
            [
                // coloured → clear: the arrow in the coloured background.
                (right, Some(BLUE), None),
                // clear → clear: the outline arrow in the last text colour.
                ('\u{e0b1}', Some(GREEN), None),
                // clear → coloured: the coloured segment opens with a cap.
                (left, Some(BLUE), None),
                (right, Some(BLUE), None),
                // A clear last segment ends in a blank cell.
                (' ', None, None),
            ]
        );
        // Text keeps its own colours, on the terminal's background when clear.
        let drawn = drawn_colors(&powerline.left_buffer);
        let text = |c| drawn.iter().find(|cell| cell.0 == c).copied();
        assert_eq!(text('a'), Some(('a', Some(15), Some(BLUE))));
        assert_eq!(text('b'), Some(('b', Some(GREEN), None)));
        assert_eq!(text('c'), Some(('c', Some(YELLOW), None)));
        assert_eq!(text('d'), Some(('d', Some(15), Some(BLUE))));
    }

    #[test]
    fn right_separators_next_to_the_terminal_background() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.start_right();
        powerline.add_segment("a", clear(GREEN));
        powerline.add_segment("b", coloured());
        powerline.add_segment("c", clear(YELLOW));
        powerline.add_segment("d", clear(GREEN));
        powerline.add_padding(1);
        powerline.add_segment("e", coloured());
        powerline.add_segment("f", clear(GREEN));
        powerline.add_padding(1);

        let (right, left) = ('\u{e0b0}', '\u{e0b2}');
        assert_eq!(
            separators(&powerline.right_buffer),
            [
                // A clear first segment opens with a blank cell.
                (' ', None, None),
                // clear → coloured: the usual opening arrow.
                (left, Some(BLUE), None),
                // coloured → clear: the coloured segment closes with a cap.
                (right, Some(BLUE), None),
                // clear → clear: the outline arrow in the next text colour.
                ('\u{e0b3}', Some(GREEN), None),
                // A clear segment before padding closes with a blank cell.
                (' ', None, None),
                (' ', None, None),
                (left, Some(BLUE), None),
                (right, Some(BLUE), None),
                (' ', None, None),
                (' ', None, None),
            ]
        );
    }

    #[test]
    fn padding_next_to_a_clear_segment_keeps_its_blank() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.add_segment("a", clear(GREEN));
        powerline.add_padding(2);
        powerline.add_segment("b", clear(GREEN));
        powerline.add_padding(2);
        powerline.add_segment("c", coloured());
        powerline.close_left_buffer();
        // Each clear segment closes with a blank cell, then the padding; the
        // second also opens with one where a coloured segment has its cap.
        let blank = (' ', None, None);
        assert_eq!(
            separators(&powerline.left_buffer),
            [
                blank,
                blank,
                blank,
                blank,
                blank,
                blank,
                blank,
                ('\u{e0b2}', Some(BLUE), None),
                ('\u{e0b0}', Some(BLUE), None),
            ]
        );
    }

    #[test]
    fn round_separators_use_their_outline_glyphs() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.set_separator(Separator::Round);
        powerline.add_segment("a", clear(GREEN));
        powerline.add_segment("b", clear(GREEN));
        powerline.start_right();
        powerline.add_segment("c", clear(GREEN));
        powerline.add_segment("d", clear(YELLOW));
        let thin: Vec<char> = separators(&powerline.left_buffer)
            .into_iter()
            .chain(separators(&powerline.right_buffer))
            .map(|cell| cell.0)
            .filter(|c| *c != ' ')
            .collect();
        assert_eq!(thin, ['\u{e0b5}', '\u{e0b7}']);
    }

    #[test]
    fn clear_segments_take_as_many_columns_as_coloured_ones() {
        let _ = SHELL.set(Shell::Bare);
        for separator in [Separator::Chevron, Separator::Round, Separator::None] {
            let render = |styles: &[Style]| {
                let mut powerline = Powerline::new();
                powerline.set_separator(separator);
                for (i, style) in styles.iter().enumerate() {
                    if i == 2 {
                        powerline.add_padding(1);
                    }
                    powerline.add_segment("x", style.clone());
                }
                powerline.close_left_buffer();
                powerline.start_right();
                for style in styles {
                    powerline.add_segment("y", style.clone());
                }
                powerline.add_padding(1);
                let printed = |buffer: &str| drawn_colors(buffer).len();
                (
                    powerline.left_columns,
                    powerline.right_columns,
                    printed(&powerline.left_buffer),
                    printed(&powerline.right_buffer),
                )
            };
            let all = [coloured(), coloured(), coloured(), coloured()];
            let (left, right, left_printed, right_printed) = render(&all);
            // The counts match what is printed, however the colours mix.
            for styles in [
                [clear(GREEN), clear(GREEN), clear(GREEN), clear(GREEN)],
                [coloured(), clear(GREEN), coloured(), clear(GREEN)],
                [clear(GREEN), coloured(), clear(GREEN), coloured()],
            ] {
                assert_eq!(
                    render(&styles),
                    (left, right, left_printed, right_printed),
                    "{separator:?}"
                );
            }
        }
    }

    #[test]
    fn right_segment_restores_its_foreground_after_the_separator() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.start_right();
        let dark = Color::from_u8(235);
        let orange = Color::from_u8(208);
        powerline.add_segment("user", Style::simple(Color::from_u8(223), dark));
        // The second segment's text color equals the first segment's
        // background, which used to be mistaken for an already-active color.
        powerline.add_segment("cargo", Style::simple(dark, orange));

        let buffer = &powerline.right_buffer;
        let before_cargo = &buffer[..buffer.rfind(" cargo ").unwrap()];
        let separator = powerline.separator.for_direction(Direction::Left);
        let after_separator = &before_cargo[before_cargo.rfind(separator).unwrap()..];
        assert!(
            after_separator.contains(&FgColor::from(dark).to_string()),
            "cargo segment must set its foreground after the separator; got {after_separator:?}"
        );
    }

    #[test]
    fn none_separator_does_not_widen_the_left_prompt() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.set_separator(Separator::None);
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        powerline.add_segment("one", style.clone());
        powerline.add_segment("two", style);

        // " one " (5) + " two " (5), no separator glyph counted between them
        assert_eq!(powerline.left_columns, 10);
    }

    #[test]
    fn wide_characters_count_two_columns() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.set_separator(Separator::None);
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        powerline.add_segment("データ", style.clone());
        powerline.start_right();
        powerline.add_segment("日本語", style);

        // " データ " and " 日本語 ": three double-width characters plus padding
        assert_eq!(powerline.left_columns, 8);
        assert_eq!(powerline.right_columns, 8);
    }

    fn flush_powerline() -> Powerline {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.set_separator(Separator::None);
        powerline
    }

    /// The text a terminal shows for `buffer`, without its colour, link and
    /// annotation escapes.
    fn visible(buffer: &str) -> String {
        let mut out = String::new();
        let mut chars = buffer.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek()) {
                ('\x1b', Some('[')) => {
                    chars.find(|c| c.is_ascii_alphabetic());
                }
                ('\x1b', Some(']')) => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next() == Some('\\')) {
                            break;
                        }
                    }
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// Each padding with the spaces it draws before and after the text.
    const PADDINGS: [(SegmentPadding, &str, &str); 4] = [
        (SegmentPadding::Small, "", ""),
        (SegmentPadding::Large, " ", " "),
        (SegmentPadding::Left, " ", ""),
        (SegmentPadding::Right, "", " "),
    ];

    #[test]
    fn widget_padding_replaces_every_segment_default_on_both_sides() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        for (padding, before, after) in PADDINGS {
            let mut powerline = flush_powerline();
            powerline.widget_padding = Some(padding);
            for side in 0..2 {
                if side == 1 {
                    powerline.start_right();
                }
                powerline.add_segment("one", style.clone());
                powerline.add_short_segment("two", style.clone());
                powerline.add_padded_segment("six", style.clone(), SegmentPadding::Left);
                powerline.add_padded_segment("ten", style.clone(), SegmentPadding::Right);
            }

            let expected: String = ["one", "two", "six", "ten"]
                .map(|text| format!("{before}{text}{after}"))
                .concat();
            let columns = 4 * (3 + before.len() + after.len());
            assert_eq!(visible(&powerline.left_buffer), expected, "{padding:?}");
            assert_eq!(visible(&powerline.right_buffer), expected, "{padding:?}");
            assert_eq!(powerline.left_columns, columns, "{padding:?}");
            assert_eq!(powerline.right_columns, columns, "{padding:?}");
        }
    }

    #[test]
    fn padded_segment_matches_text_padded_by_hand() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let mut padded = flush_powerline();
        let mut by_hand = flush_powerline();
        for side in 0..2 {
            if side == 1 {
                padded.start_right();
                by_hand.start_right();
            }
            for (padding, before, after) in PADDINGS {
                padded.add_padded_segment("env", style.clone(), padding);
                by_hand.add_short_segment(format!("{before}env{after}"), style.clone());
            }
        }

        assert_eq!(padded.left_buffer, by_hand.left_buffer);
        assert_eq!(padded.right_buffer, by_hand.right_buffer);
        assert_eq!(visible(&padded.left_buffer), "env env  envenv ");
        // "env" four times, plus a space for small, two for large, and one
        // each for left and right.
        for columns in [
            padded.left_columns,
            padded.right_columns,
            by_hand.left_columns,
            by_hand.right_columns,
        ] {
            assert_eq!(columns, 4 * 3 + 4);
        }
    }

    /// Draws a plain segment, one with its own padding, and a link.
    struct Declares(DefaultPadding);

    impl Module for Declares {
        fn default_padding(&self) -> DefaultPadding {
            self.0
        }

        fn append_segments(&mut self, powerline: &mut Powerline) {
            let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
            powerline.add_segment("one", style.clone());
            powerline.add_padded_segment("two", style.clone(), SegmentPadding::Right);
            powerline.add_hyperlink_segment("#1", "https://example.com/1", style, None);
        }
    }

    #[test]
    fn segments_get_the_padding_their_module_declares() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        for (padding, before, after) in PADDINGS {
            for side in 0..2 {
                let mut powerline = flush_powerline();
                if side == 1 {
                    powerline.start_right();
                }
                powerline.add_module(Declares(padding.into()));
                // Outside a module, a segment is large again.
                powerline.add_segment("out", style.clone());

                let (buffer, columns) = if side == 0 {
                    (&powerline.left_buffer, powerline.left_columns)
                } else {
                    (&powerline.right_buffer, powerline.right_columns)
                };
                let expected = format!("{before}one{after}two {before}#1{after} out ");
                assert_eq!(visible(buffer), expected, "{padding:?}");
                assert_eq!(columns, expected.chars().count(), "{padding:?}");
            }
        }
    }

    #[test]
    fn widget_padding_wins_over_what_the_module_declares() {
        let mut powerline = flush_powerline();
        powerline.widget_padding = Some(SegmentPadding::Left);
        powerline.add_module(Declares(SegmentPadding::Small.into()));
        assert_eq!(visible(&powerline.left_buffer), " one two #1");
    }

    #[test]
    fn default_padding_asks_the_module_without_drawing_it() {
        let widget = |json: &str| serde_json::from_str::<Widget>(json).unwrap();
        for (json, padding) in [
            (r#"{"cwd":{"max_length":9,"wanted_seg_num":2}}"#, "left"),
            (r#"{"last_cmd_duration":{"min_run_time":5}}"#, "left"),
            (r#""cmd""#, "small"),
            (r#""shell""#, "small"),
            (r#""small_spacer""#, "small"),
            (r#""large_spacer""#, "large"),
            (r#"{"git":{"padding":"small"}}"#, "large"),
            (r#""pr""#, "large"),
            (r#"{"text":"hi"}"#, "large"),
            (r#""python""#, "large; venv label right"),
            (r#""future_widget""#, "large"),
        ] {
            let declared = default_padding(&widget(json)).map(|p| p.to_string());
            assert_eq!(declared.as_deref(), Some(padding), "{json}");
        }
        assert_eq!(default_padding(&widget(r#"{"padding":2}"#)), None);
        assert_eq!(default_padding(&widget(r#"{"separator":"round"}"#)), None);
    }

    #[test]
    fn default_segment_padding_is_unchanged() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let mut powerline = flush_powerline();
        powerline.add_segment("one", style.clone());
        powerline.add_short_segment("two", style.clone());
        powerline.add_hyperlink_segment("#12", "https://example.com/pr/12", style, None);
        assert_eq!(visible(&powerline.left_buffer), " one two #12 ");
        assert_eq!(powerline.left_columns, 5 + 3 + 5);
    }

    #[test]
    fn annotation_covers_the_whole_segment_and_takes_no_columns() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        for (padding, before, after) in PADDINGS {
            let mut powerline = flush_powerline();
            powerline.widget_padding = Some(padding);
            powerline.add_annotated_segment("5h ▅ 7d ▃", Some("5h: 61% used"), style.clone());
            powerline.start_right();
            powerline.add_annotated_segment("5h ▅ 7d ▃", Some("5h: 61% used"), style.clone());

            let expected = format!("{before}5h ▅ 7d ▃{after}");
            let width = 9 + before.len() + after.len();
            for (buffer, columns) in [
                (&powerline.left_buffer, powerline.left_columns),
                (&powerline.right_buffer, powerline.right_columns),
            ] {
                assert!(
                    buffer.contains(&format!(
                        "\x1b]1337;AddHiddenAnnotation={width}|5h: 61% used\x07{expected}"
                    )),
                    "{buffer:?}"
                );
                assert_eq!(visible(buffer), expected, "{padding:?}");
                assert_eq!(columns, width, "{padding:?}");
            }
        }
    }

    #[test]
    fn annotated_segment_without_a_note_matches_a_plain_one() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let mut annotated = flush_powerline();
        let mut plain = flush_powerline();
        annotated.add_annotated_segment("5h 12%", None, style.clone());
        plain.add_segment("5h 12%", style);
        assert_eq!(annotated.left_buffer, plain.left_buffer);
        assert_eq!(annotated.left_columns, plain.left_columns);
    }

    #[test]
    fn right_padding_after_padding_closes_the_segment_once() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.set_separator(Separator::Round);
        powerline.start_right();
        powerline.add_segment(
            "superline",
            Style::simple(Color::from_u8(15), Color::from_u8(0)),
        );
        powerline.add_padding(1);
        powerline.add_padding(0);

        let close = Separator::Round.for_direction(Direction::Right);
        assert_eq!(visible(&powerline.right_buffer).matches(close).count(), 1);
        assert_eq!(
            powerline.right_columns,
            visible(&powerline.right_buffer).width()
        );
    }

    #[test]
    fn hyperlink_width_includes_the_widget_padding() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let marker = Some(Marker::new("●", Color::from_u8(2)));
        let cases = PADDINGS
            .map(|(padding, before, after)| (Some(padding), before, after))
            .into_iter()
            .chain([(None, " ", " ")]);
        for (padding, before, after) in cases {
            let mut powerline = flush_powerline();
            powerline.widget_padding = padding;
            powerline.add_hyperlink_segment(
                "#12",
                "https://example.com/pr/12",
                style.clone(),
                marker,
            );
            powerline.start_right();
            powerline.add_hyperlink_segment(
                "#12",
                "https://example.com/pr/12",
                style.clone(),
                marker,
            );

            // "#12" plus a space and the marker glyph is five cells.
            let expected = format!("{before}#12 ●{after}");
            let width = 5 + before.len() + after.len();
            assert_eq!(visible(&powerline.left_buffer), expected, "{padding:?}");
            assert_eq!(visible(&powerline.right_buffer), expected, "{padding:?}");
            assert_eq!(powerline.left_columns, width, "{padding:?}");
            assert_eq!(powerline.right_columns, width, "{padding:?}");
        }
    }

    #[test]
    fn a_marker_note_annotates_only_the_glyph() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let url = "https://example.com/pr/12";
        let marker = Marker::new("●", Color::from_u8(2));
        let mut plain = flush_powerline();
        let mut noted = flush_powerline();
        plain.add_hyperlink_segment("#12", url, style.clone(), Some(marker));
        noted.add_hyperlink_segment(
            "#12",
            url,
            style.clone(),
            Some(marker.with_note(Some("1 failed: lint"))),
        );

        assert!(
            noted
                .left_buffer
                .contains("\x1b]1337;AddHiddenAnnotation=1|1 failed: lint\x07"),
            "{:?}",
            noted.left_buffer
        );
        // The note sits after the link closes, so hovering over the PR
        // number shows nothing new.
        let link_end = noted.left_buffer.find("\x1b]8;;\x1b\\").unwrap();
        let note_start = noted.left_buffer.find("\x1b]1337").unwrap();
        assert!(link_end < note_start, "{:?}", noted.left_buffer);
        assert_eq!(visible(&noted.left_buffer), visible(&plain.left_buffer));
        assert_eq!(noted.left_columns, plain.left_columns);

        // A theme that hides the glyph leaves nothing to hover over.
        let mut hidden = flush_powerline();
        hidden.add_hyperlink_segment(
            "#12",
            url,
            style,
            Some(Marker::new("", Color::from_u8(2)).with_note(Some("1 failed: lint"))),
        );
        assert!(
            !hidden.left_buffer.contains("1337"),
            "{:?}",
            hidden.left_buffer
        );
    }

    #[test]
    fn hyperlink_markers_each_take_a_space_and_their_glyph() {
        let style = Style::simple(Color::from_u8(15), Color::from_u8(0));
        let markers = [
            Marker::new("●", Color::from_u8(2)),
            Marker::new("\u{f0008}", Color::from_u8(10)),
        ];
        let mut powerline = flush_powerline();
        powerline.add_hyperlink_segment("#12", "https://example.com/pr/12", style, markers);

        assert_eq!(visible(&powerline.left_buffer), " #12 ● \u{f0008} ");
        assert_eq!(powerline.left_columns, 2 + 3 + 2 + 2);
        assert!(
            powerline.left_buffer.contains("\x1b[38;5;10m\u{f0008}"),
            "{:?}",
            powerline.left_buffer
        );
    }

    const BOLD_UNDERLINE: TextAttrs = TextAttrs {
        bold: true,
        italic: false,
        underline: true,
    };

    const ITALIC: TextAttrs = TextAttrs {
        bold: false,
        italic: true,
        underline: false,
    };

    /// Each printed character with the attributes a terminal would draw it
    /// in, reading bare escapes, and the attributes still on at the end.
    fn drawn_attrs(buffer: &str) -> (Vec<(char, TextAttrs)>, TextAttrs) {
        let mut attrs = TextAttrs::NONE;
        let mut drawn = Vec::new();
        let mut chars = buffer.chars();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                drawn.push((c, attrs));
                continue;
            }
            match chars.next() {
                Some('[') => {
                    let params: String = chars.by_ref().take_while(|c| *c != 'm').collect();
                    let mut codes = params.split(';');
                    while let Some(code) = codes.next() {
                        match code {
                            "" | "0" => attrs = TextAttrs::NONE,
                            "1" => attrs.bold = true,
                            "3" => attrs.italic = true,
                            "4" => attrs.underline = true,
                            "22" => attrs.bold = false,
                            "23" => attrs.italic = false,
                            "24" => attrs.underline = false,
                            "38" | "48" => {
                                codes.next();
                                codes.next();
                            }
                            _ => {}
                        }
                    }
                }
                // OSC 8 hyperlinks run to ST (ESC \).
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        (drawn, attrs)
    }

    /// Only `styled` is drawn with `attrs`; every other visible character,
    /// separators included, is drawn without any, and nothing is left on.
    fn assert_attrs_stay_in(buffer: &str, styled: char, attrs: TextAttrs) {
        let (drawn, end) = drawn_attrs(buffer);
        assert!(drawn.iter().any(|(c, _)| *c == styled), "{buffer:?}");
        for (c, drawn_with) in drawn {
            match c {
                c if c == styled => assert_eq!(drawn_with, attrs, "{buffer:?}"),
                // A segment's own padding spaces share its attributes.
                ' ' => {}
                c => assert!(
                    drawn_with.is_empty(),
                    "{c:?} drawn with {drawn_with:?} in {buffer:?}"
                ),
            }
        }
        assert!(end.is_empty(), "attributes left on after {buffer:?}");
    }

    fn bold_style() -> Style {
        Style::simple(Color(15).with_attrs(BOLD_UNDERLINE), Color(31))
    }

    #[test]
    fn text_attributes_stay_inside_their_left_segment() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        let plain = Style::simple(Color(15), Color(31));
        powerline.add_segment("a", plain.clone());
        powerline.add_segment("B", bold_style());
        powerline.add_segment("B", bold_style());
        powerline.add_padding(2);
        powerline.add_segment("B", bold_style());
        powerline.add_short_segment("c", plain);
        powerline.add_segment("B", bold_style());
        powerline.close_left_buffer();

        assert_attrs_stay_in(&powerline.left_buffer, 'B', BOLD_UNDERLINE);
    }

    #[test]
    fn text_attributes_stay_inside_their_right_segment() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.start_right();
        powerline.add_segment("B", bold_style());
        powerline.add_segment("a", Style::simple(Color(15), Color(31)));
        powerline.add_segment("B", bold_style());
        powerline.add_padding(1);
        powerline.add_segment("B", bold_style());

        assert_attrs_stay_in(&powerline.right_buffer, 'B', BOLD_UNDERLINE);
    }

    #[test]
    fn a_marker_glyph_gets_its_own_attributes_and_restores_the_segments() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        powerline.add_hyperlink_segment(
            "BB",
            "https://example.com",
            bold_style(),
            Some(Marker::new("m", Color(2).with_attrs(ITALIC))),
        );
        powerline.add_segment("a", Style::simple(Color(15), Color(31)));
        powerline.close_left_buffer();

        let (drawn, end) = drawn_attrs(&powerline.left_buffer);
        let text: String = drawn.iter().map(|(c, _)| c).collect();
        assert!(text.starts_with(" BB m "), "{text:?}");
        let attrs: Vec<TextAttrs> = drawn.iter().map(|(_, attrs)| *attrs).collect();
        assert_eq!(attrs[1..3], [BOLD_UNDERLINE, BOLD_UNDERLINE]);
        assert_eq!(attrs[4], ITALIC);
        // Back to the segment's attributes for its closing space.
        assert_eq!(attrs[5], BOLD_UNDERLINE);
        assert!(attrs[6..].iter().all(|attrs| attrs.is_empty()));
        assert!(end.is_empty());
    }

    #[test]
    fn text_attributes_do_not_change_the_column_count() {
        let _ = SHELL.set(Shell::Bare);
        let mut plain = Powerline::new();
        plain.add_segment("one", Style::simple(Color(15), Color(31)));
        plain.start_right();
        plain.add_segment("two", Style::simple(Color(15), Color(31)));

        let mut styled = Powerline::new();
        styled.add_segment("one", bold_style());
        styled.start_right();
        styled.add_segment("two", bold_style());

        assert_eq!(styled.left_columns, plain.left_columns);
        assert_eq!(styled.right_columns, plain.right_columns);
    }

    #[test]
    fn plain_styles_emit_no_attribute_escapes() {
        let _ = SHELL.set(Shell::Bare);
        let mut powerline = Powerline::new();
        let style = Style::simple(Color(15), Color(31));
        powerline.add_hyperlink_segment(
            "#1",
            "https://example.com",
            style.clone(),
            Some(Marker::new("m", Color(2))),
        );
        powerline.add_segment("a", style.clone());
        powerline.close_left_buffer();
        powerline.start_right();
        powerline.add_segment("b", style);

        for buffer in [&powerline.left_buffer, &powerline.right_buffer] {
            for code in ["1", "3", "4", "22", "23", "24"] {
                assert!(!buffer.contains(&format!("\x1b[{code}m")), "{buffer:?}");
            }
        }
    }
}
