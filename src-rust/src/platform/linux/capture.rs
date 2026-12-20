//! Window pixels through `grim`, which uses the compositor's screencopy
//! protocol. Wayland gives ordinary clients no other way to read the screen.
use crate::model::Rect;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{codecs::jpeg::JpegEncoder, RgbImage};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) struct Picture {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Decodes the binary PPM (`P6`, 8-bit) that `grim -t ppm` writes.
pub(super) fn ppm(data: &[u8]) -> Result<Picture> {
    let mut fields = Vec::with_capacity(4);
    let mut at = 0;
    while fields.len() < 4 {
        while at < data.len() && (data[at].is_ascii_whitespace() || data[at] == b'#') {
            if data[at] == b'#' {
                while at < data.len() && data[at] != b'\n' {
                    at += 1;
                }
            } else {
                at += 1;
            }
        }
        let start = at;
        while at < data.len() && !data[at].is_ascii_whitespace() {
            at += 1;
        }
        ensure!(start < at, "Truncated image header");
        fields.push(std::str::from_utf8(&data[start..at])?.to_owned());
    }
    ensure!(fields[0] == "P6", "Unexpected image format");
    let width: u32 = fields[1].parse()?;
    let height: u32 = fields[2].parse()?;
    ensure!(fields[3] == "255", "Unexpected image depth");
    let body = &data[(at + 1).min(data.len())..];
    let size = width as usize * height as usize * 3;
    ensure!(
        width > 0 && height > 0 && body.len() >= size,
        "Truncated image"
    );
    Ok(Picture {
        rgb: body[..size].to_vec(),
        width,
        height,
    })
}

/// Copies an area of the layout, in logical pixels. A scaled display gives
/// more pixels than logical size; the encoder shrinks the result anyway.
pub(super) fn grab(area: Rect) -> Result<Picture> {
    ensure!(area.valid(), "Nothing to capture");
    let geometry = format!(
        "{},{} {}x{}",
        area.x.round() as i64,
        area.y.round() as i64,
        area.w.round() as i64,
        area.h.round() as i64
    );
    let mut child = Command::new("grim")
        .args(["-t", "ppm", "-g", &geometry, "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Screen capture on Linux needs grim. Install it from your distribution.")?;
    let mut out = Vec::new();
    let mut stdout = child.stdout.take().context("No capture output")?;
    let reader = std::thread::spawn(move || {
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Screen capture timed out");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = reader.join().unwrap_or_default();
    ensure!(status.success(), "The compositor refused screen capture");
    ppm(&out)
}

pub(super) fn jpeg(p: &Picture) -> Result<String> {
    let rgb = RgbImage::from_raw(p.width, p.height, p.rgb.clone()).context("Invalid capture")?;
    let small = image::DynamicImage::ImageRgb8(rgb).thumbnail(1024, 1024);
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 65).encode_image(&small)?;
    Ok(STANDARD.encode(buf))
}

pub(super) fn available() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("grim").is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ppm_grim_writes() {
        let mut data = b"P6\n# grim\n2 1\n255\n".to_vec();
        data.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
        let p = ppm(&data).unwrap();
        assert_eq!((p.width, p.height), (2, 1));
        assert_eq!(p.rgb, vec![255, 0, 0, 0, 0, 255]);
        assert!(jpeg(&p).is_ok_and(|s| !s.is_empty()));
    }

    #[test]
    fn refuses_truncated_or_foreign_images() {
        assert!(ppm(b"P6\n2 1\n255\n\x01\x02").is_err());
        assert!(ppm(b"P3\n1 1\n255\n0 0 0").is_err());
        assert!(ppm(b"P6\n1 1\n65535\n\0\0\0\0\0\0").is_err());
        assert!(ppm(b"").is_err());
    }
}
