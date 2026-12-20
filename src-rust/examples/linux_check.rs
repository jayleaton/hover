//! Real desktop control against a safe GTK fixture window on Hyprland.
//! Linux only. Run it inside a nested or spare Hyprland session so the
//! pointer and focus it moves are not the ones you are using:
//!
//!   HOVER_DATA_DIR=/tmp/hover-linux cargo run --example linux_check -- scripts/linux-fixture-window.py
//!
//! It reads the fixture's controls, clicks, double-clicks, types Unicode text
//! and submits it, sends a shortcut, scrolls, and then proves the safety
//! paths: a password field marks the frame protected, a floating window over
//! a button blocks the click, outside pointer movement pauses the task, and
//! a double Escape stops it. Each step checks what the fixture really got.
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This check drives a Linux fixture window on Hyprland.");
}

#[cfg(target_os = "linux")]
fn main() {
    if let Err(error) = check() {
        eprintln!("FAIL {error:#}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
fn check() -> anyhow::Result<()> {
    use anyhow::{bail, ensure, Context};
    use reflexdesk::{
        guard::Interlock,
        model::{Action, Frame, Gesture, Rect, Target},
        platform::{capabilities, host_report, validate, DesktopDriver, Native},
    };
    use serde_json::Value;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        sync::{mpsc, Arc},
        time::{Duration, Instant},
    };

    let script = std::env::args()
        .nth(1)
        .context("Pass the fixture script path")?;
    let hyprctl = |args: &[&str]| -> anyhow::Result<String> {
        let out = Command::new("hyprctl").args(args).output()?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let spawn = |extra: &[&str]| -> anyhow::Result<(Child, mpsc::Receiver<Value>)> {
        let mut child = Command::new("python3")
            .arg(&script)
            .args(extra)
            .env_remove("NO_AT_BRIDGE")
            .stdout(Stdio::piped())
            .spawn()
            .context("Could not start the fixture")?;
        let out = child.stdout.take().context("No fixture output")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                eprintln!("  fixture: {line}");
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        Ok((child, rx))
    };
    let expect =
        |rx: &mpsc::Receiver<Value>, key: &str, timeout: Duration| -> anyhow::Result<Value> {
            let end = Instant::now() + timeout;
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(v) if v.get(key).is_some() => return Ok(v[key].clone()),
                    Ok(_) => continue,
                    Err(_) => break,
                }
            }
            bail!("the fixture never reported {key:?}")
        };
    let drain = |rx: &mpsc::Receiver<Value>| while rx.try_recv().is_ok() {};

    println!("host {}", host_report());
    println!("supports {}", serde_json::to_string(&capabilities())?);
    let device = Arc::new(Native);
    let lock = Arc::new(Interlock::default());
    device.monitor(lock.clone())?;
    let (mut fixture, events) = spawn(&[])?;
    expect(&events, "ready", Duration::from_secs(10))?;
    std::thread::sleep(Duration::from_millis(500));
    println!("permissions {:?}", device.permissions());
    device.require_control()?;

    let find = |f: &Frame, label: &str| -> anyhow::Result<Target> {
        f.targets
            .iter()
            .find(|t| t.label == label)
            .cloned()
            .with_context(|| format!("no {label:?} target"))
    };
    let started = Instant::now();
    let frame = device.observe(true)?;
    println!(
        "observe {} ms: source {:?}, window {:?} {:?}, {} targets, {} spans, jpeg {} bytes, restricted {}",
        started.elapsed().as_millis(),
        frame.source,
        frame.window.app,
        frame.window.bounds,
        frame.targets.len(),
        frame.spans.len(),
        frame.jpeg.len(),
        frame.restricted
    );
    ensure!(
        frame.window.title == "Hover Fixture",
        "wrong window {:?}",
        frame.window.title
    );
    ensure!(
        frame.source.starts_with("AT-SPI"),
        "controls were not read: {}",
        frame.source
    );
    ensure!(!frame.jpeg.is_empty(), "no pixels");
    for label in ["Refresh", "Export", "Archive", "Preview", "Note", "Item 1"] {
        let t = find(&frame, label)?;
        println!("  target {label:?} {} at {:?}", t.role, t.rect);
    }

    let run = |frame: &Frame, target: &Target, gesture: Gesture| -> anyhow::Result<()> {
        let ticket = lock.begin().context("the interlock is busy")?;
        let action = Action {
            target: target.clone(),
            gesture,
        };
        let result = validate(frame, &action, &lock, ticket)
            .and_then(|_| device.dispatch(&frame.window, &action, &lock, ticket));
        lock.stop();
        result
    };

    run(&frame, &find(&frame, "Export")?, Gesture::Click)?;
    ensure!(
        expect(&events, "clicked", Duration::from_secs(2))? == "Export",
        "wrong button"
    );
    println!("PASS click Export");

    run(&frame, &find(&frame, "Refresh")?, Gesture::Double)?;
    expect(&events, "clicked", Duration::from_secs(2))?;
    ensure!(
        expect(&events, "clicked", Duration::from_secs(2))? == "Refresh",
        "second click missing"
    );
    println!("PASS double click Refresh");

    let text = "Hover on Hyprland: héllo wörld ✓";
    run(
        &frame,
        &find(&frame, "Note")?,
        Gesture::Type {
            text: text.into(),
            submit: true,
        },
    )?;
    let submitted = expect(&events, "submitted", Duration::from_secs(4))?;
    ensure!(submitted == text, "typed {submitted:?}");
    println!("PASS typed and submitted {submitted}");

    drain(&events);
    run(
        &frame,
        &find(&frame, "Note")?,
        Gesture::Shortcut {
            key: "select_all".into(),
        },
    )?;
    let key = expect(&events, "key", Duration::from_secs(2))?;
    ensure!(key == "ctrl+a", "shortcut arrived as {key:?}");
    println!("PASS shortcut select_all arrived as {key}");

    // A double Escape in the middle of Hover's own typing still stops it.
    let long: String = "slow typing ".repeat(30);
    let note = find(&frame, "Note")?;
    let before = lock.emergencies();
    let typed = std::thread::scope(|s| {
        let typing = s.spawn(|| {
            run(
                &frame,
                &note,
                Gesture::Type {
                    text: long.clone(),
                    submit: false,
                },
            )
        });
        std::thread::sleep(Duration::from_millis(500));
        let _ = Command::new("wtype")
            .args(["-k", "Escape", "-s", "120", "-k", "Escape"])
            .status();
        typing
            .join()
            .map_err(|_| anyhow::anyhow!("typing thread panicked"))
    })?;
    ensure!(
        typed.is_err() && lock.emergencies() > before,
        "double Escape did not interrupt typing"
    );
    println!(
        "PASS double Escape interrupted typing: {}",
        typed.unwrap_err()
    );

    // Moving the mouse in the middle of Hover's typing pauses it.
    let typed = std::thread::scope(|s| {
        let typing = s.spawn(|| {
            run(
                &frame,
                &note,
                Gesture::Type {
                    text: long.clone(),
                    submit: false,
                },
            )
        });
        std::thread::sleep(Duration::from_millis(500));
        let _ = hyprctl(&["eval", "hl.dispatch(hl.dsp.cursor.move({x=600,y=500}))"]);
        typing
            .join()
            .map_err(|_| anyhow::anyhow!("typing thread panicked"))
    })?;
    ensure!(typed.is_err(), "mouse movement did not interrupt typing");
    println!(
        "PASS mouse movement interrupted typing: {}",
        typed.unwrap_err()
    );

    run(
        &frame,
        &find(&frame, "Item 1")?,
        Gesture::Scroll { lines: -3 },
    )?;
    let scrolled = expect(&events, "scrolled", Duration::from_secs(2))?;
    ensure!(scrolled.as_f64().unwrap_or(0.) > 0., "did not scroll");
    println!("PASS scrolled the list to {scrolled}");

    // A password field anywhere in view protects the frame.
    Command::new("wtype")
        .args(["-M", "ctrl", "p", "-m", "ctrl"])
        .status()?;
    std::thread::sleep(Duration::from_millis(400));
    let secret = device.observe(false)?;
    ensure!(
        secret.restricted,
        "a visible password field did not protect the frame"
    );
    let blocked = run(&secret, &find(&secret, "Export")?, Gesture::Click);
    ensure!(blocked.is_err(), "acted on a protected frame");
    println!(
        "PASS password field protects the frame: {}",
        blocked.unwrap_err()
    );
    fixture.kill()?;
    let _ = fixture.wait();

    // A floating window over a button blocks the click, and nothing arrives.
    let (mut fixture, events) = spawn(&[])?;
    expect(&events, "ready", Duration::from_secs(10))?;
    hyprctl(&[
        "eval",
        r#"hl.window_rule({name="hover-check-overlay", match={title="^Hover Overlay$"}, float=true, size="300 200", move="400 30"})"#,
    ])?;
    let (mut overlay, overlay_events) = spawn(&["--overlay"])?;
    expect(&overlay_events, "overlay_ready", Duration::from_secs(10))?;
    std::thread::sleep(Duration::from_millis(300));
    let fixture_address = hyprctl(&["-j", "clients"])?;
    let clients: Value = serde_json::from_str(&fixture_address)?;
    let address = clients
        .as_array()
        .and_then(|a| a.iter().find(|c| c["title"] == "Hover Fixture"))
        .and_then(|c| c["address"].as_str())
        .context("fixture not listed")?
        .to_owned();
    hyprctl(&[
        "eval",
        &format!("hl.dispatch(hl.dsp.focus({{window=\"address:{address}\"}}))"),
    ])?;
    std::thread::sleep(Duration::from_millis(300));
    let covered = device.observe(false)?;
    ensure!(
        covered.window.title == "Hover Fixture",
        "the fixture is not in front"
    );
    let export = find(&covered, "Export")?;
    let refused = run(&covered, &export, Gesture::Click);
    ensure!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains("covered")),
        "covered click was not refused: {refused:?}"
    );
    ensure!(
        expect(&events, "clicked", Duration::from_millis(600)).is_err(),
        "a covered click arrived"
    );
    println!("PASS covered button refused: {}", refused.unwrap_err());
    let pixels = device.observe(true)?;
    ensure!(
        pixels.jpeg.is_empty() && pixels.source.contains("withheld"),
        "pixels of a covered window were captured"
    );
    println!("PASS covered window pixels withheld: {}", pixels.source);
    overlay.kill()?;
    let _ = overlay.wait();
    std::thread::sleep(Duration::from_millis(300));

    // Pointer movement Hover did not make pauses the task.
    let ticket = lock.begin().context("the interlock is busy")?;
    let (cx, cy) = Rect {
        ..covered.window.bounds
    }
    .center();
    hyprctl(&[
        "eval",
        &format!(
            "hl.dispatch(hl.dsp.cursor.move({{x={},y={}}}))",
            cx as i64 + 40,
            cy as i64 + 20
        ),
    ])?;
    let paused = Instant::now();
    while lock.live(ticket) && paused.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(5));
    }
    ensure!(
        lock.state() == "paused",
        "outside pointer movement left the task {}",
        lock.state()
    );
    println!(
        "PASS outside pointer movement paused in {} ms",
        paused.elapsed().as_millis()
    );
    lock.stop();

    // A double Escape from another keyboard stops the task.
    let ticket = lock.begin().context("the interlock is busy")?;
    let before = lock.emergencies();
    let stopped = Instant::now();
    Command::new("wtype")
        .args(["-k", "Escape", "-s", "120", "-k", "Escape"])
        .status()?;
    while lock.emergencies() == before && stopped.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    ensure!(
        lock.emergencies() > before && !lock.live(ticket),
        "double Escape did not stop the task"
    );
    println!(
        "PASS double Escape (120 ms apart) stopped the task {} ms after the first",
        stopped.elapsed().as_millis()
    );

    let info = device.launch_info_auto()?;
    println!(
        "launch info app {:?} pid {} (title withheld for non-browsers: {})",
        info.app,
        info.pid,
        info.title.is_empty()
    );
    fixture.kill()?;
    let _ = fixture.wait();
    println!("ALL PASS");
    Ok(())
}
