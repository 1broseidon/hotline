//! Operator-only Remote commands through the running desk's loopback Door.
use crate::door;
use crate::room::Room;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{process::ExitCode, time::Duration};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn outcome(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hotline: {error}");
            ExitCode::from(1)
        }
    }
}

pub fn devices(room: &Room) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let devices = door::ask(&desk, "remote.devices", json!({})).await?;
            let devices = devices
                .as_array()
                .ok_or("The desk returned an invalid device list")?;
            if devices.is_empty() {
                println!("No paired devices. Run `hotline pair` to link a phone.");
            }
            for device in devices {
                println!(
                    "{}  {}  {}",
                    field(device, "id")?,
                    field(device, "role")?,
                    field(device, "name")?.escape_default()
                );
            }
            Ok(())
        })
    }))
}

pub fn revoke(room: &Room, id: &str) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            door::ask(&desk, "remote.revoke", json!({"deviceId":id})).await?;
            println!("Device revoked.");
            Ok(())
        })
    }))
}

/// The desks this one is linked with (ADR 0003): a link is made from a
/// desktop's Settings › Desks, and either side lists and ends it.
pub fn links(room: &Room) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let links = door::ask(&desk, "desks.links", json!({})).await?;
            let links = links
                .as_array()
                .ok_or("The desk returned an invalid link list")?;
            if links.is_empty() {
                println!("Not linked with any desk. Link from a desktop's Settings › Desks.");
            }
            for link in links {
                let teammates = link["teammates"].as_array().map_or(0, Vec::len);
                println!(
                    "{}  {}  {}  {}  {teammates} teammates",
                    field(link, "deskId")?,
                    link["key"].as_str().unwrap_or("unpinned").escape_default(),
                    field(link, "state")?,
                    field(link, "name")?.escape_default(),
                );
            }
            Ok(())
        })
    }))
}

pub fn unlink(room: &Room, id: &str, shown: &str) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let key = if shown == "unpinned" { "" } else { shown };
            door::ask(&desk, "desks.unlink", json!({"deskId":id,"key":key})).await?;
            if key.is_empty() {
                println!("Old link removed on this desk only.");
            } else {
                println!("Link ended. The other desk ends it too when it hears.");
            }
            Ok(())
        })
    }))
}

/// The desk's Space as its member list has it: the desks, the phones,
/// whether the desks' teammates reach each other, and the last changes.
pub fn space_members(room: &Room) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let list = door::ask(&desk, "spaces.members", json!({})).await?;
            if list.is_null() {
                println!("This desk has no Space member list.");
                return Ok(());
            }
            let rows = |name: &str| list[name].as_array().cloned().unwrap_or_default();
            println!("{}", field(&list["space"], "name")?.escape_default());
            for row in rows("desks") {
                println!(
                    "desk   {}  {}  {}{}",
                    field(&row, "deskId")?,
                    row["kind"].as_str().unwrap_or("desk"),
                    field(&row, "name")?.escape_default(),
                    if row["self"] == true {
                        "  (this desk)"
                    } else {
                        ""
                    },
                );
            }
            for row in rows("devices") {
                println!(
                    "phone  {}  {}",
                    field(&row, "id")?,
                    field(&row, "name")?.escape_default()
                );
            }
            println!(
                "Messages between desks: {}",
                if list["comms"] == true { "on" } else { "off" }
            );
            for entry in rows("log").iter().take(10) {
                let subject = &entry["subject"];
                println!(
                    "{}  {}  {}  {}",
                    entry["ts"].as_i64().unwrap_or_default(),
                    field(entry, "signer")?.escape_default(),
                    field(entry, "type")?,
                    subject["name"]
                        .as_str()
                        .unwrap_or(field(subject, "id")?)
                        .escape_default(),
                );
            }
            Ok(())
        })
    }))
}

/// Takes this desk out of its Space, whatever the other desks say.
pub fn space_leave(room: &Room) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let space = door::ask(&desk, "spaces.status", json!({})).await?;
            if space.is_null() {
                return Err("This desk is in no Space.".into());
            }
            let id = field(&space, "id")?;
            door::ask(&desk, "spaces.leave", json!({"id": id})).await?;
            println!("This desk left its Space. Its teammates and their history stay.");
            Ok(())
        })
    }))
}

/// Removes a desk or a phone from the whole Space. A server is refused by
/// its own desk: only a desktop of the Space removes.
pub fn space_remove(room: &Room, id: &str, compromised: bool) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let params = json!({"id": id, "compromised": compromised});
            door::ask(&desk, "spaces.remove", params).await?;
            println!("Removed from the Space. Other desks drop it as they hear.");
            Ok(())
        })
    }))
}

