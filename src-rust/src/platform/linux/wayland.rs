//! Synthetic input and input-idle signals over Wayland protocols. A virtual
//! pointer and keyboard need no device permissions, and the keyboard carries
//! its own keymap, so typed text does not depend on the user's layout.
//!
//! Toolkits match shortcuts such as Enter or Ctrl+A by key position in the
//! keymap they started with, not by the symbol a virtual keyboard sends. So
//! named keys and shortcut letters go where the user's own keymap has them,
//! and only typed characters use spare positions.
use crate::model::Rect;
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    os::fd::AsFd,
    sync::Mutex,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_keyboard::{self, KeymapFormat, WlKeyboard},
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry,
        wl_seat::WlSeat,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

/// The Wayland protocols desktop control can use on this compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Protocols {
    pub virtual_pointer: bool,
    pub virtual_keyboard: bool,
    /// `ext-idle-notify` version 2, which reports input even while a video
    /// or a presentation inhibits idle.
    pub input_idle: bool,
    pub screencopy: bool,
}

pub(super) fn protocols(globals: &[(String, u32)]) -> Protocols {
    let has = |name: &str, version: u32| globals.iter().any(|(n, v)| n == name && *v >= version);
    Protocols {
        virtual_pointer: has("zwlr_virtual_pointer_manager_v1", 1),
        virtual_keyboard: has("zwp_virtual_keyboard_manager_v1", 1),
        input_idle: has("ext_idle_notifier_v1", 2),
        screencopy: has("zwlr_screencopy_manager_v1", 1)
            || has("ext_image_copy_capture_manager_v1", 1),
    }
}

#[derive(Default)]
struct State {
    resumed: Option<Box<dyn FnMut() + Send>>,
    keymap: Option<String>,
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Keymap { format, fd, size } = event {
            if format != wayland_client::WEnum::Value(KeymapFormat::XkbV1) || size > 4 << 20 {
                return;
            }
            let mut text = Vec::with_capacity(size as usize);
            if std::fs::File::from(fd)
                .take(size as u64)
                .read_to_end(&mut text)
                .is_ok()
            {
                let text = String::from_utf8_lossy(&text)
                    .trim_end_matches('\0')
                    .to_owned();
                if !text.contains(OWN_KEYMAP) {
                    state.keymap = Some(text);
                }
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, ext_idle_notification_v1::Event::Resumed) {
            if let Some(resumed) = state.resumed.as_mut() {
                resumed();
            }
        }
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ExtIdleNotifierV1);

fn connect() -> Result<(
    Connection,
    wayland_client::globals::GlobalList,
    EventQueue<State>,
)> {
    let conn = Connection::connect_to_env().context("No Wayland session")?;
    let (globals, queue) =
        registry_queue_init::<State>(&conn).context("The compositor did not list its protocols")?;
    Ok((conn, globals, queue))
}

/// What the running compositor offers, or `None` outside a Wayland session.
pub(crate) fn probe() -> Option<Protocols> {
    let (_conn, globals, _queue) = connect().ok()?;
    let list: Vec<(String, u32)> = globals
        .contents()
        .with_list(|l| l.iter().map(|g| (g.interface.clone(), g.version)).collect());
    Some(protocols(&list))
}

const BTN_LEFT: u32 = 0x110;
const OWN_KEYMAP: &str = "xkb_keycodes \"hover\"";
pub(super) const CTRL: u32 = 4;
pub(super) const ALT: u32 = 8;

/// Where a US keymap puts the keys Hover presses by name, as evdev codes.
/// Used only when the session's own keymap could not be read.
const US: &[(&str, u32)] = &[
    ("Escape", 1),
    ("BackSpace", 14),
    ("Tab", 15),
    ("Return", 28),
    ("space", 57),
    ("Up", 103),
    ("Left", 105),
    ("Right", 106),
    ("Down", 108),
    ("q", 16),
    ("w", 17),
    ("e", 18),
    ("r", 19),
    ("t", 20),
    ("y", 21),
    ("u", 22),
    ("i", 23),
    ("o", 24),
    ("p", 25),
    ("a", 30),
    ("s", 31),
    ("d", 32),
    ("f", 33),
    ("g", 34),
    ("h", 35),
    ("j", 36),
    ("k", 37),
    ("l", 38),
    ("z", 44),
    ("x", 45),
    ("c", 46),
    ("v", 47),
    ("b", 48),
    ("n", 49),
    ("m", 50),
];

/// The user's keymap: the evdev code of each first-level keysym, and every
/// code that produces anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    codes: HashMap<String, u32>,
    taken: HashSet<u32>,
    /// Codes whose first symbol is an ordinary character. A typed character
    /// may borrow one: a toolkit that misreads it sees a letter, not Enter.
    plain: Vec<u32>,
}

