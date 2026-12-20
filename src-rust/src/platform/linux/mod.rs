//! Desktop control on Linux. Hyprland is the supported compositor: its IPC
//! names the focused window and where everything is, Wayland's virtual
//! pointer and keyboard protocols carry input, AT-SPI2 reads controls and
//! `grim` copies pixels. Other desktops get capability flags that say what is
//! missing instead of a platform-specific failure.
mod atspi;
mod capture;
mod hyprland;
mod wayland;

use super::*;
use crate::guard::{private_frame, private_window};
use anyhow::{bail, Context};
use hyprland::{Client, Hyprland, Signal};
use std::{
    io::{BufRead, BufReader},
    net::Shutdown,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        LazyLock, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) use wayland::Protocols;

/// What this session offers, read once.
pub(crate) struct Host {
    pub compositor: &'static str,
    pub protocols: Protocols,
    pub grim: bool,
    hyprland: Option<Hyprland>,
}

static HOST: LazyLock<Host> = LazyLock::new(|| {
    let hyprland = Hyprland::detect();
    let compositor = if hyprland.is_some() {
        "hyprland"
    } else if std::env::var_os("SWAYSOCK").is_some() {
        "sway"
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        "wayland"
    } else if std::env::var_os("DISPLAY").is_some() {
        "x11"
    } else {
        "none"
    };
    let protocols = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        wayland::probe().unwrap_or_default()
    } else {
        Protocols::default()
    };
    Host {
        compositor,
        protocols,
        grim: capture::available(),
        hyprland,
    }
});

pub(crate) fn host() -> &'static Host {
    &HOST
}

impl Host {
    pub fn stop_monitor(&self) -> bool {
        self.hyprland.as_ref().is_some_and(Hyprland::lua)
    }
    pub fn desktop_control(&self) -> bool {
        self.hyprland.is_some()
            && self.protocols.virtual_pointer
            && self.protocols.virtual_keyboard
            && self.stop_monitor()
    }
    pub fn screen_capture(&self) -> bool {
        self.hyprland.is_some() && self.protocols.screencopy && self.grim
    }
    /// The first thing to fix, for setup and `doctor`.
    pub fn issue(&self) -> Option<&'static str> {
        if self.hyprland.is_none() {
            return Some(match self.compositor {
                "x11" => {
                    "Desktop control on Linux needs a Hyprland session. X11 is not supported yet."
                }
                "none" => "No desktop session found.",
                _ => {
                    "Desktop control on Linux needs Hyprland. This compositor is not supported yet."
                }
            });
        }
        if !self.protocols.virtual_pointer || !self.protocols.virtual_keyboard {
            return Some("This Hyprland build does not accept virtual input. Update Hyprland.");
        }
        if !self.stop_monitor() {
            return Some(
                "Stop-key monitoring requires Hyprland 0.55 or later with Lua support. Desktop control stays disabled.",
            );
        }
        if !self.grim {
            return Some("Install grim to let Hover see window pixels.");
        }
        None
    }
    pub fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "compositor": self.compositor,
            "protocols": self.protocols,
            "grim": self.grim,
            "accessibility_enabled": atspi::enabled().ok(),
            "escape_stop": self.stop_monitor(),
            "issue": self.issue(),
        })
    }
}

fn hypr() -> Result<&'static Hyprland> {
    HOST.hyprland.as_ref().context(UNSUPPORTED)
}

const UNSUPPORTED: &str =
    "Desktop control on Linux needs Hyprland. Chat, research, Studio, memory and voice still work.";

static LOCK: OnceLock<Arc<Interlock>> = OnceLock::new();
static RUNNING: AtomicBool = AtomicBool::new(false);
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
/// Counts Hover's in-flight synthetic keys so each synthetic stroke accounts
/// for exactly one compositor key event instead of opening a blind time window
/// that could swallow a physical takeover during typing.
struct TakeoverTracker {
    pending_keys: AtomicUsize,
    pending_escapes: AtomicUsize,
    in_flight_idle: AtomicUsize,
}

impl TakeoverTracker {
    const fn new() -> Self {
        Self {
            pending_keys: AtomicUsize::new(0),
            pending_escapes: AtomicUsize::new(0),
            in_flight_idle: AtomicUsize::new(0),
        }
    }
    fn reset(&self) {
        self.pending_keys.store(0, Ordering::SeqCst);
        self.pending_escapes.store(0, Ordering::SeqCst);
        self.in_flight_idle.store(0, Ordering::SeqCst);
    }
    fn expect_synthetic_key(&self, is_escape: bool) {
        if is_escape {
            self.pending_escapes.fetch_add(1, Ordering::SeqCst);
        } else {
            self.pending_keys.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn cancel_synthetic_key(&self, is_escape: bool) {
        let counter = if is_escape {
            &self.pending_escapes
        } else {
            &self.pending_keys
        };
        let _ = counter.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }
    fn idle_guard(&self) -> IdleGuard<'_> {
        self.in_flight_idle.fetch_add(1, Ordering::SeqCst);
        IdleGuard(self)
    }
    /// Returns `true` if the signal was an unmatched physical takeover event.
    fn on_key_signal(&self, is_escape: bool, lock: &Interlock) -> bool {
        let counter = if is_escape {
            &self.pending_escapes
        } else {
            &self.pending_keys
        };
        if counter
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return false;
        }
        lock.event(is_escape);
        true
    }
    /// `ext-idle-notify` is a coarse burst signal that cannot count individual
    /// keys; ignore it only while Hover is actively injecting input, and rely
    /// on the exact per-key and cursor-position monitors during injection.
    fn on_idle_activity(&self, lock: &Interlock) -> bool {
        if self.in_flight_idle.load(Ordering::SeqCst) > 0 {
            return false;
        }
        lock.event(false);
        true
    }
}

