//! Render the local pairing payload as pixels, never arbitrary daemon SVG.
use super::*;
use qrcode::{Color as Module, QrCode};
use rune_ui::Pixels;
use saturn_client::Pairing;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(90);

#[derive(Default)]
pub(super) struct Panel {
    key: String,
    code: Option<Code>,
    sequence: u64,
    busy: bool,
    copied: bool,
}
struct Code {
    link: String,
    pixels: Pixels,
    address: String,
    local_only: bool,
    expires: Instant,
}

fn raster(payload: &str) -> Result<(u32, Vec<u8>), String> {
    let qr = QrCode::new(payload.as_bytes()).map_err(|_| "Pairing link too large.")?;
    const QUIET: usize = 4;
    let size = qr.width() + 2 * QUIET;
    let scale = (440 / size).max(1);
    let n = size * scale;
    let mut bytes = vec![255u8; n * n * 4];
    for y in 0..qr.width() {
        for x in 0..qr.width() {
            if qr[(x, y)] == Module::Dark {
                for dy in 0..scale {
                    let start = ((y + QUIET) * scale + dy) * n + (x + QUIET) * scale;
                    for p in start..start + scale {
                        bytes[4 * p..4 * p + 3].fill(0);
                    }
                }
            }
        }
    }
    Ok((n as u32, bytes))
}

fn decode(data: Value) -> Result<Code, String> {
    let link = data["link"].as_str().ok_or("Missing pairing payload.")?;
    let pairing = Pairing::parse_link(link).map_err(|_| "Invalid pairing payload.")?;
    let (side, rgba) = raster(link)?;
    let pixels = Pixels::new();
    pixels.set(side, side, rgba);
    Ok(Code {
        link: link.into(),
        pixels,
        address: machines::endpoint(pairing.endpoint()),
        local_only: data["localOnly"] == true,
        expires: Instant::now() + LIFETIME,
    })
}

fn choose(s: &mut State, key: &str) {
    s.environments.errors.remove("pair");
    let sequence = s.environments.pair.sequence.wrapping_add(1);
    s.environments.pair = Panel {
        key: key.into(),
        sequence,
        ..Default::default()
    };
}
pub(super) fn reset(s: &mut State, key: &str) {
    if s.environments.pair.key == key {
        choose(s, "");
    }
}
pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let panel = &s.environments.pair;
    let Some(code) = &panel.code else {
        return false;
    };
    if code.expires > Instant::now() {
        tx.wake_after(code.expires.saturating_duration_since(Instant::now()));
        return false;
    }
    let key = panel.key.clone();
    choose(s, &key);
    true
}
fn show(s: &mut State, tx: &mut Tx) {
    let panel = &mut s.environments.pair;
    if s.sample || panel.busy {
        return;
    }
    let key = panel.key.clone();
    if panel.code.is_some() {
        return choose(s, &key);
    }
    panel.busy = true;
    let sequence = panel.sequence;
    request(s, &key, "pair.link", json!({}), move |s, r, tx| {
        let panel = &mut s.environments.pair;
        if panel.sequence != sequence {
            return;
        }
        panel.busy = false;
        match r
            .map_err(|_| "Unable to request a pairing code.".to_owned())
            .and_then(decode)
        {
            Ok(code) => {
                panel.code = Some(code);
                tx.wake_after(LIFETIME);
            }
            Err(error) => {
                s.environments.errors.insert("pair".into(), error);
            }
        }
    });
    tx.request_poll();
}

pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let panel = &s.environments.pair;
    let mut choices = row().w_full().gap(6.).flex_wrap();
    for (i, m) in s.machines.iter().filter(|m| m.online).enumerate() {
        let key = m.key.clone();
        choices = choices.child(
            pill(format!("pair-host-{i}"), &m.name, t, panel.key == key, true)
                .on_press(move |s: &mut State| choose(s, &key)),
        );
    }
    let mut body=col().w_full().gap(11.)
        .child(title("Pair a phone",t))
        .child(intro("Scan this code in Saturn on your phone. The code includes a daemon token and grants full access to the machine. Keep it private.",t)).child(choices);
    if let Some(code) = &panel.code {
        if code.local_only {
            body=body.child(label("This address is only reachable on the selected machine. Change the daemon’s listening address before pairing.",12.,500.,t.waiting).wrap());
        }
        body = body.child(
            col()
                .w_full()
                .gap(6.)
                .items_center()
                .child(
                    el().key("pair-qr")
                        .label("Pairing QR code")
                        .size(225., 225.)
                        .pixels(&code.pixels),
                )
                .child(mono(&code.address, 12., t.muted).truncate())
                .child(intro("Hides after 90 seconds. The token stays valid.", t))
                .child(
                    pill(
                        "pair-copy",
                        if panel.copied {
                            "Link copied"
                        } else {
                            "Copy link"
                        },
                        t,
                        false,
                        true,
                    )
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        if let Some(code) = &s.environments.pair.code {
                            let _ = tx.copy_secret(code.link.clone(), Duration::from_secs(60));
                            s.environments.pair.copied = true;
                        }
                    }),
                ),
        );
    }
    let mut actions = row().w_full().center_y().gap(8.);
    if s.sample {
        actions = actions.child(intro("Connect to a live daemon to pair a phone.", t));
    } else if panel.busy {
        actions = actions.child(intro("Requesting code…", t));
    } else if s.machines.iter().any(|m| m.key == panel.key && m.online) {
        actions = actions.child(
            pill(
                "pair-show",
                if panel.code.is_some() {
                    "Hide"
                } else {
                    "Show code"
                },
                t,
                false,
                false,
            )
            .on_press(show),
        );
    } else {
        actions = actions.child(intro("No machine connected.", t));
    }
    body.child(actions.child(spring()).child(done(t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raster_has_white_quiet_zone_and_dark_finder() {
        let payload = "saturn://pair?url=ws%3A%2F%2Fdev&token=example";
        let (n, data) = raster(payload).unwrap();
        let n = n as usize;
        assert_eq!(data.len(), 4 * n * n);
        let unit = n / (QrCode::new(payload).unwrap().width() + 8);
        assert!(data[..4 * unit * n * 4].iter().all(|v| *v == 255));
        assert_eq!(&data[4 * 4 * unit * (n + 1)..][..4], &[0, 0, 0, 255]);
        assert!(decode(json!({"link":"foreign://unknown","svg":"<svg/>"})).is_err());
    }
}