impl Layout {
    /// A physical keyboard's keymap, not another tool's virtual keyboard
    /// with a handful of keys.
    pub fn full(&self) -> bool {
        ["Return", "BackSpace", "Escape", "Tab", "space"]
            .iter()
            .all(|k| self.codes.contains_key(*k))
            && ('a'..='z')
                .filter(|c| self.codes.contains_key(&c.to_string()))
                .count()
                == 26
    }
}

fn plain(sym: &str) -> bool {
    sym.chars().count() == 1
        || matches!(
            sym,
            "comma"
                | "period"
                | "slash"
                | "minus"
                | "equal"
                | "semicolon"
                | "apostrophe"
                | "grave"
                | "backslash"
                | "bracketleft"
                | "bracketright"
                | "less"
        )
}

/// Reads the keycodes and first-level symbols from an xkb keymap as a
/// compositor sends it.
pub(super) fn parse_layout(keymap: &str) -> Layout {
    let section = |name: &str| -> &str {
        keymap.find(name).map_or("", |at| {
            let rest = &keymap[at..];
            let end = rest[1..].find("\nxkb_").map_or(rest.len(), |e| e + 1);
            &rest[..end]
        })
    };
    let mut names: HashMap<&str, u32> = HashMap::new();
    for line in section("xkb_keycodes").lines() {
        let line = line.trim();
        if let Some((name, code)) = line.strip_prefix('<').and_then(|l| l.split_once('>')) {
            if let Some(code) = code
                .trim()
                .strip_prefix('=')
                .and_then(|c| c.trim().trim_end_matches(';').trim().parse::<u32>().ok())
            {
                names.insert(name, code);
            }
        }
    }
    let mut layout = Layout::default();
    let symbols = section("xkb_symbols");
    let mut rest = symbols;
    while let Some(at) = rest.find("key <") {
        rest = &rest[at + 5..];
        let Some((name, after)) = rest.split_once('>') else {
            break;
        };
        let block = after.split("};").next().unwrap_or("");
        let list = block.find("symbols[").map_or(block, |i| &block[i + 8..]);
        let first = list
            .split_once('[')
            .and_then(|(_, l)| l.split_once(']'))
            .and_then(|(items, _)| items.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "NoSymbol");
        if let (Some(sym), Some(code)) = (first, names.get(name)) {
            if *code >= 8 {
                layout.taken.insert(code - 8);
                if plain(sym) {
                    layout.plain.push(code - 8);
                }
                layout
                    .codes
                    .entry(sym.to_owned())
                    .and_modify(|c| *c = (*c).min(code - 8))
                    .or_insert(code - 8);
            }
        }
    }
    layout
}