struct IdleGuard<'a>(&'a TakeoverTracker);
impl Drop for IdleGuard<'_> {
    fn drop(&mut self) {
        self.0.in_flight_idle.fetch_sub(1, Ordering::SeqCst);
    }
}

static TRACKER: TakeoverTracker = TakeoverTracker::new();
/// Where Hover last put the pointer, so a poll can tell it from the user's.
static EXPECTED: Mutex<Option<(f64, f64)>> = Mutex::new(None);
static INPUT: Mutex<Option<wayland::Input>> = Mutex::new(None);
static ATSPI: Mutex<Option<Arc<atspi::Atspi>>> = Mutex::new(None);
/// Text fields from the last scan, to confirm where typing lands.
static FIELDS: Mutex<Vec<atspi::Field>> = Mutex::new(Vec::new());

fn now_ms() -> u64 {
    EPOCH.elapsed().as_millis() as u64
}
fn takeover(esc: bool) {
    if let Some(lock) = LOCK.get() {
        lock.event(esc);
    }
}
fn fail_stop_monitor(running: &AtomicBool, lock: Option<&Interlock>) {
    running.store(false, Ordering::Release);
    if let Some(lock) = lock {
        lock.stop();
    }
}
/// Maintains the stop-key listener while a task is active. Returns `false` if
/// the listener failed or became unavailable, in which case control is
/// immediately disabled and any active task is stopped.
#[allow(clippy::too_many_arguments)]
fn maintain_stop_listener(
    recent: bool,
    tick: u32,
    watching: &mut bool,
    running: &AtomicBool,
    lock: Option<&Interlock>,
    watch: impl Fn() -> Result<bool>,
    refresh: impl Fn() -> Result<()>,
    unwatch: impl Fn(),
) -> bool {
    if recent {
        if !*watching {
            match watch() {
                Ok(true) => *watching = true,
                _ => {
                    fail_stop_monitor(running, lock);
                    return false;
                }
            }
        } else if tick.is_multiple_of(20) && refresh().is_err() {
            match watch() {
                Ok(true) => *watching = true,
                _ => {
                    *watching = false;
                    fail_stop_monitor(running, lock);
                    return false;
                }
            }
        }
    } else if *watching {
        unwatch();
        *watching = false;
    }
    true
}
fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= 1.5 && (a.1 - b.1).abs() <= 1.5
}

fn accessibility() -> Option<Arc<atspi::Atspi>> {
    static LAST_TRY: AtomicU64 = AtomicU64::new(0);
    let mut slot = ATSPI.lock().ok()?;
    if slot.is_none() {
        let now = now_ms() + 1;
        let last = LAST_TRY.load(Ordering::SeqCst);
        if last != 0 && now - last < 5_000 {
            return None;
        }
        LAST_TRY.store(now, Ordering::SeqCst);
        *slot = atspi::Atspi::connect().ok().map(Arc::new);
    }
    slot.clone()
}

fn snapshot(h: &Hyprland) -> Result<(Vec<Client>, Vec<hyprland::Monitor>)> {
    Ok((h.clients()?, h.monitors()?))
}

fn foreground() -> Result<(Client, Vec<Client>, Vec<hyprland::Monitor>)> {
    let h = hypr()?;
    let (clients, monitors) = snapshot(h)?;
    let front = hyprland::foreground(&clients, &monitors, std::process::id())
        .context("Choose an application window")?;
    Ok((front, clients, monitors))
}

/// Whether the window is the one keyboard input goes to right now.
fn active_is(w: &WindowInfo) -> bool {
    hypr()
        .ok()
        .and_then(|h| h.active().ok().flatten())
        .is_some_and(|c| c.id() == w.id && c.pid.max(0) as u32 == w.pid)
}

fn clear(target: &Client, area: Rect, h: &Hyprland) -> Result<()> {
    let (clients, monitors) = snapshot(h)?;
    let target = clients
        .iter()
        .find(|c| c.address == target.address)
        .context("Target unavailable")?;
    ensure!(target.shown(&monitors), "Target unavailable");
    ensure!(
        !hyprland::covered(target, area, &clients, &monitors, &h.layers()?),
        "Move covering windows away before screen capture"
    );
    Ok(())
}

