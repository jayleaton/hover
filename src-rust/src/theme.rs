//! Interface appearance: light, dark, the system choice, or the active Omarchy theme.
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Default, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
    Omarchy,
}

/// Interface colour roles, each read from the first Omarchy key that is set.
const ROLES: [(&str, &[&str]); 9] = [
    ("background", &["background"]),
    ("foreground", &["bright_foreground", "foreground"]),
    ("accent", &["accent"]),
    ("red", &["red"]),
    ("green", &["green"]),
    ("yellow", &["yellow"]),
    ("orange", &["orange"]),
    ("magenta", &["magenta"]),
    ("cyan", &["cyan"]),
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Palette {
    pub name: String,
    pub dark: bool,
    pub colors: Map<String, Value>,
}

fn color(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => Some(format!("#{}", hex.to_ascii_lowercase())),
        3 => Some(
            hex.chars()
                .flat_map(|c| [c, c])
                .fold(String::from("#"), |mut s, c| {
                    s.push(c.to_ascii_lowercase());
                    s
                }),
        ),
        _ => None,
    }
}

pub fn rgb(hex: &str) -> Option<[u8; 3]> {
    let hex = color(hex)?;
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([channel(1)?, channel(3)?, channel(5)?])
}

fn luminance(hex: &str) -> f64 {
    let channel = |i: usize| {
        let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
}

/// Read the flat `key = "value"` pairs of an Omarchy `colors.toml`.
pub fn parse(text: &str, light_marker: bool) -> Option<(bool, Map<String, Value>)> {
    let mut found = Map::new();
    let mut mode = None;
    for line in text.lines() {
        let mut quoted = false;
        let end = line
            .char_indices()
            .find(|&(_, c)| {
                quoted ^= c == '"';
                c == '#' && !quoted
            })
            .map_or(line.len(), |(i, _)| i);
        let Some((key, value)) = line[..end].split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']);
        match key.trim() {
            "mode" => mode = Some(value.eq_ignore_ascii_case("dark")),
            key => {
                if let Some(c) = color(value) {
                    found.insert(key.to_string(), Value::String(c));
                }
            }
        }
    }
    let mut colors = Map::new();
    for (role, keys) in ROLES {
        if let Some(c) = keys.iter().find_map(|k| found.get(*k)) {
            colors.insert(role.to_string(), c.clone());
        }
    }
    let background = colors.get("background")?.as_str()?.to_string();
    for required in ["foreground", "accent"] {
        colors.get(required)?;
    }
    let dark = mode.unwrap_or(!light_marker && luminance(&background) < 0.18);
    Some((dark, colors))
}

/// The active theme directory. Releases before 3.0 kept it under `~/.config`.
pub fn omarchy_dir(home: &Path) -> Option<PathBuf> {
    [
        ".local/state/omarchy/current/theme",
        ".config/omarchy/current/theme",
    ]
    .into_iter()
    .map(|p| home.join(p))
    .find(|p| p.join("colors.toml").is_file())
}

fn title(name: &str) -> String {
    name.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn omarchy_in(home: &Path) -> Option<Palette> {
    let dir = omarchy_dir(home)?;
    let text = fs::read_to_string(dir.join("colors.toml")).ok()?;
    if text.len() > 64 * 1024 {
        return None;
    }
    let (dark, colors) = parse(&text, dir.join("light.mode").exists())?;
    let name = dir
        .parent()
        .and_then(|p| fs::read_to_string(p.join("theme.name")).ok())
        .map(|n| title(n.trim()))
        .filter(|n| !n.is_empty() && n.len() <= 64)
        .unwrap_or_else(|| "Omarchy".into());
    Some(Palette { name, dark, colors })
}

pub fn omarchy() -> Option<Palette> {
    omarchy_in(&dirs::home_dir()?)
}

/// Changes whenever `omarchy theme set` rewrites the active palette.
pub fn omarchy_stamp() -> Option<SystemTime> {
    let dir = omarchy_dir(&dirs::home_dir()?)?;
    fs::metadata(dir.join("colors.toml")).ok()?.modified().ok()
}

pub fn appearance(theme: Theme) -> Value {
    json!({"theme": theme, "omarchy": omarchy()})
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKYO: &str = r##"mode = "dark"

accent = "#7aa2f7"
background = "#1a1b26"
foreground = "#a9b1d6"
bright_foreground = "#c0caf5" # brighter text
red = "#F7768E"
green = "#9ece6a"
cyan = "url(evil)"
"##;

    #[test]
    fn reads_omarchy_colors() {
        let (dark, c) = parse(TOKYO, false).unwrap();
        assert!(dark);
        assert_eq!(c["background"], "#1a1b26");
        assert_eq!(c["foreground"], "#c0caf5");
        assert_eq!(c["red"], "#f7768e");
        assert!(!c.contains_key("cyan"));
        assert!(!c.contains_key("yellow"));
    }

    #[test]
    fn infers_mode_without_a_mode_key() {
        let light = "background = \"#fafafa\"\nforeground = \"#333\"\naccent = \"#0060ff\"";
        assert!(!parse(light, false).unwrap().0);
        let dark = "background = \"#121212\"\nforeground = \"#bebebe\"\naccent = \"#e68e0d\"";
        assert!(parse(dark, false).unwrap().0);
        assert!(!parse(dark, true).unwrap().0);
        assert_eq!(parse(light, false).unwrap().1["foreground"], "#333333");
    }

    #[test]
    fn rejects_incomplete_palettes() {
        assert!(parse("background = \"#000000\"\naccent = \"#ffffff\"", false).is_none());
        assert!(parse("foreground = \"#000000\"\naccent = \"#ffffff\"", false).is_none());
        assert!(parse(
            "background = \"#00000\"\nforeground = \"#fff\"\naccent = \"#fff\"",
            false
        )
        .is_none());
    }

    #[test]
    fn finds_the_current_theme() {
        let home = tempfile::tempdir().unwrap();
        assert!(omarchy_in(home.path()).is_none());
        let dir = home.path().join(".local/state/omarchy/current/theme");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("colors.toml"), TOKYO).unwrap();
        fs::write(dir.parent().unwrap().join("theme.name"), "tokyo-night\n").unwrap();
        let p = omarchy_in(home.path()).unwrap();
        assert_eq!(p.name, "Tokyo Night");
        assert!(p.dark);
        assert_eq!(p.colors["accent"], "#7aa2f7");
    }

    #[test]
    fn falls_back_to_the_legacy_location() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config/omarchy/current/theme");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("colors.toml"),
            "background = \"#f2efe8\"\nforeground = \"#1c1b1a\"\naccent = \"#205ea6\"",
        )
        .unwrap();
        fs::write(dir.join("light.mode"), "").unwrap();
        let p = omarchy_in(home.path()).unwrap();
        assert_eq!(p.name, "Omarchy");
        assert!(!p.dark);
    }
}