/// The evdev code for each keysym: the user's position for keys they have,
/// spare positions for the rest. Keeps the leading keysyms that fit.
pub(super) fn assign(syms: &[String], user: &Layout) -> Result<Vec<(String, u32)>> {
    let us: HashMap<&str, u32> = US.iter().copied().collect();
    let mut used: HashSet<u32> = HashSet::new();
    let mut out = Vec::with_capacity(syms.len());
    let mut pending = Vec::new();
    for sym in syms {
        let fixed = if user.codes.is_empty() {
            us.get(sym.as_str()).copied()
        } else {
            user.codes.get(sym).copied()
        };
        match fixed {
            Some(code) if used.insert(code) => out.push((sym.clone(), code)),
            _ => pending.push(sym.clone()),
        }
    }
    let reserved: HashSet<u32> = if user.taken.is_empty() {
        us.values().copied().chain(0..90).collect()
    } else {
        user.taken.clone()
    };
    let mut plain = user.plain.clone();
    plain.sort_unstable();
    let mut spare = (1..248u32)
        .filter(|c| !reserved.contains(c))
        .chain(plain)
        .filter(|c| !used.contains(c));
    for sym in pending {
        let Some(code) = spare.next() else { break };
        out.push((sym, code));
    }
    ensure!(
        syms.first()
            .is_none_or(|first| out.iter().any(|(s, _)| s == first)),
        "No free key for that character"
    );
    Ok(out)
}

/// An xkb keymap with the given keysyms at the given evdev codes.
pub(super) fn keymap_text(keys: &[(String, u32)]) -> String {
    let mut codes = String::new();
    let mut symbols = String::new();
    for (sym, code) in keys {
        codes.push_str(&format!("<K{code}> = {};\n", code + 8));
        symbols.push_str(&format!("key <K{code}> {{[ {sym} ]}};\n"));
    }
    format!(
        "xkb_keymap {{\n{OWN_KEYMAP} {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\nxkb_types \"hover\" {{ include \"complete\" }};\nxkb_compat \"hover\" {{ include \"complete\" }};\nxkb_symbols \"hover\" {{\n{symbols}}};\n}};\n"
    )
}

/// A keymap the compositor builds from the system's xkb data, for when the
/// session's own keymap could not be read.
pub(super) fn named_keymap(layout: &str, variant: &str) -> String {
    let clean = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ','))
            .collect::<String>()
    };
    let layout = match clean(layout) {
        l if l.is_empty() => "us".to_owned(),
        l => l.split(',').next().unwrap_or("us").to_owned(),
    };
    let variant = clean(variant).split(',').next().unwrap_or("").to_owned();
    let symbols = if variant.is_empty() {
        format!("pc+{layout}+inet(evdev)")
    } else {
        format!("pc+{layout}({variant})+inet(evdev)")
    };
    format!(
        "xkb_keymap {{\nxkb_keycodes {{ include \"evdev+aliases(qwerty)\" }};\nxkb_types {{ include \"complete\" }};\nxkb_compat {{ include \"complete\" }};\nxkb_symbols {{ include \"{symbols}\" }};\n}};\n"
    )
}

/// The session keymap, kept from the first connection that saw it, since
/// later ones may see Hover's own keymap.
static USER_KEYMAP: Mutex<Option<String>> = Mutex::new(None);

/// The keysym that types one character. Letters and symbols use their
/// Unicode keysym so no layout or shift level is involved.
pub(super) fn char_sym(c: char) -> Result<String> {
    Ok(match c {
        '\n' | '\r' => "Return".into(),
        '\t' => "Tab".into(),
        c if c.is_control() => bail!("Text contains a control character"),
        c => format!("U{:04X}", c as u32),
    })
}

pub(super) struct Input {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    pointer: ZwlrVirtualPointerV1,
    keyboard: ZwpVirtualKeyboardV1,
    keys: Vec<(String, u32)>,
    layout: Layout,
    user: String,
    restored: bool,
    start: Instant,
}