fn spawn_detached(mut command: Command) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let mut child = command
        .env_remove("NO_AT_BRIDGE")
        .env("ACCESSIBILITY_ENABLED", "1")
        .env("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn valid_http_url(url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(url).context("Invalid URL")?;
    ensure!(
        matches!(parsed.scheme(), "http" | "https")
            && !url.starts_with('-')
            && !url.chars().any(|c| c.is_control() || c.is_whitespace()),
        "Use an http or https URL"
    );
    Ok(())
}

/// Executables to try for a browser the user named.
pub(super) fn browser_commands(name: &str) -> Result<&'static [&'static str]> {
    Ok(match name.trim().to_ascii_lowercase().as_str() {
        "google chrome" | "chrome" | "google-chrome" => &["google-chrome-stable", "google-chrome"],
        "chromium" => &["chromium", "chromium-browser"],
        "firefox" => &["firefox"],
        "brave browser" | "brave" => &["brave", "brave-browser"],
        "microsoft edge" | "edge" | "msedge" => &["microsoft-edge-stable", "microsoft-edge"],
        "vivaldi" => &["vivaldi-stable", "vivaldi"],
        "zen" => &["zen-browser", "zen"],
        "opera" => &["opera"],
        "safari" | "arc" | "orion" => {
            bail!("That browser is unavailable on Linux. Choose an installed browser.")
        }
        _ => bail!("Choose an installed browser by name"),
    })
}

/// Only plain application names reach a launcher, never a path or flags.
pub(super) fn app_query(app: &str) -> Result<String> {
    let name = app.trim();
    ensure!(
        !name.is_empty()
            && name.len() <= 80
            && !name.starts_with('-')
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')),
        "Choose an installed application by name"
    );
    Ok(name.to_owned())
}

/// The desktop entry whose name or id matches, from the XDG data dirs.
fn desktop_entry(app: &str) -> Option<String> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")));
    let shared =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let dirs = home.into_iter().chain(
        shared
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
    );
    let wanted = app.to_lowercase();
    let mut by_id = None;
    for dir in dirs.map(|d| d.join("applications")) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".desktop"))
            else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if !matches_entry(&text, id, &wanted) {
                continue;
            }
            if entry_name(&text).is_some_and(|n| n.to_lowercase() == wanted) {
                return Some(id.to_owned());
            }
            by_id.get_or_insert_with(|| id.to_owned());
        }
    }
    by_id
}

fn entry_name(text: &str) -> Option<&str> {
    text.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .take_while(|l| !l.starts_with('[') || l.trim() == "[Desktop Entry]")
        .find_map(|l| l.strip_prefix("Name="))
        .map(str::trim)
}

pub(super) fn matches_entry(text: &str, id: &str, wanted: &str) -> bool {
    let section: Vec<&str> = text
        .lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .collect();
    let field = |key: &str| {
        section
            .iter()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
    };
    if field("Type=") != Some("Application")
        || field("NoDisplay=") == Some("true")
        || field("Hidden=") == Some("true")
    {
        return false;
    }
    let id = id.to_lowercase();
    field("Name=").is_some_and(|n| n.to_lowercase() == wanted)
        || id == wanted
        || id.rsplit('.').next() == Some(wanted)
}

/// The keysym and modifiers for each named shortcut.
pub(super) fn shortcut(name: &str) -> Option<(&'static str, u32)> {
    use wayland::{ALT, CTRL};
    Some(match name {
        "copy" => ("c", CTRL),
        "paste" => ("v", CTRL),
        "select_all" => ("a", CTRL),
        "save" => ("s", CTRL),
        "undo" => ("z", CTRL),
        "find" => ("f", CTRL),
        "address_bar" => ("l", CTRL),
        "new_tab" => ("t", CTRL),
        "close_tab" => ("w", CTRL),
        "reload" => ("r", CTRL),
        "back" => ("Left", ALT),
        "forward" => ("Right", ALT),
        "tab" => ("Tab", 0),
        "escape" => ("Escape", 0),
        "enter" => ("Return", 0),
        "backspace" => ("BackSpace", 0),
        "space" => ("space", 0),
        "up" => ("Up", 0),
        "down" => ("Down", 0),
        "left" => ("Left", 0),
        "right" => ("Right", 0),
        _ => return None,
    })
}

pub(crate) fn open_browser(url: &str) -> Result<()> {
    super::unsupported::open_browser(url)
}

/// Runs `body` with the shared virtual input devices, reconnecting once.
fn with_input<T>(body: impl FnOnce(&mut wayland::Input) -> Result<T>) -> Result<T> {
    let mut slot = INPUT
        .lock()
        .map_err(|_| anyhow::anyhow!("Input unavailable"))?;
    if slot.is_none() {
        let keyboard = hypr()?.keyboard();
        *slot = Some(wayland::Input::connect((
            &keyboard.layout,
            &keyboard.variant,
        ))?);
    }
    let input = slot.as_mut().context("Input unavailable")?;
    let result = body(input);
    let restored = input.restore();
    if (result.is_err() || restored.is_err()) && input.sync().is_err() {
        *slot = None;
    }
    result
}

