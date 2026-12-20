<a href="../README.md">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../docs/img/hover-dark.svg">
    <img src="../docs/img/hover-light.svg" width="126" alt="Hover home">
  </picture>
</a>

# Hover on Linux

Linux is a preview. Desktop control works on **Hyprland** (Wayland). Hover reads the focused window's controls, clicks, double-clicks, types, scrolls, drags and sends shortcuts there. It pauses when you move the mouse or press a key, and a double Escape stops it. The adapter has been checked against a fixture window in a Hyprland session (`V22` in [VERIFICATION.md](VERIFICATION.md)). It has not yet been driven through the full app by a person, or against Chromium, Firefox or Qt applications.

Other compositors and X11 start the app, but desktop control is reported as unavailable in the interface and in `reflexdesk doctor`, which also prints the next step.

Run `reflexdesk doctor` to check the display session. The Linux report labels it `hyprland`, `sway`, `wayland`, `x11` or `none` from environment hints. The label does not prove a connection or grant input or capture access. The JSON field is `display_session`.

## What works today

| Area | Hyprland | Other Wayland compositors, X11 | Evidence |
| --- | --- | --- | --- |
| Build from source, unit and integration tests | Yes | Yes | Ubuntu 24.04 container and CI (`V6`), Arch Linux (`V21`) |
| The interface starts and reports ready | Yes | Yes, under a virtual display | `V6` |
| Chat, memory, research, Studio, Code, the local MCP bridge | Expected to work, not exercised by a person | Same | Shared code |
| Read the focused window's controls (AT-SPI2) | Yes, from applications that publish them | No | `V22` |
| Window pixels | Yes, with `grim` | No | `V22` |
| Click, double-click, type Unicode text, Enter, scroll, drag, shortcuts | Yes | No | `V22` |
| Pause on outside pointer or key input | Yes | No | `V22` |
| Stop on a double Escape | Yes on Hyprland 0.55 and later (required for control) | No | `V22` |
| Refuse covered targets, withhold pixels of covered windows, protect frames with a password field | Yes | No | `V22` |
| Open URLs, a named browser or an application with a desktop entry | Code complete, input validation unit tested | URLs only | Not exercised |
| Tab batches, display targeting, window and system commands | No | No | No adapter |
| Target highlight overlay | No. Wayland does not let an application place its own window. Review cards still show every step | No | |
| Saving keys in the app | No. Keys come from the environment or `~/.env` | Same | No credential store adapter |
| Global shortcut | No. Wayland compositors do not allow it. Bind a Hyprland key to focus Hover instead | X11 only (Ctrl+Alt+Space) | |
| Voice | Depends on your WebKitGTK build's microphone and WebRTC support | Same | Not verified |

## How it works

`src-rust/src/platform/linux/` implements the `DesktopDriver` trait the way `macos.rs` and `windows.rs` do. Wayland gives ordinary applications no view of other windows, so each part comes from the place that has it:

| Need | Source |
| --- | --- |
| The focused window, every window's position, floating and pinned state, layers, the cursor | Hyprland's IPC socket (`j/activewindow`, `j/clients`, `j/layers`, `j/cursorpos`) |
| Focus and cursor moves | Hyprland dispatchers, in the Lua syntax of 0.55 and later or the classic syntax before it |
| Controls, labels, text field values, password fields, page address | AT-SPI2 over D-Bus. Wayland applications report positions inside their own window, so Hover adds the window's position from Hyprland |
| Pointer and keyboard input | The `zwlr_virtual_pointer_v1` and `zwp_virtual_keyboard_v1` protocols. No device permissions or `input` group are needed |
| Pixels | `grim`, which uses the compositor's screencopy protocol |
| Takeover | Outside cursor movement (polled from Hyprland), input bursts from `ext-idle-notify` version 2, and a Hyprland key subscription that reports only "Escape" or "another key" |

Safety follows the other platforms. Every input step checks that the task is still live, the takeover and stop-key monitor is healthy and running, and the same window still has focus. Before a click or capture Hover confirms that no pinned, fullscreen, or floating window (including any overlapping floating window with uncertain stacking order) and no top or overlay layer covers the target, and that the compositor really put the cursor there. Typing starts only after AT-SPI2 says the clicked field is focused, editable and not a password box, and that check repeats every 16 characters. A visible password field or inconclusive sensitive-field detection marks the whole frame protected and withholds both input and pixels. Incognito and password manager windows are excluded as on macOS.

Typed text uses a keymap Hover sends with its virtual keyboard, so any character types regardless of your layout. Toolkits match shortcuts and Enter by key position in the keymap they started with, so Hover puts named keys and shortcut letters where your own keymap has them, and restores your keymap after every action so applications that start later read the right one.

The key subscription lives inside Hyprland only while a task runs. It removes itself within seconds if Hover stops refreshing it, and it never sends which key you pressed, because every program listening to Hyprland's event socket can see its events.