impl Input {
    /// `fallback` names the user's layout and variant, for when the session
    /// keymap is not readable.
    pub fn connect(fallback: (&str, &str)) -> Result<Self> {
        let (conn, globals, mut queue) = connect()?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).context("No input seat")?;
        let pointers: ZwlrVirtualPointerManagerV1 = globals
            .bind(&qh, 1..=2, ())
            .context("This compositor does not accept a virtual pointer")?;
        let keyboards: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .context("This compositor does not accept a virtual keyboard")?;
        let mut state = State::default();
        {
            let keys = seat.get_keyboard(&qh, ());
            queue.roundtrip(&mut state)?;
            if keys.version() >= 3 {
                keys.release();
            }
        }
        let user = {
            let mut cached = USER_KEYMAP
                .lock()
                .map_err(|_| anyhow::anyhow!("Input unavailable"))?;
            if let Some(found) = state.keymap.take().filter(|k| parse_layout(k).full()) {
                *cached = Some(found);
            }
            cached
                .clone()
                .unwrap_or_else(|| named_keymap(fallback.0, fallback.1))
        };
        let layout = parse_layout(&user);
        let pointer = pointers.create_virtual_pointer(Some(&seat), &qh, ());
        let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
        queue.roundtrip(&mut state)?;
        let mut input = Self {
            conn,
            queue,
            state,
            pointer,
            keyboard,
            keys: Vec::new(),
            layout,
            user,
            restored: false,
            start: Instant::now(),
        };
        input.restore()?;
        Ok(input)
    }
    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }
    fn flush(&mut self) -> Result<()> {
        self.conn
            .flush()
            .context("The compositor closed the input connection")?;
        Ok(())
    }
    pub fn sync(&mut self) -> Result<()> {
        self.queue
            .roundtrip(&mut self.state)
            .context("The compositor closed the input connection")?;
        Ok(())
    }
    /// Moves to a point in layout coordinates.
    pub fn move_to(&mut self, x: f64, y: f64, layout: Rect) -> Result<()> {
        ensure!(
            layout.valid() && layout.contains((x, y)),
            "That point is outside every display"
        );
        let t = self.time();
        self.pointer.motion_absolute(
            t,
            (x - layout.x).round().max(0.) as u32,
            (y - layout.y).round().max(0.) as u32,
            layout.w.round() as u32,
            layout.h.round() as u32,
        );
        self.pointer.frame();
        self.flush()
    }
    pub fn button(&mut self, pressed: bool) -> Result<()> {
        let t = self.time();
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        self.pointer.button(t, BTN_LEFT, state);
        self.pointer.frame();
        self.flush()
    }
    /// Positive lines scroll up, as on the other platforms.
    pub fn scroll(&mut self, lines: i32) -> Result<()> {
        let t = self.time();
        self.pointer.axis_source(AxisSource::Wheel);
        self.pointer
            .axis_discrete(t, Axis::VerticalScroll, -15. * lines as f64, -lines);
        self.pointer.frame();
        self.flush()
    }
    pub fn has(&self, sym: &str) -> bool {
        self.keys.iter().any(|(k, _)| k == sym)
    }
    /// Loads a keymap holding the keysyms about to be pressed, as many of
    /// them as fit, starting with the first.
    pub fn prepare(&mut self, wanted: &[String]) -> Result<()> {
        let mut syms: Vec<String> = Vec::new();
        // GTK ignores Enter from a keymap that holds a single key, so every
        // keymap also carries the editing keys, at the user's positions.
        for sym in wanted
            .iter()
            .map(String::as_str)
            .chain(["Return", "Tab", "BackSpace"])
        {
            if !syms.iter().any(|s| s == sym) {
                syms.push(sym.to_owned());
            }
        }
        if !self.keys.is_empty() && syms.iter().all(|s| self.keys.iter().any(|(k, _)| k == s)) {
            return Ok(());
        }
        let keys = assign(&syms, &self.layout)?;
        self.load(&keymap_text(&keys))?;
        self.keys = keys;
        self.restored = false;
        Ok(())
    }
    fn load(&mut self, text: &str) -> Result<()> {
        let mut file = tempfile::tempfile()?;
        file.write_all(text.as_bytes())?;
        file.write_all(&[0])?;
        file.flush()?;
        self.keyboard.keymap(1, file.as_fd(), text.len() as u32 + 1);
        self.sync()
    }
    /// Leaves the user's own keymap in place. Applications read the seat's
    /// keymap when they start, and one that starts while Hover's typing
    /// keymap is current would misread shortcuts until it restarts.
    pub fn restore(&mut self) -> Result<()> {
        if self.restored {
            return Ok(());
        }
        let user = self.user.clone();
        self.load(&user)?;
        self.keys.clear();
        self.restored = true;
        Ok(())
    }
    /// Presses and releases one prepared keysym with the given modifiers.
    pub fn stroke(&mut self, sym: &str, mods: u32) -> Result<()> {
        let key = self
            .keys
            .iter()
            .find(|(s, _)| s == sym)
            .map(|(_, c)| *c)
            .context("Key not prepared")?;
        if mods != 0 {
            self.keyboard.modifiers(mods, 0, 0, 0);
        }
        let t = self.time();
        self.keyboard.key(t, key, 1);
        self.flush()?;
        std::thread::sleep(Duration::from_millis(4));
        let t = self.time();
        self.keyboard.key(t, key, 0);
        if mods != 0 {
            self.keyboard.modifiers(0, 0, 0, 0);
        }
        self.flush()?;
        std::thread::sleep(Duration::from_millis(4));
        Ok(())
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.pointer.destroy();
        self.keyboard.destroy();
        let _ = self.conn.flush();
    }
}