/// `role` is the grant the invitation makes: owner, companion or relay, or
/// none for the one the server usually makes. `kind` is `desktop` for a
/// desktop's invitation, which the person here confirms by typing the code
/// the desktop shows.
pub fn pair(
    room: &Room,
    role: Option<&str>,
    kind: Option<&str>,
    json: bool,
    link: bool,
) -> ExitCode {
    outcome(door::runtime().and_then(|runtime| {
        runtime.block_on(async {
            let desk = door::running(room)?;
            let url = format!("ws://127.0.0.1:{}/ws?token={}", desk.port, desk.token);
            let (mut socket, _) = tokio::time::timeout(
                Duration::from_secs(5),
                tokio_tungstenite::connect_async(url),
            )
            .await
            .map_err(|_| "The desk did not answer")?
            .map_err(|_| "The desk refused the connection")?;
            // One socket owns the invitation until this command exits. Disconnect
            // also closes the window, including when SSH or this process dies.
            let mut serial = 0;
            let mut asked = json!({"role":role});
            if let Some(kind) = kind.or(qr_kind(role, json, link, &desk.capabilities)) {
                asked["kind"] = json!(kind);
            }
            let invitation = ask(&mut socket, &mut serial, asked).await?;
            let id = field(&invitation, "id")?.to_owned();
            if json {
                println!(
                    "{}",
                    invitation
                        .get("payload")
                        .ok_or("The desk does not support JSON pairing; update it first.")?
                );
            } else if link {
                println!("{}", field(&invitation, "link")?);
            } else {
                print_invitation(&invitation)?;
            }
            use std::io::Write;
            std::io::stdout().flush().map_err(|e| e.to_string())?;
            let result = wait_for_phone(&mut socket, &mut serial, &invitation, &id).await;
            let _ = ask(&mut socket, &mut serial, json!({"id":id,"cancel":true})).await;
            let _ = socket.close(None).await;
            result
        })
    }))
}

/// The kind a QR's invitation is made for when none is named (task-606,
/// version floor, review N1): only a phone scans a QR, so it is a phone's,
/// and its grant is seated as one. `--link` and `--json` stay without a
/// kind: they are how a window from before 0.53 pairs with this desk and is
/// seated as the owner it was. A relay's has no kind, nor has a server's
/// that runs only a relay, whose usual grant is a relay's (`capabilities`
/// empty is a door from before the choice, which ran agents).
fn qr_kind(
    role: Option<&str>,
    json: bool,
    link: bool,
    capabilities: &[String],
) -> Option<&'static str> {
    let agents = capabilities.is_empty() || capabilities.iter().any(|name| name == "agents");
    (!json && !link && role != Some("relay") && agents).then_some("phone")
}

fn print_invitation(invitation: &Value) -> Result<(), String> {
    let url = field(invitation, "url")?;
    let role = invitation["payload"]["role"].as_str().unwrap_or("owner");
    let code =
        qrcode::QrCode::new(url.as_bytes()).map_err(|_| "The pairing QR could not be drawn")?;
    // A relay grant is for a desktop that stands in here, never a phone.
    if role == "relay" {
        println!(
            "This invitation lets a desktop use this server as its relay, and nothing else. It expires in two minutes.\n"
        );
    } else {
        println!(
            "Scan this QR in Hotline on your phone to pair as {role}. It expires in two minutes.\n"
        );
    }
    println!(
        "{}",
        code.render::<qrcode::render::unicode::Dense1x2>()
            .quiet_zone(true)
            .build()
    );
    // The link is not printed beside it: scrollback is still sensitive, but
    // a casual copy never carries the secret. `--link` asks for it by name.
    if role == "relay" {
        println!(
            "To pair the desktop, run `hotline pair --relay --link` and paste the link into it."
        );
    } else {
        println!(
            "Pairing a desktop instead? Run `hotline pair --desktop --link` and paste the link into Add a desk."
        );
    }
    Ok(())
}