fn listen(h: &'static Hyprland) -> Result<()> {
    // Never open or keep the event socket active if stop-key monitoring is
    // unavailable. Verify watch_keys() succeeds before marking RUNNING true.
    ensure!(
        h.watch_keys().unwrap_or(false),
        "Stop-key listener is unavailable"
    );
    let events = h.events()?;
    let events_shutdown = events.try_clone()?;
    TRACKER.reset();
    RUNNING.store(true, Ordering::Release);
    let refresher = thread::spawn(move || {
        let mut last = h.cursor().ok();
        let mut tick = 0u32;
        // Start with the key subscription active so it is verified before any
        // task runs, then keep it active while a task runs (plus a 3s grace
        // period so a double Escape always completes).
        let mut watching = true;
        let mut last_busy = Instant::now();
        while RUNNING.load(Ordering::Acquire) {
            let busy = LOCK.get().is_some_and(|l| l.state() != "idle");
            if busy {
                last_busy = Instant::now();
            }
            // A first Escape can end the task; keep listening long enough for
            // the second one to count as an emergency stop.
            let recent = last_busy.elapsed() < Duration::from_secs(3);
            if !maintain_stop_listener(
                recent,
                tick,
                &mut watching,
                &RUNNING,
                LOCK.get().map(Arc::as_ref),
                || h.watch_keys(),
                || h.refresh_keys(),
                || h.unwatch_keys(),
            ) {
                let _ = events_shutdown.shutdown(Shutdown::Both);
                break;
            }
            // Poll fast during a task; when idle, still notice a new task
            // within one fast tick.
            for _ in 0..if recent { 1 } else { 8 } {
                thread::sleep(Duration::from_millis(25));
                if !recent && LOCK.get().is_some_and(|l| l.state() != "idle") {
                    break;
                }
            }
            tick = tick.wrapping_add(1);
            let Ok(now) = h.cursor() else { continue };
            // Hover records every pointer move before making it, so this needs
            // no quiet period and still sees the mouse while Hover types.
            if last.is_some_and(|l| !near(l, now)) {
                let ours = EXPECTED
                    .lock()
                    .ok()
                    .and_then(|e| *e)
                    .is_some_and(|e| near(e, now));
                if !ours {
                    takeover(false);
                }
            }
            last = Some(now);
        }
    });
    static IDLE_WATCH: AtomicBool = AtomicBool::new(false);
    if HOST.protocols.input_idle && !IDLE_WATCH.swap(true, Ordering::SeqCst) {
        thread::spawn(|| {
            let _ = wayland::watch_idle(
                || {
                    if let Some(lock) = LOCK.get() {
                        TRACKER.on_idle_activity(lock);
                    }
                },
                || {},
            );
            IDLE_WATCH.store(false, Ordering::SeqCst);
        });
    }
    for line in BufReader::new(events).lines() {
        let Ok(line) = line else { break };
        if let Some(lock) = LOCK.get() {
            match hyprland::signal(&line) {
                Signal::Escape => {
                    TRACKER.on_key_signal(true, lock);
                }
                Signal::Key => {
                    TRACKER.on_key_signal(false, lock);
                }
                Signal::Other => {}
            }
        }
    }
    RUNNING.store(false, Ordering::Release);
    let _ = refresher.join();
    h.unwatch_keys();
    TRACKER.reset();
    if let Some(lock) = LOCK.get() {
        lock.stop();
    }
    Ok(())
}

pub struct Native;

