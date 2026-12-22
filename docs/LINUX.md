<a href="../README.md">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../docs/img/hover-dark.svg">
    <img src="../docs/img/hover-light.svg" width="126" alt="Hover home">
  </picture>
</a>

# Hover on Linux

Linux is a preview. Hover can start on X11 and Wayland. Desktop control is available only when you enable the Hyprland preview. The contributor tested a GTK fixture on nested Hyprland. The integration check used individual components on headless Sway. See [V21, V22 and V23](VERIFICATION.md) for the limits of those checks.

## Install

Linux packages are for x64 and need glibc 2.39 or later, as in Ubuntu 24.04. If a release has no Linux files, build them with `scripts/build-linux-package.sh`.

- **AppImage** · Download `Hover-<version>-x86_64.AppImage`. In your file manager, open its properties and allow it to run as a program. Click it to start Hover. The equivalent command is `chmod +x Hover-*.AppImage`.
- **Ubuntu 24.04 or later, and Debian 13 or later** · Download `Hover-<version>-amd64.deb`, open it with your software installer and choose Install, or run `sudo apt install ./Hover-*-amd64.deb`. Hover appears in your app launcher and as the `hover` command.

Compare the file with `SHA256SUMS` from the same release before opening it. Where this guide runs `reflexdesk`, use `hover` or the path to the AppImage.

## Setup on Hyprland

1. Use Hyprland 0.55 or later with Lua support, virtual pointer and virtual keyboard protocols. Install `at-spi2-core` for accessibility and `grim` for optional window images. Follow the [build instructions](#build).
2. Quit any running instance. From the repository root, start Hover with `HOVER_HYPRLAND_CONTROL=1 npm run dev`. Set this in the launch environment. To disable the preview, quit and start again without the flag.
3. In **Connections > Desktop access**, enable **Read the active window** only if you want to share window titles and control labels with the model. Enable images separately if needed. Linux has no OCR.
4. Run `HOVER_HYPRLAND_CONTROL=1 reflexdesk doctor` with the built executable on your path. Look for the compositor, protocols, accessibility status and next step. The display session label alone cannot confirm access.
5. If an application exposes no controls, check the desktop accessibility switch and restart that application. For GTK 3, remove `NO_AT_BRIDGE=1` from the application's environment.

The preview can move the pointer and focus, click, type Unicode text, scroll, drag and send shortcuts. Use a spare session first. Hyprland can also act on those shortcuts. Keep Hover's Stop button accessible. Outside input is designed to pause a task and pressing Escape twice should stop it. The listener uses the physical Escape position. Physical takeover still needs testing.

While active, Hover subscribes to global key presses through Hyprland. Other programs listening on its event socket can see press timestamps and whether a press was Escape. Hover does not send the text or other key names through that socket. The subscription expires after roughly three seconds of inactivity.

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

Hover leaves global shortcuts and dragging to the Wayland compositor. With the preview enabled, Hover asks Hyprland to float its widget and review card. On resize, Hover tries to keep the widget's top centre steady. Reset moves it toward the top centre of the focused display. The move is skipped if the widget is ambiguous, the resize times out or a drag supersedes it.

In a disposable Ubuntu 24.04 arm64 container running Weston, the widget reported ready, requested its welcome size and responded to repeated launches with `--toggle`. The console opened with `--console`. Native dragging and placement on Hyprland still need testing.

## Menus and appearance

On Wayland the widget’s model and voice menus and the console’s execution model menu open below the control. Use the arrow keys to move, type to search, press Enter to choose or Escape to cancel. Other selectors keep their native menus.

![The Wayland model menu opens below the widget control with the current choice marked.](img/wayland-controls.png)

On Linux, open **Connections > Integrations > Appearance**, choose **Omarchy theme** and save. Hover reads the active palette only while this option is selected. It looks under `~/.local/state/omarchy/current/theme` and then `~/.config/omarchy/current/theme`. The theme directory can be a link. The individual files must be regular files.

![The Appearance panel following the Starship palette.](img/omarchy.png)

Hover reads up to 16 KiB of `colors.toml` and a 128-byte name file. If the palette is missing or invalid, Hover matches the system. If a contrast check fails, Hover switches to the built-in light or dark palette. The approval window always uses built-in colours. The screenshots above use browser fixtures. Native compositor placement still needs a desktop test.

## Checking desktop control yourself

Run this only in a disposable, empty Hyprland session with its own session bus, socket and display. The check moves the pointer, changes focus and sends real input to a GTK 3 fixture. Install Python GObject with GTK 3, `grim` and `wtype`. From the repository root run

```sh
HOVER_DATA_DIR="$(mktemp -d)" HOVER_HYPRLAND_CONTROL=1 \
  cargo run --locked --manifest-path src-rust/Cargo.toml --example linux_check -- scripts/linux-fixture-window.py
```

The fixture exercises controls, typing, protected windows, outside input and synthetic Escape. A pass leaves physical devices and the full app workflow unverified.

## What a real adapter needs

The adapter in `src-rust/src/platform/linux/` uses Hyprland IPC for window and cursor geometry, AT-SPI2 over D-Bus for controls and Wayland protocols for virtual input. It checks the following conditions.

- Before input, the stop listener must respond with a fresh identifier when armed. After idle, the first action waits for the listener to arm again. Hover matches its own key events by timestamp and Escape status. A missing acknowledgement pauses the task.
- Incomplete accessibility scans and visible password fields block input and pixels. Typing checks the focused editable field for every character. Use separate actions for control keys such as Enter.
- Before a press, Hover checks the window and pointer again. A covering window, including Hover itself, can block the action. Uncertain stacking order can cause a refusal even when the control looks visible.
- When images are requested, Hover checks the window before and after capture. A change of identity, title or geometry can cause the frame to be discarded.

## Known limits

Desktop control is unavailable on X11 and other Wayland compositors. Linux has no target highlight overlay or in-app credential store. Use the [local server instructions](../INTEGRATIONS.md#connect-a-model-server) for keys. Voice depends on WebKitGTK. The full planner and approval flow, physical input, Chromium, Firefox and Qt applications still need desktop testing.
