use std::marker::PhantomData;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::cache::{Cached, Lookup, Source};
use crate::colors::{self, Color};
use crate::config::SegmentPadding;
use crate::platform;
use crate::powerline::Marker;
use crate::themes::DefaultColors;
use crate::utils::join_non_empty;
use crate::{Powerline, Style};

use super::{DefaultPadding, Module};

/// The CLI inside the macOS app, for installs that never put `tailscale` on
/// `PATH` (the App Store and standalone builds).
const MACOS_APP_CLI: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

/// How long a status read stays fresh. `tailscale status` takes a few hundred
/// milliseconds, so it always runs in the background; this bounds how long a
/// `tailscale up` or `down` takes to show.
const CACHE_TTL: Duration = Duration::from_secs(5);

/// Shows this machine's Tailscale name and a dot coloured by its connection
/// state, read in the background through [`TailscaleLookup`]. Hidden when
/// Tailscale is not installed.
pub struct Tailscale<S: TailscaleScheme> {
    /// Whether hovering over the dot in iTerm2 describes the connection.
    hover: bool,
    scheme: PhantomData<S>,
}

pub trait TailscaleScheme: DefaultColors {
    const TAILSCALE_ICON: &'static str = "\u{f0582}"; // nf-md-vpn
    const TAILSCALE_STATUS_ICON: &'static str = "\u{25cf}"; // ● black circle
    const TAILSCALE_CONNECTED_FG: Color = colors::light_green();
    const TAILSCALE_CONNECTING_FG: Color = colors::light_yellow();
    const TAILSCALE_DISCONNECTED_FG: Color = colors::light_red();
    const TAILSCALE_NEEDS_LOGIN_FG: Color = colors::light_yellow();

    fn tailscale_fg() -> Color {
        Self::default_fg()
    }

    fn tailscale_bg() -> Color {
        Self::default_bg()
    }

    fn tailscale_icon() -> &'static str {
        Self::TAILSCALE_ICON
    }

    fn tailscale_status_icon() -> &'static str {
        Self::TAILSCALE_STATUS_ICON
    }

    fn tailscale_connected_fg() -> Color {
        Self::TAILSCALE_CONNECTED_FG
    }

    fn tailscale_connecting_fg() -> Color {
        Self::TAILSCALE_CONNECTING_FG
    }

    fn tailscale_disconnected_fg() -> Color {
        Self::TAILSCALE_DISCONNECTED_FG
    }

    fn tailscale_needs_login_fg() -> Color {
        Self::TAILSCALE_NEEDS_LOGIN_FG
    }
}

impl<S: TailscaleScheme> Default for Tailscale<S> {
    fn default() -> Self {
        Self::new(true)
    }
}

impl<S: TailscaleScheme> Tailscale<S> {
    pub fn new(hover: bool) -> Self {
        Self {
            hover,
            scheme: PhantomData,
        }
    }
}

/// Where this machine's connection to its tailnet stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TailscaleState {
    Connected,
    Connecting,
    /// Stopped with `tailscale down`, or the daemon is not running.
    Disconnected,
    /// Logged out, or waiting for an admin to approve the machine.
    NeedsLogin,
}

impl TailscaleState {
    /// Collapses tailscaled's `BackendState`.
    fn from_backend_state(state: &str) -> Self {
        match state {
            "Running" => Self::Connected,
            "Starting" => Self::Connecting,
            "NeedsLogin" | "NeedsMachineAuth" => Self::NeedsLogin,
            _ => Self::Disconnected,
        }
    }

    fn fg<S: TailscaleScheme>(self) -> Color {
        match self {
            Self::Connected => S::tailscale_connected_fg(),
            Self::Connecting => S::tailscale_connecting_fg(),
            Self::Disconnected => S::tailscale_disconnected_fg(),
            Self::NeedsLogin => S::tailscale_needs_login_fg(),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Connecting => "Connecting",
            Self::Disconnected => "Disconnected",
            Self::NeedsLogin => "Needs login",
        }
    }
}

