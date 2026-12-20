//! Reads another application's controls over AT-SPI2, the Linux
//! accessibility bus. On Wayland an application only knows positions inside
//! its own window, so every rectangle is moved by the window's position from
//! the compositor.
use crate::model::{short, Rect, Span, Target, WindowInfo};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{connection, Connection},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

mod role {
    pub const CHECK_BOX: u32 = 7;
    pub const CHECK_MENU_ITEM: u32 = 8;
    pub const COMBO_BOX: u32 = 11;
    pub const DIALOG: u32 = 16;
    pub const FRAME: u32 = 23;
    pub const LABEL: u32 = 29;
    pub const LIST_ITEM: u32 = 32;
    pub const MENU_ITEM: u32 = 35;
    pub const PAGE_TAB: u32 = 37;
    pub const PASSWORD_TEXT: u32 = 40;
    pub const PUSH_BUTTON: u32 = 43;
    pub const RADIO_BUTTON: u32 = 44;
    pub const RADIO_MENU_ITEM: u32 = 45;
    pub const SLIDER: u32 = 51;
    pub const SPIN_BUTTON: u32 = 52;
    pub const TABLE_CELL: u32 = 56;
    pub const TERMINAL: u32 = 60;
    pub const TEXT: u32 = 61;
    pub const TOGGLE_BUTTON: u32 = 62;
    pub const WINDOW: u32 = 69;
    pub const PARAGRAPH: u32 = 73;
    pub const ENTRY: u32 = 79;
    pub const DOCUMENT_FRAME: u32 = 82;
    pub const HEADING: u32 = 83;
    pub const LINK: u32 = 88;
    pub const TREE_ITEM: u32 = 91;
    pub const DOCUMENT_SPREADSHEET: u32 = 92;
    pub const DOCUMENT_PRESENTATION: u32 = 93;
    pub const DOCUMENT_TEXT: u32 = 94;
    pub const DOCUMENT_WEB: u32 = 95;
    pub const DOCUMENT_EMAIL: u32 = 96;
    pub const STATIC: u32 = 116;
    pub const PUSH_BUTTON_MENU: u32 = 129;
    pub const SWITCH: u32 = 130;
}

mod state {
    pub const ACTIVE: u32 = 1;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const FOCUSED: u32 = 12;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
}

/// AT-SPI sends its state set as two 32-bit words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct States(u64);

