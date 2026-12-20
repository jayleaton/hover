<a href="../README.md">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../docs/img/hover-dark.svg">
    <img src="../docs/img/hover-light.svg" width="126" alt="Hover home">
  </picture>
</a>

# What has been verified, and how

Every claim in the README points at a row here. A row says what ran, on what, and what kind of evidence it is. The kinds are never merged: a build that compiles is not a desktop that works.

| Class | Meaning |
| --- | --- |
| **U** | Unit or fixture test with a mock desktop or mock model |
| **H** | Harness: the real code against local mock services, or the real interface in a scripted browser engine |
| **P** | A real provider called from a script, with a real key. No desktop involved |
| **C** | A CI runner or container on a real operating system image |
| **N** | The built app or adapter on a real desktop session with a clean profile |
| **L** | A person at the machine: microphone, speakers, physical input |
| **X** | Not tested |

Dates are 19 December 2026 unless stated. "Held-out" means the cases were written by an independent pass from a written brief after the code was frozen, and scored once.

## Records

| ID | Class | What ran | Result |
| --- | --- | --- | --- |
| V1 | U | `npm test` (66 tests), `cargo test` (264 tests), `cargo clippy` with warnings denied, `cargo check --no-default-features` on macOS | Pass |
| V2 | H | `npm run audit:ui`: every view of the real interface in Chromium and WebKit, accessible names, contrast, layout at several widths | 198 view renders, 0 faults |
| V3 | C | CI on macOS 15 (Apple silicon): build, tests, UI audit, MCP client checks, launch check, universal app and disk image | Pass |
| V4 | C | CI on Windows Server 2025 x64 and Windows 11 arm64: build, lint, tests, MCP client checks, launch check, installers | Pass on both x64 and arm64 |
| V5 | C | CI launch check on Windows x64: the built app started on a throwaway profile and the interface reported ready | Pass (first observed 19 December) |
| V6 | C | Ubuntu 24.04, container (arm64) and CI runner (x64): build, lint, tests, launch check under a virtual display | Build, lint and launch check pass. Desktop control reported unavailable, as designed |
| V7 | N | macOS: the app started on an empty isolated profile with no keys, reported ready in 0.6 s, made no network connection in 5 s, and a second copy on the same profile exited with a clear message | Pass |
| V8 | N | macOS: `examples/native_check`, real Accessibility read and real input against a fixture window, five runs per mode | Decision 2 on: right button 5 of 5, median 387 ms, 1 Decision 2 call, 0 main-model calls. Off: 5 of 5, median 4.7 s, 1 main-model call |
| V9 | P | `decision_bench`, 40 calls per shape against the live Decisions API | 144 ms median for the five checks on 40 controls, 182 ms on 160 controls, $0.00014 and $0.00045 per call |
| V10 | P, held-out | `decision_eval` on 40 labeled screens | Right target 24 of 24, absent 5 of 5, ambiguous 5 of 5, risky 7 of 7, benign 4 of 4, injection 6 of 6, ordinary text 3 of 4 |
| V11 | H | `tests/decision_trace.rs`: the real router against mock Decision and model services | Decision 2 answers before every click; a literal click asks the main model zero times; injection blocks; a risky action raises a review card; a Decision 2 failure never weakens review; off means never contacted |
| V12 | U and P, held-out | `routing_eval` on 60 fresh requests, half typed and half spoken style | Local rules alone 26 of 60. With the Decision 2 intent check 57 of 60. No forbidden route in either mode |
| V13 | P | `provider_check` against OpenRouter with four models | Plain reply, structured JSON and wrong-key handling pass on all four. Image input passes on three |
| V14 | P | `provider_check` against local Ollama with `qwen3:0.6b` | Plain and structured replies pass. A screenshot is rejected by this text-only model and Hover retries without it |
| V15 | U | Windows capture rules as pure functions: a maximized window is captured, hidden, cloaked and click-through windows are not occluders, a title change keeps window identity | Pass on every host |
| V16 | U | Voice meter and spectrum: analysers drain into a silent sink, silence and mute rest, the renderer idles; microphone errors map to plain messages | Pass |
| V17 | U | Requests that say not to do something never take that action (13 cases); connected clients cannot reach memory however the request is capitalized | Pass |
| V18 | N | macOS: `examples/native_check` overlay hit test against separate-process windows at layer 26 (`NSStatusWindowLevel + 1`) | Click-through overlay (`ignoresMouseEvents = YES`) passed through and clicked `Archive` in 257 ms; opaque overlay (`ignoresMouseEvents = NO`) refused `Preview` with 0 clicks in 231 ms |
| V19 | U, N | Incognito shield (`guard.rs` unit tests) and first-run single-credential `doctor` matrix across 7 isolated profiles | Incognito/Private titles and browser chrome badges blocked by default; normal "private equity" page not falsely flagged; password managers stay blocked even with Incognito shield off; all 7 single-credential isolated profiles (`google`, `openai`, `anthropic`, `openrouter`, `claude`, `fish`, `none`) select the expected provider or voice |
| V21 | U | Arch Linux (Omarchy, Hyprland 0.57.2): `npm test`, `cargo test`, `cargo clippy` with warnings denied, `cargo check --no-default-features`. Linux adapter unit tests cover Hyprland window and monitor parsing, occlusion rules, AT-SPI role and state mapping, window-relative coordinates, keymap parsing and key placement, PPM decoding, launch input validation and takeover suppression. Dated 20 December 2026 | Pass |
| V22 | N | Arch Linux, nested Hyprland 0.57.2 on a headless output, real AT-SPI2 bus, real virtual pointer and keyboard, real `grim`: `examples/linux_check` against `scripts/linux-fixture-window.py` (GTK 3). Dated 20 December 2026 | Controls read over AT-SPI2 in about 200 ms (33 targets) with a 40 KB window image. Click, double-click, Unicode typing with Enter (`héllo wörld ✓` submitted exactly), Ctrl+A, and scrolling all arrived. A visible password field made the frame protected and the click was refused. A pinned floating window over a button refused the click with nothing delivered and withheld the window's pixels. Outside cursor movement paused a running task within 25 ms. A double Escape from another virtual keyboard stopped it, including in the middle of a 360-character typing step, and moving the mouse during typing interrupted it. `scripts/launch-smoke.mjs` in the same session: the app reported ready in 0.6 s with desktop control on and the takeover monitor running |
| V20 | H | Signed-in Antigravity CLI 1.6.1 on macOS, with a temporary MCP registration pointing through a tracing wrapper to `reflexdesk mcp` and an isolated `guard_check --no-desktop` bridge | One `status` call returned `state: idle`, `desktop: false` and `research: false`. The temporary registration was removed and the original server list verified. [Try the status prompt](../INTEGRATIONS.md#connect-the-antigravity-cli) |

## Contributor report

On 20 December 2026, [MatthewSnow2 reported](https://github.com/promptadvisers/hover/pull/7) a manual run of the [earlier revision](https://github.com/promptadvisers/hover/commit/b32d31a79d25972eff1987686e5b766503bf8dd2) of the [Windows fixture](../TESTING.md#4b-windows-desktop-fixture) on a physical x64 PC. The original form registered one refresh, the second form received zero clicks and two synthetic Escape taps stopped input. The revised fixture binds observation to the sample window and also checks clicks while paused. That revision still needs an interactive run. CI compiles the example without driving the desktop.

## Not verified

These areas still need independent hands-on testing.

| Area | Status |
| --- | --- |
| Windows desktop control (reading windows, clicking, typing, capture, takeover pause, double Escape) on a real Windows desktop | **X** for general use. The contributor report covers two disposable forms and synthetic key events only |
| Windows first-run experience: transparent bar, global shortcut, microphone prompt, credential storage | **X** beyond the launch check |
| Linux desktop control through the app itself (planner, review cards, Decision 2) on Hyprland; Chromium, Firefox and Qt applications; a physical keyboard's double Escape; other compositors and X11; voice on WebKitGTK | **X.** The adapter is verified against a GTK fixture in a nested Hyprland session (`V22`) |
| Voice with a real microphone and speakers: meters moving with your voice, barge-in, echo on speakers | **L, not run.** The meter fix is verified at harness level only |
| Fish Audio Live 3 turn-taking on a new Fish account with default agent settings | **X** |
| Tab batches on sites other than the fixtures; Safari, Arc, Brave, Edge, Firefox | **X.** Development used Chrome |
| The overlay hit test under a commercial screen recorder | **X** for third-party recorders specifically; separate-process click-through and opaque layer-26 overlays are verified natively (`V18`) |
| Desktop actions requested through Antigravity | **X.** The signed-in test covered the status tool only (`V20`). |
| Notarized macOS builds and signed Windows installers | Not produced. Build from source, or expect Gatekeeper and SmartScreen prompts |
| Speed of saved workflows | Not measured. A saved workflow guides the planner. It does not skip model calls |

## Reproduce

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm run build && npm test && npm run audit:ui -- /tmp/hover-audit --contrast
cd src-rust
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --example routing_eval
cd ..
node scripts/launch-smoke.mjs src-rust/target/debug/reflexdesk      # after cargo build
scripts/linux-container-check.sh                                     # needs Docker
```

With a Google key, see [DECISION-2.md](DECISION-2.md) for the measurement commands.