/// What the widget shows of `tailscale status`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TailscaleStatus {
    pub state: TailscaleState,
    /// The machine's name in the tailnet: the first label of its MagicDNS
    /// name, else its OS hostname.
    #[serde(default)]
    pub name: Option<String>,
    /// The full MagicDNS name, without the trailing dot.
    #[serde(default)]
    pub dns_name: Option<String>,
    /// The machine's Tailscale IPv4 address, else its IPv6 one.
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub tailnet: Option<String>,
}

impl TailscaleStatus {
    fn disconnected() -> Self {
        TailscaleStatus {
            state: TailscaleState::Disconnected,
            name: None,
            dns_name: None,
            ip: None,
            tailnet: None,
        }
    }

    /// What hovering over the dot shows, e.g. `Connected to example.com as
    /// devbox.example.ts.net (100.64.0.1)`.
    fn hover_note(&self) -> String {
        let mut note = self.state.describe().to_string();
        if let Some(tailnet) = &self.tailnet {
            note.push_str(&format!(" to {tailnet}"));
        }
        if let Some(name) = self.dns_name.as_ref().or(self.name.as_ref()) {
            note.push_str(&format!(" as {name}"));
        }
        if let Some(ip) = &self.ip {
            note.push_str(&format!(" ({ip})"));
        }
        note
    }
}

/// The parts of `tailscale status --json` the widget reads.
#[derive(Deserialize)]
struct StatusJson {
    #[serde(rename = "BackendState")]
    backend_state: String,
    #[serde(rename = "Self")]
    this: Option<SelfJson>,
    #[serde(rename = "CurrentTailnet")]
    current_tailnet: Option<TailnetJson>,
}