async fn wait_for_phone(
    socket: &mut Socket,
    serial: &mut u64,
    _invitation: &Value,
    id: &str,
) -> Result<(), String> {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .map_err(|e| e.to_string())?;
    let deadline = tokio::time::sleep(Duration::from_secs(120));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = term.recv() => return Err("Pairing cancelled.".into()),
            _ = interrupt.recv() => return Err("Pairing cancelled.".into()),
            () = &mut deadline => return Err("Pairing expired. Run `hotline pair` to try again.".into()),
            () = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
        let device = tokio::select! {
            _ = term.recv() => return Err("Pairing cancelled.".into()),
            _ = interrupt.recv() => return Err("Pairing cancelled.".into()),
            () = &mut deadline => return Err("Pairing expired.".into()),
            result = ask(socket, serial, json!({"id":id})) => result?,
        };
        if device.is_null() {
            continue;
        }
        // A desktop's claim waits on the person here: the code it shows,
        // typed back, says it is the computer they pasted the link on.
        if let Some(code) = device.get("code").and_then(Value::as_str) {
            let name = field(&device, "name")?;
            return tokio::select! {
                _ = term.recv() => Err("Pairing cancelled.".into()),
                _ = interrupt.recv() => Err("Pairing cancelled.".into()),
                result = confirm(socket, serial, id, name, code) => result,
            };
        }
        eprintln!(
            "Paired {} as {}.",
            field(&device, "name")?.escape_default(),
            field(&device, "role")?
        );
        return Ok(());
    }
}

/// How long the code waits to be typed: the desk's own wait for a yes.
const CONFIRM_WITHIN: Duration = Duration::from_mins(5);

/// Asks for the code `name` shows and confirms the claim `id` only when the
/// line typed is that code; any other line, an end of input or the wait
/// running out refuses it.
async fn confirm(
    socket: &mut Socket,
    serial: &mut u64,
    id: &str,
    name: &str,
    code: &str,
) -> Result<(), String> {
    use tokio::io::AsyncBufReadExt;
    eprintln!(
        "{} claimed this invitation. Type the code it shows to confirm:",
        name.escape_default()
    );
    let mut line = String::new();
    let read = tokio::time::timeout(
        CONFIRM_WITHIN,
        tokio::io::BufReader::new(tokio::io::stdin()).read_line(&mut line),
    )
    .await;
    let typed: String = line.chars().filter(char::is_ascii_digit).collect();
    let yes = matches!(read, Ok(Ok(_))) && typed == code;
    answer(socket, serial, "remote.confirm", json!({"id":id,"yes":yes})).await?;
    if yes {
        eprintln!("Paired {} as desktop.", name.escape_default());
        Ok(())
    } else {
        Err("The code did not match. Nothing was paired.".into())
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("The desk's response has no {name}"))
}

async fn ask(socket: &mut Socket, serial: &mut u64, params: Value) -> Result<Value, String> {
    answer(socket, serial, "remote.pairing", params).await
}

async fn answer(
    socket: &mut Socket,
    serial: &mut u64,
    cmd: &str,
    params: Value,
) -> Result<Value, String> {
    *serial += 1;
    let id = *serial;
    tokio::time::timeout(Duration::from_secs(5), async {
        socket
            .send(Message::text(
                json!({"id":id,"cmd":cmd,"params":params}).to_string(),
            ))
            .await
            .map_err(|_| "The desk disconnected".to_string())?;
        while let Some(frame) = socket.next().await {
            let frame = frame.map_err(|_| "The desk disconnected".to_string())?;
            let Message::Text(text) = frame else { continue };
            let value: Value = serde_json::from_str(&text)
                .map_err(|_| "Invalid reply from the desk".to_string())?;
            if value["id"].as_u64() != Some(id) {
                continue;
            }
            return if value["ok"] == true {
                Ok(value["result"].clone())
            } else {
                Err(value["error"]
                    .as_str()
                    .unwrap_or("The desk refused pairing")
                    .to_owned())
            };
        }
        Err("The desk disconnected".into())
    })
    .await
    .map_err(|_| "The desk did not answer within five seconds".to_string())?
}

#[cfg(test)]
mod tests {
    use super::qr_kind;

    #[test]
    fn a_qr_is_a_phones_and_a_link_or_json_has_no_kind() {
        let agents = vec!["agents".to_owned()];
        for role in [None, Some("owner"), Some("companion")] {
            assert_eq!(qr_kind(role, false, false, &agents), Some("phone"));
            assert_eq!(qr_kind(role, false, false, &[]), Some("phone"));
            assert_eq!(qr_kind(role, true, false, &agents), None);
            assert_eq!(qr_kind(role, false, true, &agents), None);
        }
        assert_eq!(qr_kind(Some("relay"), false, false, &agents), None);
        assert_eq!(qr_kind(None, false, false, &["relay".to_owned()]), None);
    }
}