/// Calls `resumed` on every burst of input after a moment of quiet, from any
/// device, including Hover's own. Blocks until the connection ends.
pub(super) fn watch_idle(
    resumed: impl FnMut() + Send + 'static,
    ready: impl FnOnce(),
) -> Result<()> {
    let (_conn, globals, mut queue) = connect()?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=7, ())?;
    let notifier: ExtIdleNotifierV1 = globals
        .bind(&qh, 2..=2, ())
        .context("This compositor cannot report input during idle inhibition")?;
    let _notification = notifier.get_input_idle_notification(1, &seat, &qh, ());
    let mut state = State {
        resumed: Some(Box::new(resumed)),
        ..Default::default()
    };
    queue.roundtrip(&mut state)?;
    ready();
    loop {
        queue
            .blocking_dispatch(&mut state)
            .context("The compositor ended the idle watch")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_detection_needs_the_versions_hover_uses() {
        let list = |items: &[(&str, u32)]| {
            items
                .iter()
                .map(|(n, v)| (n.to_string(), *v))
                .collect::<Vec<_>>()
        };
        let hyprland = protocols(&list(&[
            ("zwlr_virtual_pointer_manager_v1", 2),
            ("zwp_virtual_keyboard_manager_v1", 1),
            ("ext_idle_notifier_v1", 2),
            ("zwlr_screencopy_manager_v1", 3),
        ]));
        assert_eq!(
            hyprland,
            Protocols {
                virtual_pointer: true,
                virtual_keyboard: true,
                input_idle: true,
                screencopy: true
            }
        );
        let gnome = protocols(&list(&[("ext_idle_notifier_v1", 1), ("wl_seat", 9)]));
        assert_eq!(gnome, Protocols::default());
    }

    const KEYMAP: &str = "xkb_keymap {\nxkb_keycodes \"evdev+aliases(azerty)\" {\n\tminimum = 8;\n\tmaximum = 255;\n\t<ESC>                = 9;\n\t<RTRN>               = 36;\n\t<AC01>               = 38;\n\t<AD01>               = 24;\n\t<SPCE>               = 65;\n\talias <LatA>         = <AD01>;\n};\nxkb_types \"complete\" {\n\ttype \"ALPHABETIC\" { modifiers = Shift+Lock; };\n};\nxkb_symbols \"pc+fr\" {\n\tkey <ESC>                {\t[          Escape ] };\n\tkey <RTRN>               {\t[          Return ] };\n\tkey <AD01>               {\n\t\ttype= \"ALPHABETIC\",\n\t\tsymbols[1]= [               a,               A ]\n\t};\n\tkey <AC01>               {\t[               q,               Q ] };\n\tkey <SPCE>               {\t[           space ] };\n};\n};\n";

    #[test]
    fn the_users_keymap_gives_named_keys_their_real_positions() {
        let layout = parse_layout(KEYMAP);
        assert!(!layout.full(), "five keys are not a physical keyboard");
        assert_eq!(layout.codes.get("Return"), Some(&28));
        assert_eq!(layout.codes.get("Escape"), Some(&1));
        // French AZERTY: A is where a US keyboard has Q.
        assert_eq!(layout.codes.get("a"), Some(&16));
        assert_eq!(layout.codes.get("q"), Some(&30));
        assert!(layout.taken.contains(&57));
        let keys = assign(
            &["a".into(), "Return".into(), "U00E9".into(), "U2713".into()],
            &layout,
        )
        .unwrap();
        assert_eq!(keys[0], ("a".into(), 16));
        assert_eq!(keys[1], ("Return".into(), 28));
        // Typed characters avoid every position the user's keymap uses.
        assert!(keys[2..]
            .iter()
            .all(|(_, code)| !layout.taken.contains(code) && *code != 1));
        assert_ne!(keys[2].1, keys[3].1);
        // With no free position left, they borrow ordinary character keys,
        // never Enter, Escape or space.
        let full = Layout {
            taken: (1..248).collect(),
            ..layout.clone()
        };
        let keys = assign(&["Return".into(), "U00E9".into(), "U2713".into()], &full).unwrap();
        assert_eq!(
            keys.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            vec![28, 16, 30]
        );
        assert!(assign(
            &["U2713".into()],
            &Layout {
                plain: vec![],
                ..full
            }
        )
        .is_err());
    }

    #[test]
    fn a_physical_keymap_is_recognized_and_hovers_own_is_not() {
        let mut keys: Vec<(String, u32)> = US.iter().map(|(s, c)| (s.to_string(), *c)).collect();
        keys.push(("1".into(), 2));
        let user = keymap_text(&keys).replace(OWN_KEYMAP, "xkb_keycodes \"evdev\"");
        let layout = parse_layout(&user);
        assert!(layout.full());
        assert_eq!(layout.codes.get("a"), Some(&30));
        assert!(layout.plain.contains(&2) && !layout.plain.contains(&28));
    }

    #[test]
    fn without_a_session_keymap_named_keys_use_us_positions() {
        let keys = assign(
            &["c".into(), "Return".into(), "U0063".into()],
            &Layout::default(),
        )
        .unwrap();
        assert_eq!(keys[0], ("c".into(), 46));
        assert_eq!(keys[1], ("Return".into(), 28));
        assert!(keys[2].1 >= 90);
        let many: Vec<String> = (0..400).map(|i| format!("U{:04X}", 0x4e00 + i)).collect();
        let fit = assign(&many, &Layout::default()).unwrap();
        assert!(fit.len() > 100 && fit.len() < 400);
        assert_eq!(fit[0].0, many[0]);
        let codes: HashSet<u32> = fit.iter().map(|(_, c)| *c).collect();
        assert_eq!(codes.len(), fit.len());
    }

    #[test]
    fn a_named_layout_becomes_an_include_keymap_without_injection() {
        let map = named_keymap("fr", "azerty");
        assert!(map.contains("include \"pc+fr(azerty)+inet(evdev)\""));
        assert!(named_keymap("de,us", "").contains("\"pc+de+inet(evdev)\""));
        assert!(named_keymap("", "").contains("\"pc+us+inet(evdev)\""));
        assert!(named_keymap("us\"};evil", "x)").contains("\"pc+usevil(x)+inet(evdev)\""));
    }

    #[test]
    fn the_virtual_keymap_is_well_formed_and_recognizably_hovers() {
        let map = keymap_text(&[("Return".into(), 28), ("U00E9".into(), 120)]);
        assert!(map.contains("<K28> = 36;"));
        assert!(map.contains("key <K120> {[ U00E9 ]};"));
        assert!(map.contains(OWN_KEYMAP));
        assert!(map.contains("include \"complete\""));
        assert_eq!(map.matches('{').count(), map.matches('}').count());
        assert!(parse_layout(&map).codes.contains_key("Return"));
    }

    #[test]
    fn characters_type_through_unicode_keysyms() {
        assert_eq!(char_sym('a').unwrap(), "U0061");
        assert_eq!(char_sym('é').unwrap(), "U00E9");
        assert_eq!(char_sym('😀').unwrap(), "U1F600");
        assert_eq!(char_sym('\n').unwrap(), "Return");
        assert_eq!(char_sym('\t').unwrap(), "Tab");
        assert!(char_sym('\u{7}').is_err());
    }
}