#[derive(Deserialize)]
struct SelfJson {
    #[serde(rename = "HostName", default)]
    host_name: String,
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TailnetJson {
    #[serde(rename = "Name", default)]
    name: String,
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// Reads `tailscale status --json` output. Anything that is not a status,
/// such as the error the CLI prints when it cannot reach tailscaled, reads as
/// disconnected.
fn parse_status(output: &[u8]) -> TailscaleStatus {
    let Ok(json) = serde_json::from_slice::<StatusJson>(output) else {
        return TailscaleStatus::disconnected();
    };
    let this = json.this.as_ref();
    let dns_name = this.and_then(|this| non_empty(this.dns_name.trim_end_matches('.')));
    let name = dns_name
        .as_deref()
        .and_then(|dns| dns.split('.').next())
        .and_then(non_empty)
        .or_else(|| this.and_then(|this| non_empty(&this.host_name)));
    let ips = this
        .and_then(|this| this.tailscale_ips.as_deref())
        .unwrap_or_default();
    let ip = ips
        .iter()
        .find(|ip| !ip.contains(':'))
        .or_else(|| ips.first())
        .cloned();
    TailscaleStatus {
        state: TailscaleState::from_backend_state(&json.backend_state),
        name,
        dns_name,
        ip,
        tailnet: json
            .current_tailnet
            .and_then(|tailnet| non_empty(&tailnet.name)),
    }
}

fn tailscale_binary() -> Option<PathBuf> {
    platform::resolve_binary("tailscale").or_else(|| {
        let app = PathBuf::from(MACOS_APP_CLI);
        (cfg!(target_os = "macos") && app.is_file()).then_some(app)
    })
}

/// The parameter-less lookup, public so the refresh dispatcher can route the
/// background worker back to this module.
#[derive(Clone, Serialize, Deserialize)]
pub struct TailscaleLookup;

impl Source for TailscaleLookup {
    type Value = TailscaleStatus;
    const KIND: &'static str = "tailscale";
    const TTL: Duration = CACHE_TTL;
    const REFRESH_INTERVAL: Duration = CACHE_TTL;

    fn cache_id(&self) -> String {
        "default".to_string()
    }

    fn fetchable(&self) -> bool {
        tailscale_binary().is_some()
    }

    fn fetch(&self) -> Option<TailscaleStatus> {
        let output = Command::new(tailscale_binary()?)
            .args(["status", "--json", "--peers=false"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        Some(parse_status(&output.stdout))
    }
}

impl<S: TailscaleScheme> Module for Tailscale<S> {
    fn default_padding(&self) -> DefaultPadding {
        SegmentPadding::Large.into()
    }

    fn append_segments(&mut self, powerline: &mut Powerline) {
        let Lookup::Ready(status) = Cached::new(TailscaleLookup).load() else {
            return;
        };
        let style = Style::simple(S::tailscale_fg(), S::tailscale_bg());
        let label = join_non_empty([S::tailscale_icon(), status.name.as_deref().unwrap_or("")]);
        let note = self.hover.then(|| status.hover_note());
        let dot = Marker::new(S::tailscale_status_icon(), status.state.fg::<S>())
            .with_note(note.as_deref());
        match (label.is_empty(), dot.glyph.is_empty()) {
            (true, true) => {}
            (false, true) => powerline.add_segment(label, style),
            (true, false) => powerline.add_marked_segment(
                dot.glyph,
                Style::simple(dot.color, S::tailscale_bg()),
                [],
            ),
            (false, false) => powerline.add_marked_segment(&label, style, [dot]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: &str = r#"{
        "Version": "1.104.7",
        "BackendState": "Running",
        "Self": {
            "HostName": "Devbox-Laptop",
            "DNSName": "devbox.example.ts.net.",
            "TailscaleIPs": ["fd7a:115c:a1e0::1", "100.64.0.1"],
            "Online": true
        },
        "CurrentTailnet": { "Name": "example.com", "MagicDNSSuffix": "example.ts.net" },
        "MagicDNSSuffix": "example.ts.net"
    }"#;

    #[test]
    fn a_running_status_reads_the_magic_dns_name_and_ipv4() {
        assert_eq!(
            parse_status(RUNNING.as_bytes()),
            TailscaleStatus {
                state: TailscaleState::Connected,
                name: Some("devbox".into()),
                dns_name: Some("devbox.example.ts.net".into()),
                ip: Some("100.64.0.1".into()),
                tailnet: Some("example.com".into()),
            }
        );
    }

    #[test]
    fn the_hostname_stands_in_without_a_magic_dns_name() {
        let status = parse_status(
            br#"{"BackendState": "Stopped", "Self": {"HostName": "Devbox", "DNSName": ""}, "CurrentTailnet": null}"#,
        );
        assert_eq!(status.state, TailscaleState::Disconnected);
        assert_eq!(status.name.as_deref(), Some("Devbox"));
        assert_eq!(status.dns_name, None);
        assert_eq!(status.ip, None);
        assert_eq!(status.tailnet, None);
    }

    #[test]
    fn backend_states_collapse_to_four() {
        for (backend, state) in [
            ("Running", TailscaleState::Connected),
            ("Starting", TailscaleState::Connecting),
            ("NeedsLogin", TailscaleState::NeedsLogin),
            ("NeedsMachineAuth", TailscaleState::NeedsLogin),
            ("Stopped", TailscaleState::Disconnected),
            ("NoState", TailscaleState::Disconnected),
            ("InUseOtherUser", TailscaleState::Disconnected),
        ] {
            assert_eq!(
                TailscaleState::from_backend_state(backend),
                state,
                "{backend}"
            );
        }
    }

    #[test]
    fn an_unreachable_daemon_reads_as_disconnected() {
        let status = parse_status(
            b"failed to connect to local tailscaled; it doesn't appear to be running\n",
        );
        assert_eq!(status, TailscaleStatus::disconnected());
    }

    #[test]
    fn the_hover_note_describes_the_connection() {
        assert_eq!(
            parse_status(RUNNING.as_bytes()).hover_note(),
            "Connected to example.com as devbox.example.ts.net (100.64.0.1)"
        );
        assert_eq!(TailscaleStatus::disconnected().hover_note(), "Disconnected");
    }
}