Hover also adds a Hyprland window rule so its own bar and review card float and stay pinned instead of reflowing the windows it is about to control. A floating Hover window over a target blocks that click, as any covering window does. Move it aside.

## Setup on Hyprland

1. Install `grim` and `at-spi2-core` from your distribution. Arch and Omarchy: `sudo pacman -S grim at-spi2-core`.
2. Build and start Hover (below), then open **Connections → Desktop access** and turn on **Read the active window**.
3. **Accessibility.** GTK applications publish their controls by default. Chromium, Chrome, Firefox and Qt applications publish them only when the desktop's accessibility switch is on. The **Accessibility** button in Desktop setup turns it on (`org.a11y.Status.IsEnabled`). Restart those applications afterwards. Hover starts the applications it opens with accessibility requested.
4. Run `reflexdesk doctor` to see the compositor, which protocols it offers, whether the accessibility switch is on and whether a double Escape can stop a task.

If `NO_AT_BRIDGE=1` is set in your session, GTK 3 applications hide their controls. Remove it.

## Build

Arch or Omarchy:

```sh
sudo pacman -S --needed base-devel webkit2gtk-4.1 openssl libappindicator-gtk3 librsvg xdotool grim at-spi2-core
git clone https://github.com/promptadvisers/hover.git && cd hover
npm ci --ignore-scripts --no-audit --no-fund
npm run dev
```

Ubuntu or Debian:

```sh
sudo apt-get install -y build-essential pkg-config file curl \
  libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev patchelf xdg-utils grim at-spi2-core
```

Fedora: `webkit2gtk4.1-devel openssl-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel grim at-spi2-core` plus the C development group.

Node.js 24 and Rust 1.95 or newer are required, as on every platform.

To check a build without a desktop session, from the repository root on any machine with Docker:

```sh
scripts/linux-container-check.sh
```

It builds, lints and tests in an Ubuntu 24.04 container and starts the interface under a virtual display. If the window is blank on your machine, try `WEBKIT_DISABLE_COMPOSITING_MODE=1` and `WEBKIT_DISABLE_DMABUF_RENDERER=1`.

## Wayland shortcuts

For the default profile, bind the path to your built executable with `--toggle` to show the bar or hide it when focused and idle, or `--console` to open the console. For example, if the binary is on your PATH, use `reflexdesk --toggle`. The first invocation starts Hover. An isolated profile uses its own lock and does not forward commands.

Hover skips global shortcut registration on Wayland and asks the compositor to handle dragging. The widget requests its own size without reading global coordinates. Placement and tiling remain up to your compositor. In a disposable Ubuntu 24.04 arm64 container running Weston, the widget reported ready, requested its welcome size and responded to repeated launches with `--toggle`. The console opened with `--console`. Dragging, physical displays and Hyprland placement still need testing.

## Checking desktop control yourself

`examples/linux_check.rs` drives a GTK fixture window (`scripts/linux-fixture-window.py`, needs Python GObject) through the real adapter and checks what the fixture received. It moves the pointer and focus, so run it inside a nested Hyprland on a spare output rather than the session you are using:

```sh
hyprctl output create headless HOVERTEST
# Put a workspace on HOVERTEST far from your other monitors, then start a
# nested Hyprland there with a minimal config and point the check at it:
WAYLAND_DISPLAY=wayland-2 HYPRLAND_INSTANCE_SIGNATURE=<nested instance> \
  HOVER_DATA_DIR=/tmp/hover-linux cargo run --example linux_check -- ../scripts/linux-fixture-window.py
```

`hyprctl instances` lists the nested instance and its socket. Remove the output afterwards with `hyprctl output remove HOVERTEST`.

## Known limits

- Only Hyprland is supported. Sway has the same protocols and an IPC that could replace Hyprland's; GNOME and KDE offer neither virtual input protocol to ordinary applications and need the RemoteDesktop portal.
- Hyprland does not report stacking order, so Hover assumes any floating window can be above a tiled target, and that any pinned window can be above a floating one. That can refuse a click a person could make.
- Hyprland applies its key bindings to virtual keyboards too. A Hover shortcut such as Alt+Left also triggers a Hyprland binding on the same keys.
- Without a readable physical keymap Hover assumes your main keyboard's layout as Hyprland reports it.
- While Hover is typing or pressing keys, other keys you press do not pause it, because Hyprland does not say which keyboard a key came from. Moving the mouse and a double Escape still work during typing.
- The double Escape stop watches the key in the Escape position. If you remapped Escape to another key, use Stop in Hover instead.
- Hover opens only applications that have a desktop entry, never a bare program on `PATH`.
- There is no OCR on Linux. Applications that publish no controls are offered as a grid over the window image.

Contributions are welcome. Start from `Host` in `src-rust/src/platform/linux/mod.rs`: turn a capability on only when its adapter and a test exist.