impl States {
    pub fn from_words(words: &[u32]) -> Self {
        Self(
            words.first().copied().unwrap_or(0) as u64
                | (words.get(1).copied().unwrap_or(0) as u64) << 32,
        )
    }
    pub fn has(self, bit: u32) -> bool {
        bit < 64 && self.0 & (1 << bit) != 0
    }
    #[cfg(test)]
    pub fn of(bits: &[u32]) -> Self {
        Self(bits.iter().fold(0, |acc, b| acc | 1 << b))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Password,
    Field,
    Link,
    Button,
    Document,
    Text,
    Other,
}

pub(super) fn kind(role: u32, states: States) -> Kind {
    use role::*;
    match role {
        PASSWORD_TEXT => Kind::Password,
        TEXT | ENTRY | SPIN_BUTTON | TERMINAL | COMBO_BOX if states.has(state::EDITABLE) => {
            Kind::Field
        }
        LINK => Kind::Link,
        PUSH_BUTTON | TOGGLE_BUTTON | RADIO_BUTTON | CHECK_BOX | LIST_ITEM | TREE_ITEM
        | PAGE_TAB | MENU_ITEM | CHECK_MENU_ITEM | RADIO_MENU_ITEM | SLIDER | COMBO_BOX
        | PUSH_BUTTON_MENU | SWITCH => Kind::Button,
        DOCUMENT_FRAME
        | DOCUMENT_WEB
        | DOCUMENT_TEXT
        | DOCUMENT_EMAIL
        | DOCUMENT_SPREADSHEET
        | DOCUMENT_PRESENTATION => {
            if states.has(state::EDITABLE) {
                Kind::Field
            } else {
                Kind::Document
            }
        }
        LABEL | PARAGRAPH | HEADING | STATIC | TABLE_CELL | TEXT | TERMINAL => Kind::Text,
        _ => Kind::Other,
    }
}

/// How far to move an application's window-relative rectangles. Toolkits
/// that draw their own shadows report a frame larger than the window the
/// compositor places, with the extra split evenly around it. X11 clients
/// report screen positions, which this also handles.
pub(super) fn offset(window: Rect, frame: Rect) -> (f64, f64) {
    if !frame.valid() {
        return (window.x, window.y);
    }
    let margin_x = ((frame.w - window.w) / 2.).max(0.);
    let margin_y = ((frame.h - window.h) / 2.).max(0.);
    (window.x - frame.x - margin_x, window.y - frame.y - margin_y)
}

/// Controls with no name of their own, such as list rows, take the text
/// drawn inside them.
pub(super) fn fill_labels(targets: &mut [Target], spans: &[Span]) {
    for target in targets.iter_mut().filter(|t| t.label.trim().is_empty()) {
        let inside: Vec<&str> = spans
            .iter()
            .filter(|s| s.rect.valid() && target.rect.contains(s.rect.center()))
            .map(|s| s.text.as_str())
            .take(3)
            .collect();
        target.label = short(&inside.join(" "), 420);
    }
}

/// Which of an application's windows is the compositor's window: the right
/// size, then the same title, then the active one. With several equal
/// candidates it refuses, because mapping another window's controls onto
/// this one would send clicks to the wrong places.
pub(super) fn pick_frame(frames: &[(String, Rect, bool)], win: &WindowInfo) -> Option<usize> {
    let fits = |r: &Rect| {
        r.valid()
            && r.w >= win.bounds.w - 4.
            && r.h >= win.bounds.h - 4.
            && r.w <= win.bounds.w + 120.
            && r.h <= win.bounds.h + 120.
    };
    let sized: Vec<usize> = (0..frames.len()).filter(|&i| fits(&frames[i].1)).collect();
    let titled: Vec<usize> = sized
        .iter()
        .copied()
        .filter(|&i| frames[i].0 == win.title)
        .collect();
    let pool = if titled.is_empty() { sized } else { titled };
    match pool.as_slice() {
        [one] => Some(*one),
        _ => {
            let active: Vec<usize> = pool.iter().copied().filter(|&i| frames[i].2).collect();
            (active.len() == 1).then(|| active[0])
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Node {
    bus: String,
    path: OwnedObjectPath,
}

/// One text field from the last scan, kept to check where typing will land.
#[derive(Clone, Debug)]
pub(super) struct Field {
    pub rect: Rect,
    pub node: Node,
}

#[derive(Default)]
pub(super) struct Scan {
    pub targets: Vec<Target>,
    pub spans: Vec<Span>,
    pub fields: Vec<Field>,
    pub field_values: Vec<String>,
    pub document: Option<Rect>,
    pub restricted: bool,
    pub partial: bool,
}

struct Facts {
    node: Node,
    role: u32,
    states: States,
    children: Vec<Node>,
}

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const BUDGET: Duration = Duration::from_millis(700);
const MAX_NODES: usize = 3000;
const WORKERS: usize = 8;

pub(super) struct Atspi {
    conn: Connection,
    apps: Mutex<HashMap<u32, Node>>,
}

fn session() -> Result<Connection> {
    Ok(connection::Builder::session()?
        .method_timeout(Duration::from_millis(800))
        .build()?)
}

/// Whether toolkits that ask (Chromium, Firefox, Qt) expose their controls.
pub(super) fn enabled() -> Result<bool> {
    let reply = session()?.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.a11y.Status", "IsEnabled"),
    )?;
    let value: OwnedValue = reply.body().deserialize()?;
    Ok(bool::try_from(value).unwrap_or(false))
}

/// Asks every application started from now on to publish its controls.
pub(super) fn enable() -> Result<()> {
    session()?.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &("org.a11y.Status", "IsEnabled", Value::from(true)),
    )?;
    Ok(())
}

impl Atspi {
    pub fn connect() -> Result<Self> {
        let reply = session()?.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )?;
        let address: String = reply.body().deserialize()?;
        let conn = connection::Builder::address(address.as_str())?
            .method_timeout(Duration::from_millis(600))
            .build()
            .context("The accessibility bus is unavailable")?;
        Ok(Self {
            conn,
            apps: Mutex::new(HashMap::new()),
        })
    }
    fn call<B, R>(&self, node: &Node, iface: &str, method: &str, body: &B) -> Result<R>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let reply = self.conn.call_method(
            Some(node.bus.as_str()),
            node.path.as_str(),
            Some(iface),
            method,
            body,
        )?;
        Ok(reply.body().deserialize()?)
    }
    fn property(&self, node: &Node, iface: &str, name: &str) -> Result<OwnedValue> {
        self.call(
            node,
            "org.freedesktop.DBus.Properties",
            "Get",
            &(iface, name),
        )
    }
    fn name(&self, node: &Node) -> String {
        self.property(node, ACCESSIBLE, "Name")
            .ok()
            .and_then(|v| String::try_from(v).ok())
            .unwrap_or_default()
    }
    fn role(&self, node: &Node) -> u32 {
        self.call(node, ACCESSIBLE, "GetRole", &()).unwrap_or(0)
    }
    fn states(&self, node: &Node) -> States {
        self.call::<_, Vec<u32>>(node, ACCESSIBLE, "GetState", &())
            .map(|w| States::from_words(&w))
            .unwrap_or_default()
    }
    fn children(&self, node: &Node) -> Vec<Node> {
        self.call::<_, Vec<(String, OwnedObjectPath)>>(node, ACCESSIBLE, "GetChildren", &())
            .unwrap_or_default()
            .into_iter()
            .filter(|(bus, path)| !bus.is_empty() && path.as_str() != "/org/a11y/atspi/null")
            .map(|(bus, path)| Node { bus, path })
            .collect()
    }
    fn extents(&self, node: &Node) -> Rect {
        match self.call::<_, (i32, i32, i32, i32)>(
            node,
            "org.a11y.atspi.Component",
            "GetExtents",
            &(1u32,),
        ) {
            Ok((x, y, w, h)) if x > i32::MIN / 2 && y > i32::MIN / 2 && w > 0 && h > 0 => Rect {
                x: x as f64,
                y: y as f64,
                w: w as f64,
                h: h as f64,
            },
            _ => Rect::default(),
        }
    }
    fn text(&self, node: &Node, limit: i32) -> String {
        self.call::<_, String>(node, "org.a11y.atspi.Text", "GetText", &(0i32, limit))
            .map(|t| t.replace('\u{fffc}', " ").trim().to_owned())
            .unwrap_or_default()
    }
    fn pid(&self, bus: &str) -> Option<u32> {
        let reply = self
            .conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &(bus,),
            )
            .ok()?;
        reply.body().deserialize().ok()
    }
    /// The application object for a process, if it publishes one.
    fn app(&self, pid: u32) -> Option<Node> {
        if let Some(node) = self.apps.lock().ok()?.get(&pid).cloned() {
            if self.pid(&node.bus) == Some(pid) {
                return Some(node);
            }
        }
        let root = Node {
            bus: "org.a11y.atspi.Registry".into(),
            path: OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").ok()?,
        };
        let apps = self.children(&root);
        let found = std::thread::scope(|s| {
            let handles: Vec<_> = apps
                .iter()
                .map(|app| s.spawn(move || (self.pid(&app.bus), app)))
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .find(|(p, _)| *p == Some(pid))
                .map(|(_, a)| a.clone())
        })?;
        self.apps.lock().ok()?.insert(pid, found.clone());
        Some(found)
    }
    /// The top-level accessible for the compositor's window.
    fn frame(&self, win: &WindowInfo) -> Option<Node> {
        let app = self.app(win.pid)?;
        let frames: Vec<(Node, u32, States)> = self
            .children(&app)
            .into_iter()
            .map(|n| {
                let role = self.role(&n);
                let states = self.states(&n);
                (n, role, states)
            })
            .filter(|(_, role, states)| {
                matches!(*role, role::FRAME | role::WINDOW | role::DIALOG)
                    && states.has(state::SHOWING)
            })
            .collect();
        let seen: Vec<(String, Rect, bool)> = frames
            .iter()
            .map(|(n, _, s)| (self.name(n), self.extents(n), s.has(state::ACTIVE)))
            .collect();
        pick_frame(&seen, win).map(|i| frames[i].0.clone())
    }
    fn facts(&self, nodes: Vec<Node>, deadline: Instant) -> Vec<Facts> {
        let chunk = nodes.len().div_ceil(WORKERS).max(1);
        std::thread::scope(|s| {
            let handles: Vec<_> = nodes
                .chunks(chunk)
                .map(|part| {
                    s.spawn(move || {
                        part.iter()
                            .map(|node| {
                                if Instant::now() > deadline {
                                    return Facts {
                                        node: node.clone(),
                                        role: 0,
                                        states: States::default(),
                                        children: Vec::new(),
                                    };
                                }
                                let states = self.states(node);
                                let showing = states.has(state::SHOWING);
                                Facts {
                                    role: if showing { self.role(node) } else { 0 },
                                    children: if showing {
                                        self.children(node)
                                    } else {
                                        Vec::new()
                                    },
                                    node: node.clone(),
                                    states,
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            // A worker that died loses its nodes, never the order of the rest.
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect()
        })
    }
    /// The shown controls and text of the window, in layout coordinates.
    pub fn scan(&self, win: &WindowInfo) -> Result<Scan> {
        let frame = self
            .frame(win)
            .context("This application does not publish its controls")?;
        let (dx, dy) = offset(win.bounds, self.extents(&frame));
        let start = Instant::now();
        let deadline = start + 2 * BUDGET;
        let mut level = self.children(&frame);
        let mut seen = 0;
        let mut found: Vec<(Facts, Kind)> = Vec::new();
        let mut partial = false;
        while !level.is_empty() {
            if seen >= MAX_NODES || start.elapsed() > BUDGET {
                partial = true;
                break;
            }
            level.truncate(MAX_NODES - seen);
            seen += level.len();
            let mut next = Vec::new();
            for facts in self.facts(std::mem::take(&mut level), deadline) {
                if !facts.states.has(state::SHOWING) {
                    continue;
                }
                next.extend(facts.children.iter().cloned());
                let k = kind(facts.role, facts.states);
                found.push((facts, k));
            }
            level = next;
        }
        let mut scan = Scan {
            partial,
            ..Default::default()
        };
        let details: Vec<(String, Rect, String)> = {
            let wanted: Vec<&(Facts, Kind)> = found.iter().collect();
            let chunk = wanted.len().div_ceil(WORKERS).max(1);
            std::thread::scope(|s| {
                let handles: Vec<_> = wanted
                    .chunks(chunk)
                    .map(|part| {
                        s.spawn(move || {
                            part.iter()
                                .map(|(f, k)| {
                                    if Instant::now() > deadline {
                                        return (String::new(), Rect::default(), String::new());
                                    }
                                    let name = self.name(&f.node);
                                    let rect = self.extents(&f.node);
                                    let text = match k {
                                        Kind::Field => self.text(&f.node, -1),
                                        Kind::Text if name.trim().is_empty() => {
                                            self.text(&f.node, 1600)
                                        }
                                        _ => String::new(),
                                    };
                                    (name, rect, text)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                // Details are matched to nodes by position, so a worker that
                // died is replaced by empty entries of the same length.
                handles
                    .into_iter()
                    .zip(wanted.chunks(chunk))
                    .flat_map(|(h, part)| {
                        h.join().unwrap_or_else(|_| {
                            vec![(String::new(), Rect::default(), String::new()); part.len()]
                        })
                    })
                    .collect()
            })
        };
        scan.partial |= Instant::now() > deadline;
        for ((facts, k), (name, raw, text)) in found.into_iter().zip(details) {
            let rect = if raw.valid() {
                Rect {
                    x: raw.x + dx,
                    y: raw.y + dy,
                    ..raw
                }
            } else {
                raw
            };
            let inside = rect.valid() && win.bounds.contains(rect.center());
            let usable = facts.states.has(state::ENABLED) || facts.states.has(state::SENSITIVE);
            match k {
                Kind::Password => scan.restricted = true,
                Kind::Field if inside && usable => {
                    scan.field_values.push(short(&text, 1600));
                    scan.fields.push(Field {
                        rect,
                        node: facts.node,
                    });
                    scan.targets.push(Target {
                        role: "textbox".into(),
                        label: if name.trim().is_empty() {
                            "Text field".into()
                        } else {
                            short(&name, 420)
                        },
                        rect,
                        editable: true,
                        ..Default::default()
                    });
                }
                Kind::Link | Kind::Button if inside && usable => scan.targets.push(Target {
                    role: if k == Kind::Link { "link" } else { "button" }.into(),
                    label: short(&name, 420),
                    rect,
                    ..Default::default()
                }),
                Kind::Document => {
                    if scan.document.is_none() && inside {
                        scan.document = Some(rect);
                    }
                }
                _ => {
                    let words = if name.trim().is_empty() { text } else { name };
                    if !words.trim().is_empty() && rect.valid() {
                        scan.spans.push(Span {
                            text: short(&words, 1600),
                            rect,
                        });
                    }
                }
            }
        }
        fill_labels(&mut scan.targets, &scan.spans);
        Ok(scan)
    }
    /// The field is focused, still editable, and not a password box.
    pub fn typing_into(&self, field: &Node) -> bool {
        let states = self.states(field);
        states.has(state::FOCUSED)
            && states.has(state::SHOWING)
            && kind(self.role(field), states) == Kind::Field
    }
    /// The address of the page in a browser window, read from its document.
    pub fn document_url(&self, win: &WindowInfo) -> Option<String> {
        let frame = self.frame(win)?;
        let mut level = self.children(&frame);
        for _ in 0..12 {
            let mut next = Vec::new();
            for node in level {
                let states = self.states(&node);
                if !states.has(state::SHOWING) {
                    continue;
                }
                if self.role(&node) == role::DOCUMENT_WEB {
                    let url: String = self
                        .call(
                            &node,
                            "org.a11y.atspi.Document",
                            "GetAttributeValue",
                            &("DocURL",),
                        )
                        .ok()?;
                    return (url.starts_with("https://") || url.starts_with("http://"))
                        .then_some(url);
                }
                next.extend(self.children(&node));
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use role::*;

    #[test]
    fn roles_map_to_the_targets_hover_understands() {
        let editable = States::of(&[state::EDITABLE, state::SHOWING]);
        let plain = States::of(&[state::SHOWING]);
        assert_eq!(kind(PASSWORD_TEXT, editable), Kind::Password);
        assert_eq!(kind(ENTRY, editable), Kind::Field);
        assert_eq!(kind(TEXT, plain), Kind::Text);
        assert_eq!(kind(TERMINAL, plain), Kind::Text);
        assert_eq!(kind(TERMINAL, editable), Kind::Field);
        assert_eq!(kind(COMBO_BOX, editable), Kind::Field);
        assert_eq!(kind(COMBO_BOX, plain), Kind::Button);
        assert_eq!(kind(PUSH_BUTTON, plain), Kind::Button);
        assert_eq!(kind(LIST_ITEM, plain), Kind::Button);
        assert_eq!(kind(LINK, plain), Kind::Link);
        assert_eq!(kind(DOCUMENT_WEB, plain), Kind::Document);
        assert_eq!(kind(DOCUMENT_WEB, editable), Kind::Field);
        assert_eq!(kind(HEADING, plain), Kind::Text);
        assert_eq!(kind(FRAME, plain), Kind::Other);
    }

    #[test]
    fn state_sets_span_both_words() {
        let s = States::from_words(&[1 << state::SHOWING | 1 << state::FOCUSED, 1 << 1]);
        assert!(s.has(state::SHOWING) && s.has(state::FOCUSED) && s.has(33));
        assert!(!s.has(state::EDITABLE) && !s.has(64));
        assert_eq!(States::from_words(&[]), States::default());
    }

    #[test]
    fn window_relative_rectangles_move_to_the_compositor_position() {
        let window = Rect {
            x: 3446.,
            y: 898.,
            w: 1428.,
            h: 1656.,
        };
        // Wayland: positions start at the window's own corner.
        assert_eq!(
            offset(
                window,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: 1428.,
                    h: 1656.
                }
            ),
            (3446., 898.)
        );
        // Client-drawn shadows: a larger frame, centered on the window.
        assert_eq!(
            offset(
                window,
                Rect {
                    x: 0.,
                    y: 0.,
                    w: 1480.,
                    h: 1708.
                }
            ),
            (3420., 872.)
        );
        // X11 clients already report screen positions.
        assert_eq!(offset(window, window), (0., 0.));
        assert_eq!(offset(window, Rect::default()), (3446., 898.));
    }

    #[test]
    fn only_a_window_of_the_right_size_and_title_is_read() {
        let win = WindowInfo {
            title: "Inbox".into(),
            bounds: Rect {
                x: 50.,
                y: 40.,
                w: 800.,
                h: 600.,
            },
            ..Default::default()
        };
        let r = |w: f64, h: f64| Rect { x: 0., y: 0., w, h };
        let f = |name: &str, rect: Rect, active: bool| (name.to_owned(), rect, active);
        assert_eq!(
            pick_frame(
                &[
                    f("Settings", r(400., 300.), true),
                    f("Inbox", r(800., 600.), false)
                ],
                &win
            ),
            Some(1)
        );
        // Client-drawn shadows make the frame a little larger.
        assert_eq!(
            pick_frame(&[f("Inbox", r(852., 652.), false)], &win),
            Some(0)
        );
        // A single right-sized window with a different title is accepted.
        assert_eq!(
            pick_frame(&[f("Inbox - Mail", r(800., 600.), false)], &win),
            Some(0)
        );
        // Two identical windows: the active one, or none.
        let twins = [
            f("Inbox", r(800., 600.), false),
            f("Inbox", r(800., 600.), true),
        ];
        assert_eq!(pick_frame(&twins, &win), Some(1));
        let lost = [
            f("Inbox", r(800., 600.), false),
            f("Inbox", r(800., 600.), false),
        ];
        assert_eq!(pick_frame(&lost, &win), None);
        // The wrong size is never guessed at.
        assert_eq!(pick_frame(&[f("Inbox", r(1200., 900.), true)], &win), None);
        assert_eq!(pick_frame(&[], &win), None);
    }

    #[test]
    fn unnamed_rows_take_the_text_drawn_inside_them() {
        let row = Rect {
            x: 0.,
            y: 0.,
            w: 300.,
            h: 24.,
        };
        let mut targets = vec![
            Target {
                role: "button".into(),
                rect: row,
                ..Default::default()
            },
            Target {
                role: "button".into(),
                label: "Send".into(),
                rect: row,
                ..Default::default()
            },
        ];
        let spans = vec![
            Span {
                text: "Item 1".into(),
                rect: Rect {
                    x: 2.,
                    y: 2.,
                    w: 60.,
                    h: 18.,
                },
            },
            Span {
                text: "Elsewhere".into(),
                rect: Rect {
                    x: 2.,
                    y: 40.,
                    w: 60.,
                    h: 18.,
                },
            },
        ];
        fill_labels(&mut targets, &spans);
        assert_eq!(targets[0].label, "Item 1");
        assert_eq!(targets[1].label, "Send");
    }
}