impl Native {
    fn frame_of(&self, front: &Client, pixels: bool) -> Result<Frame> {
        let win = front.info();
        ensure!(
            !private_window(&win),
            "Incognito or private window excluded"
        );
        let started = Instant::now();
        let mut f = Frame {
            window: win.clone(),
            source: "Screen".into(),
            ..Default::default()
        };
        let mut fields = Vec::new();
        match accessibility().and_then(|a| a.scan(&win).ok()) {
            Some(scan) if !scan.partial => {
                f.source = "AT-SPI".into();
                f.targets = scan.targets;
                f.spans = scan.spans;
                f.field_values = scan.field_values;
                f.document = scan.document;
                f.restricted = scan.restricted;
                fields = scan.fields;
            }
            Some(_) => {
                // An incomplete AT-SPI walk cannot prove no password field is
                // present; fail closed and withhold both input and pixels.
                f.source = "AT-SPI (partial, restricted)".into();
                f.restricted = true;
            }
            None => {
                // Without a conclusive AT-SPI scan, sensitive-field detection
                // is inconclusive; fail closed and withhold both input and pixels.
                f.source = "Screen (AT-SPI unavailable, restricted)".into();
                f.restricted = true;
            }
        }
        f.clocks.ax_scan = elapsed(started);
        ensure!(!private_frame(&f), "Incognito or private window excluded");
        let weak = needs_ocr(&f);
        if !f.restricted && (pixels || weak) && HOST.screen_capture() {
            let start = Instant::now();
            match clear(front, win.bounds, hypr()?).and_then(|_| capture::grab(win.bounds)) {
                Ok(picture) => {
                    let encoded = capture::jpeg(&picture)?;
                    if weak {
                        f.observe_visual(&encoded);
                    }
                    if pixels {
                        f.jpeg = encoded;
                    }
                }
                Err(e) if f.targets.is_empty() => return Err(e),
                Err(_) => f.source.push_str(" (pixels withheld)"),
            }
            f.clocks.capture = elapsed(start);
        }
        if let Ok(mut slot) = FIELDS.lock() {
            *slot = fields;
        }
        Ok(f)
    }
    /// The pointer is still where Hover put it, right before a press, so a
    /// mouse the user just moved does not take the click elsewhere.
    fn still(&self, x: f64, y: f64) -> Result<()> {
        ensure!(
            near(hypr()?.cursor()?, (x, y)),
            "Stopped, paused or focus changed"
        );
        Ok(())
    }
    /// Points at a spot and confirms the compositor put the cursor there.
    fn point(&self, input: &mut wayland::Input, x: f64, y: f64) -> Result<()> {
        let h = hypr()?;
        let layout = hyprland::layout(&h.monitors()?).context("No display")?;
        if let Ok(mut e) = EXPECTED.lock() {
            *e = Some((x, y));
        }
        let _idle = TRACKER.idle_guard();
        input.move_to(x, y, layout)?;
        input.sync()?;
        if !near(h.cursor()?, (x, y)) {
            h.move_cursor(x, y)?;
        }
        ensure!(
            near(h.cursor()?, (x, y)),
            "The pointer could not reach the target"
        );
        Ok(())
    }
}

impl DesktopDriver for Native {
    fn permissions(&self) -> Permissions {
        let usable = HOST.desktop_control();
        Permissions {
            capture: HOST.screen_capture(),
            accessibility: usable && accessibility().is_some(),
            monitor: usable && RUNNING.load(Ordering::Acquire),
            monitor_allowed: usable,
            microphone: false,
        }
    }
    fn require_control(&self) -> Result<()> {
        ensure!(
            HOST.desktop_control(),
            "{}",
            HOST.issue().unwrap_or(UNSUPPORTED)
        );
        ensure!(
            self.drive_ready(),
            "{}",
            self.permissions().control_issue_on(&self.supports())
        );
        Ok(())
    }
    fn permissions_page(&self, kind: &str) -> Result<()> {
        match kind {
            "accessibility" => {
                atspi::enable()
                    .context("The accessibility bus is unavailable. Install at-spi2-core.")?;
                if let Ok(mut slot) = ATSPI.lock() {
                    *slot = None;
                }
                Ok(())
            }
            "capture" if !HOST.grim => bail!("Install grim to let Hover see window pixels."),
            "capture" | "monitor" => Ok(()),
            "microphone" => bail!("Choose a microphone in your desktop's sound settings."),
            _ => bail!("Unknown permission"),
        }
    }
    fn monitor(&self, lock: Arc<Interlock>) -> Result<()> {
        static STARTING: Mutex<()> = Mutex::new(());
        let _guard = STARTING
            .lock()
            .map_err(|_| anyhow::anyhow!("Monitor unavailable"))?;
        if let Some(existing) = LOCK.get() {
            ensure!(Arc::ptr_eq(&lock, existing), "Monitor already attached");
            if RUNNING.load(Ordering::Acquire) {
                return Ok(());
            }
        } else {
            let _ = LOCK.set(lock);
        }
        let h = hypr()?;
        ensure!(
            HOST.desktop_control(),
            "{}",
            HOST.issue().unwrap_or(UNSUPPORTED)
        );
        with_input(|_| Ok(()))?;
        let _ = h.float_hover_windows();
        thread::spawn(move || {
            let _ = listen(h);
        });
        for _ in 0..150 {
            if RUNNING.load(Ordering::Acquire) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(4))
        }
        bail!("Hyprland's event socket is unavailable")
    }
    fn observe(&self, pixels: bool) -> Result<Frame> {
        let (front, _, _) = foreground()?;
        let mut f = self.frame_of(&front, pixels)?;
        let (again, _, _) = foreground()?;
        ensure!(
            same_window(&again.info(), &f.window),
            "Window changed during scan"
        );
        grid(&mut f);
        annotate(&mut f);
        f.index()?;
        Ok(f)
    }
    fn focus(&self, w: &WindowInfo) -> Result<()> {
        let (front, _, _) = foreground()?;
        ensure!(same_window(&front.info(), w), "Window changed");
        if !active_is(w) {
            hypr()?.focus(w.id)?;
            thread::sleep(Duration::from_millis(30));
            ensure!(active_is(w), "Return to the selected window");
        }
        Ok(())
    }
    fn open_url(&self, url: &str) -> Result<()> {
        valid_http_url(url)?;
        let opener = on_path("xdg-open").context(
            "Could not open your default browser. Install xdg-utils or open the address yourself.",
        )?;
        let mut command = Command::new(opener);
        command.arg(url);
        spawn_detached(command)
    }
    fn open_url_in(&self, url: &str, browser: Option<&str>) -> Result<()> {
        valid_http_url(url)?;
        let Some(browser) = browser else {
            return self.open_url(url);
        };
        let exe = browser_commands(browser)?
            .iter()
            .find_map(|name| on_path(name))
            .context("That browser is not installed")?;
        let mut command = Command::new(exe);
        command.arg(url);
        spawn_detached(command)
    }
    fn launch_info_auto(&self) -> Result<LaunchInfo> {
        self.launch_info_for(None)
    }
    fn launch_info(&self, expected_browser: Option<u32>) -> Result<LaunchInfo> {
        self.launch_info_for(Some(expected_browser))
    }
    fn open_app(&self, app: &str) -> Result<()> {
        let name = app_query(app)?;
        // Only applications with a desktop entry. A bare program on PATH
        // could be `poweroff`, which acts the moment it starts.
        let id = desktop_entry(&name).context("That application is not installed")?;
        let launcher = on_path("gtk-launch")
            .context("Opening applications on Linux needs gtk-launch from GTK 3")?;
        let mut command = Command::new(launcher);
        command.arg(id);
        spawn_detached(command)
    }
    fn dispatch(&self, w: &WindowInfo, a: &Action, l: &Interlock, t: u64) -> Result<()> {
        match &a.gesture {
            Gesture::OpenUrl { url } => {
                ensure!(l.live(t), "Input stopped");
                return self.open_url(url);
            }
            Gesture::OpenApp { app } => {
                ensure!(l.live(t), "Input stopped");
                return self.open_app(app);
            }
            _ => {}
        }
        let h = hypr()?;
        let check = || -> Result<()> {
            ensure!(
                l.live(t) && RUNNING.load(Ordering::Acquire) && active_is(w),
                "Stopped, paused or focus changed"
            );
            Ok(())
        };
        let hit = |r: Rect| -> Result<()> {
            let (x, y) = r.center();
            ensure!(
                w.bounds.contains((x, y)),
                "Control outside the active window"
            );
            let (clients, monitors) = snapshot(h)?;
            let target = clients
                .iter()
                .find(|c| c.id() == w.id && c.pid.max(0) as u32 == w.pid)
                .context("Target unavailable")?;
            let spot = Rect {
                x: x - 1.,
                y: y - 1.,
                w: 2.,
                h: 2.,
            };
            ensure!(
                target.shown(&monitors)
                    && !hyprland::covered(target, spot, &clients, &monitors, &h.layers()?),
                "Target covered"
            );
            Ok(())
        };
        check()?;
        hit(a.target.rect)?;
        let (x, y) = a.target.rect.center();
        with_input(|input| {
            let click = |input: &mut wayland::Input| -> Result<()> {
                check()?;
                self.point(input, x, y)?;
                check()?;
                self.still(x, y)?;
                let _idle = TRACKER.idle_guard();
                input.button(true)?;
                input.button(false)
            };
            let key = |input: &mut wayland::Input, sym: &str, mods: u32| -> Result<()> {
                input.prepare(&[sym.to_owned()])?;
                let is_escape = sym == "Escape";
                let _idle = TRACKER.idle_guard();
                TRACKER.expect_synthetic_key(is_escape);
                let result = input.stroke(sym, mods);
                if result.is_err() {
                    TRACKER.cancel_synthetic_key(is_escape);
                }
                result
            };
            match &a.gesture {
                Gesture::Click => click(input)?,
                Gesture::Double => {
                    click(input)?;
                    thread::sleep(Duration::from_millis(36));
                    click(input)?;
                }
                Gesture::Enter => key(input, "Return", 0)?,
                Gesture::Scroll { lines } => {
                    self.point(input, x, y)?;
                    check()?;
                    self.still(x, y)?;
                    let _idle = TRACKER.idle_guard();
                    input.scroll(*lines)?;
                }
                Gesture::Type { text, submit } => {
                    let field = FIELDS
                        .lock()
                        .ok()
                        .and_then(|f| f.iter().find(|f| f.rect.contains((x, y))).cloned())
                        .context("Typing destination unavailable")?;
                    let reader = accessibility().context("Typing destination unavailable")?;
                    let validate = || -> Result<()> {
                        ensure!(
                            reader.typing_into(&field.node),
                            "Typing destination changed"
                        );
                        Ok(())
                    };
                    click(input)?;
                    thread::sleep(Duration::from_millis(45));
                    check()?;
                    validate()?;
                    let syms = text
                        .chars()
                        .map(wayland::char_sym)
                        .collect::<Result<Vec<_>>>()?;
                    for (i, sym) in syms.iter().enumerate() {
                        check()?;
                        if i > 0 && i % 16 == 0 {
                            validate()?;
                        }
                        if !input.has(sym) {
                            input.prepare(&syms[i..])?;
                        }
                        let is_escape = sym == "Escape";
                        let _idle = TRACKER.idle_guard();
                        TRACKER.expect_synthetic_key(is_escape);
                        if let Err(e) = input.stroke(sym, 0) {
                            TRACKER.cancel_synthetic_key(is_escape);
                            return Err(e);
                        }
                    }
                    if *submit {
                        thread::sleep(Duration::from_millis(35));
                        check()?;
                        validate()?;
                        key(input, "Return", 0)?;
                    }
                }
                Gesture::Drag { to } => {
                    hit(*to)?;
                    let (tx, ty) = to.center();
                    self.point(input, x, y)?;
                    check()?;
                    self.still(x, y)?;
                    let _idle = TRACKER.idle_guard();
                    input.button(true)?;
                    let mut error = None;
                    for i in 1..=12 {
                        let u = i as f64 / 12.;
                        if let Err(e) = check()
                            .and_then(|_| self.point(input, x + (tx - x) * u, y + (ty - y) * u))
                        {
                            error = Some(e);
                            break;
                        }
                        thread::sleep(Duration::from_millis(6));
                    }
                    input.button(false)?;
                    if let Some(e) = error {
                        return Err(e);
                    }
                }
                Gesture::Shortcut { key: name } => {
                    let (sym, mods) = shortcut(name).context("Unknown shortcut")?;
                    check()?;
                    key(input, sym, mods)?;
                }
                Gesture::OpenUrl { .. } | Gesture::OpenApp { .. } => {}
            }
            Ok(())
        })
    }
}

impl Native {
    /// `None` reads the front browser's page; `Some(pid)` only that browser's.
    fn launch_info_for(&self, expected: Option<Option<u32>>) -> Result<LaunchInfo> {
        let Some(front) = hypr()?.active()? else {
            return Ok(LaunchInfo::default());
        };
        let win = front.info();
        if win.pid == std::process::id() {
            return Ok(LaunchInfo::default());
        }
        let browser = crate::navigation::is_browser(&win.app);
        let read = browser && expected.is_none_or(|pid| pid == Some(win.pid));
        let document = if read && !private_window(&win) {
            accessibility()
                .and_then(|a| a.document_url(&win))
                .unwrap_or_default()
        } else {
            String::new()
        };
        Ok(LaunchInfo {
            title: if read {
                win.title.clone()
            } else {
                String::new()
            },
            app: win.app,
            pid: win.pid,
            document,
            window: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_shortcuts_match_the_other_platforms() {
        assert_eq!(shortcut("copy"), Some(("c", wayland::CTRL)));
        assert_eq!(shortcut("back"), Some(("Left", wayland::ALT)));
        assert_eq!(shortcut("enter"), Some(("Return", 0)));
        assert_eq!(shortcut("rm -rf"), None);
        for name in [
            "copy",
            "paste",
            "select_all",
            "save",
            "undo",
            "find",
            "address_bar",
            "new_tab",
            "close_tab",
            "reload",
            "back",
            "forward",
            "tab",
            "escape",
            "enter",
            "backspace",
            "space",
            "up",
            "down",
            "left",
            "right",
        ] {
            assert!(shortcut(name).is_some(), "{name}");
        }
    }

    #[test]
    fn only_plain_names_and_web_addresses_are_launched() {
        assert_eq!(app_query(" Files ").unwrap(), "Files");
        assert!(app_query("org.gnome.Nautilus").is_ok());
        for bad in ["", "-rf", "../bin/sh", "a;b", "$(id)", "x\ny"] {
            assert!(app_query(bad).is_err(), "{bad:?}");
        }
        assert!(valid_http_url("https://example.com/a?b=c").is_ok());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "-https://x",
            "https://a b",
        ] {
            assert!(valid_http_url(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            browser_commands("Google Chrome").unwrap()[0],
            "google-chrome-stable"
        );
        assert!(browser_commands("Safari").is_err());
        assert!(browser_commands("bash").is_err());
    }

    #[test]
    fn desktop_entries_match_by_name_or_id_and_skip_hidden_ones() {
        let files = "[Desktop Entry]\nType=Application\nName=Files\nExec=nautilus --new-window %U\n[Desktop Action new]\nName=New\n";
        assert!(matches_entry(files, "org.gnome.Nautilus", "files"));
        assert!(matches_entry(files, "org.gnome.Nautilus", "nautilus"));
        assert!(!matches_entry(files, "org.gnome.Nautilus", "new"));
        assert_eq!(entry_name(files), Some("Files"));
        let hidden = "[Desktop Entry]\nType=Application\nName=Files\nNoDisplay=true\n";
        assert!(!matches_entry(hidden, "files", "files"));
        let link = "[Desktop Entry]\nType=Link\nName=Files\n";
        assert!(!matches_entry(link, "files", "files"));
    }

    #[test]
    fn physical_takeover_during_typing_is_not_swallowed() {
        let lock = Interlock::default();
        let tracker = TakeoverTracker::new();
        let ticket = lock.begin().unwrap();

        // Hover sends one synthetic keystroke: the matching compositor event is
        // accounted for 1-for-1 without opening a blind time window.
        tracker.expect_synthetic_key(false);
        assert!(
            !tracker.on_key_signal(false, &lock),
            "Hover's own synthetic keystroke paused the task"
        );
        assert!(lock.live(ticket));

        // A physical key pressed immediately during typing (concurrently with a
        // synthetic keystroke) produces an extra compositor key event that must
        // NOT be swallowed and must immediately pause the task.
        tracker.expect_synthetic_key(false);
        assert!(!tracker.on_key_signal(false, &lock));
        assert!(
            tracker.on_key_signal(false, &lock),
            "physical key during typing was swallowed"
        );
        assert!(
            !lock.live(ticket),
            "physical key during typing must pause the task"
        );
        lock.stop();

        // A physical double Escape during synthetic typing immediately stops.
        let ticket = lock.begin().unwrap();
        let before = lock.emergencies();
        tracker.expect_synthetic_key(false);
        assert!(tracker.on_key_signal(true, &lock));
        assert!(tracker.on_key_signal(true, &lock));
        assert_eq!(
            lock.emergencies(),
            before + 1,
            "physical double Escape during typing must stop"
        );
        assert!(!lock.live(ticket));

        // Only Hover's own synthetic Escape is accounted for (1-for-1).
        let ticket = lock.begin().unwrap();
        tracker.expect_synthetic_key(true);
        assert!(!tracker.on_key_signal(true, &lock));
        assert!(lock.live(ticket), "Hover's own Escape stopped the task");
        lock.stop();
    }

    #[test]
    fn listener_failure_mid_task_aborts_and_disables_control() {
        let lock = Interlock::default();
        let running = AtomicBool::new(true);
        let mut watching = true;
        let ticket = lock.begin().unwrap();
        assert!(lock.live(ticket));

        // Healthy refresh keeps the task live and control enabled.
        let ok = maintain_stop_listener(
            true,
            20,
            &mut watching,
            &running,
            Some(&lock),
            || Ok(true),
            || Ok(()),
            || {},
        );
        assert!(ok);
        assert!(running.load(Ordering::Acquire));
        assert!(lock.live(ticket));

        // Stop-key listener fails mid-task (both refresh and re-watch fail):
        // must immediately abort the active task and disable control.
        let ok = maintain_stop_listener(
            true,
            40,
            &mut watching,
            &running,
            Some(&lock),
            || Ok(false),
            || bail!("compositor key watch dropped"),
            || {},
        );
        assert!(!ok, "mid-task listener failure must return false");
        assert!(
            !running.load(Ordering::Acquire),
            "control must be marked unavailable on listener failure"
        );
        assert!(
            !lock.live(ticket),
            "active task must be aborted immediately on listener failure"
        );
        assert_eq!(lock.state(), "idle");
    }

    #[test]
    fn overlapping_floating_windows_withhold_input_and_pixels() {
        let monitor = hyprland::Monitor {
            id: 0,
            name: "DP-1".into(),
            x: 0.,
            y: 0.,
            width: 1920.,
            height: 1080.,
            scale: 1.,
            transform: 0,
            disabled: false,
            active_workspace: hyprland::Workspace {
                id: 1,
                name: "1".into(),
            },
            special_workspace: hyprland::Workspace::default(),
        };
        let target_float = Client {
            address: "0x1001".into(),
            mapped: true,
            hidden: false,
            visible: Some(true),
            at: [100., 100.],
            size: [600., 400.],
            workspace: hyprland::Workspace {
                id: 1,
                name: "1".into(),
            },
            floating: true,
            pinned: false,
            fullscreen: 0,
            monitor: 0,
            class: "fixture".into(),
            title: "Float A".into(),
            pid: 100,
            focus_history_id: 0,
            ..Default::default()
        };
        let other_float = Client {
            address: "0x1002".into(),
            at: [350., 200.],
            size: [400., 300.],
            title: "Float B".into(),
            pid: 101,
            focus_history_id: 1,
            ..target_float.clone()
        };
        let clients = [target_float.clone(), other_float];
        let monitors = [monitor];

        // Pixel capture checks target_float.rect(): uncertain stacking order
        // between two overlapping floating windows must withhold pixels.
        assert!(
            hyprland::covered(&target_float, target_float.rect(), &clients, &monitors, &[]),
            "overlapping floating window must withhold pixel capture"
        );

        // Input dispatch checks the click spot inside the overlap: must refuse
        // input when stacking order is uncertain.
        let overlap_spot = Rect {
            x: 450.,
            y: 250.,
            w: 2.,
            h: 2.,
        };
        assert!(
            hyprland::covered(&target_float, overlap_spot, &clients, &monitors, &[]),
            "overlapping floating window must withhold input"
        );
    }
}
