//! `hotline`: the desk with no window, and what an operator runs beside it.
//!
//! `hotline serve` is the same desk the app opens — the room, its scheduler,
//! Remote for phones, and the loopback Door — started by systemd on a server
//! with no display and no session bus. Every other subcommand is a client of
//! that running desk's Door, found through `door.json` in the data directory
//! (or, on a served box with none of your own, the hotline service's room):
//! none of them opens the room itself, so none of them contends for its lock.
//! See `docs/serve.md`.

// Tests start processes freely: the console-window rule (clippy.toml) is for
// what the app starts, and a test never runs in it.
#![cfg_attr(
    test,
    allow(clippy::disallowed_methods, reason = "tests start processes freely")
)]

mod update;

#[cfg(any(target_os = "linux", test))]
mod ambient;
#[cfg(unix)]
mod backup;
#[cfg(unix)]
mod door;
#[cfg(unix)]
mod remote;
#[cfg(unix)]
mod room;
#[cfg(unix)]
mod serve;

#[cfg(unix)]
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(unix)]
const USAGE: &str = "\
usage:
  hotline serve --store file|native --listen <IP:port> --public-url <https://host:port>
      [--tls self | --tls letsencrypt | --tls-cert <PEM> --tls-key <PEM>]
      [--capabilities agents,relay | agents | relay] [--data <dir>]
  hotline --version
  hotline update [--check] [--version X.Y.Z]
  hotline status [--data <dir>]
  hotline pair [--companion | --relay] [--json | --link] [--data <dir>]
  hotline pair --desktop --json | --link [--data <dir>]
  hotline devices [--data <dir>]
  hotline revoke <device-id> [--data <dir>]
  hotline links [--data <dir>]
  hotline unlink <desk-id> <key> [--data <dir>]
  hotline space members | leave [--data <dir>]
  hotline space remove <desk-or-phone-id> [--compromised] [--data <dir>]
  hotline wire <command> [--data <dir>] < params.json
  hotline backup [<file>] [--data <dir>]
  hotline restore <file> [--yes] [--data <dir>]
  hotline restore --release [--data <dir>]

`--data` defaults to HOTLINE_DATA_DIR, then the platform's data directory. With
neither, and no desk running in that directory, status, pair, devices, revoke,
links, unlink, space and wire use the room of the hotline service on this machine.
`space remove` is a desktop's: a server lists its Space and leaves it, no more.
`--compromised` also removes every desk and phone that one added.
`wire` reads the command's params as JSON on stdin, never from arguments,
so a secret in them does not reach shell history or the process list.
`--tls letsencrypt` gets and renews the server's own certificate from Let's
Encrypt, which checks the public URL's host on port 443 (and accepts Let's
Encrypt's subscriber agreement, https://letsencrypt.org/repository/). The
host appears in public certificate logs.
`--capabilities` is remembered in serve.json in the data directory; without it,
a server runs what it ran last, and agents,relay the first time.
`backup` writes one .hotlinebackup file of the desk's teammates, conversations
and settings, never its secrets; a running desk writes it itself. `restore`
needs the desk stopped, asks before replacing anything unless given --yes,
and first saves the desk as it was under backups/ in its data directory. A file
this desk did not make comes back with no grants, and its teammates held until
`restore --release`. Run both as the account the desk runs as.";

/// The desk with no window is a Unix service: it stops on SIGTERM and keeps
/// its files owner-only. On Windows, the Hotline app is the desk.
#[cfg(not(unix))]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("hotline {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|arg| arg == "update") {
        return update::run(&args[1..]);
    }
    eprintln!(
        "hotline: the headless desk runs on Linux and macOS; on Windows, use the Hotline app."
    );
    ExitCode::FAILURE
}

/// The speech engine's onnxruntime writes "cpuid_info warning: Unknown CPU
/// vendor" to stderr from a C++ static initializer, on a CPU it has no name
/// for (an ARM VM on a Mac): before `main`, so on every command, and where no
/// logging setting reaches it. stderr points at /dev/null from before those
/// initializers until `main` starts; `.init_array.00099` is sorted ahead of
/// the plain `.init_array` they are in. A test binary has no `main` of ours to
/// put stderr back, so it is left alone. With `HOTLINE_EARLY_STDERR` set to
/// anything stderr is left alone too, so a crash before `main` can be read.
#[cfg(all(target_os = "linux", not(test)))]
mod hush {
    use std::sync::atomic::{AtomicI32, Ordering};

    static STDERR: AtomicI32 = AtomicI32::new(-1);

    #[used]
    #[unsafe(link_section = ".init_array.00099")]
    static BEFORE_MAIN: extern "C" fn() = {
        extern "C" fn away() {
            // SAFETY: descriptor calls on this process's own stderr, and a read of its
            // environment, before any thread exists.
            unsafe {
                if !libc::getenv(c"HOTLINE_EARLY_STDERR".as_ptr()).is_null() {
                    return;
                }
                let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                let saved = libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 3);
                if null >= 0 && saved >= 0 && libc::dup2(null, 2) >= 0 {
                    STDERR.store(saved, Ordering::Relaxed);
                }
                libc::close(null);
            }
        }
        away
    };

    pub fn back() {
        let saved = STDERR.swap(-1, Ordering::Relaxed);
        if saved >= 0 {
            // SAFETY: `saved` is the stderr this process started with, which `away` kept open.
            unsafe {
                libc::dup2(saved, 2);
                libc::close(saved);
            }
        }
    }
}

#[cfg(unix)]
fn main() -> ExitCode {
    #[cfg(all(target_os = "linux", not(test)))]
    hush::back();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("hotline {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    // Update has no room/data option and must never open the operator's room.
    if args.first().is_some_and(|arg| arg == "update") {
        return update::run(&args[1..]);
    }
    let data = match take_value(&mut args, "--data") {
        Ok(data) => data.map(PathBuf::from),
        Err(error) => return usage(&error),
    };
    // What the operator typed, for an error to say again as another account.
    let line = room::command_line(&args);
    // A room the operator named is taken as given; only an unnamed one is looked for.
    let named = data.clone().or_else(named_by_environment);
    let room = || {
        room::locate(
            named.clone(),
            line.clone(),
            room::Host::real(hotline_core::paths::data_root()),
        )
    };
    let Some(command) = (!args.is_empty()).then(|| args.remove(0)) else {
        return usage("");
    };
    match command.as_str() {
        "serve" => {
            let store = match take_value(&mut args, "--store") {
                Ok(Some(store)) => store,
                Ok(None) => {
                    return usage(
                        "serve needs --store: file on a server, native where an OS keychain is unlocked",
                    );
                }
                Err(error) => return usage(&error),
            };
            let capabilities = match take_value(&mut args, "--capabilities") {
                Ok(Some(text)) => match serve::Capabilities::parse(&text) {
                    Ok(capabilities) => Some(capabilities),
                    Err(error) => return usage(&error),
                },
                Ok(None) => None,
                Err(error) => return usage(&error),
            };
            let options = match serve_options(&mut args) {
                Ok(options) => options,
                Err(error) => return usage(&error),
            };
            if !args.is_empty() {
                return usage(&format!("serve does not take {}", args.join(" ")));
            }
            serve::run(
                data.unwrap_or_else(hotline_core::paths::data_root),
                &store,
                capabilities,
                options,
            )
        }
        "pair" => {
            let companion = take_flag(&mut args, "--companion");
            let relay = take_flag(&mut args, "--relay");
            let desktop = take_flag(&mut args, "--desktop");
            let json = take_flag(&mut args, "--json");
            let link = take_flag(&mut args, "--link");
            if !args.is_empty()
                || (json && link)
                || [companion, relay, desktop]
                    .into_iter()
                    .filter(|on| *on)
                    .count()
                    > 1
            {
                return usage(
                    "pair takes --companion, --relay or --desktop, and either --json or --link",
                );
            }
            // A desktop invitation is its link alone: it has no QR.
            if desktop && !json && !link {
                return usage("pair --desktop takes --json or --link");
            }
            // With none, the server makes its usual grant: owner where it
            // runs agents, relay where it runs only a relay.
            let role = match (companion, relay, desktop) {
                (true, _, _) => Some("companion"),
                (_, true, _) => Some("relay"),
                (_, _, true) => Some("owner"),
                _ => None,
            };
            let kind = desktop.then_some("desktop");
            remote::pair(&room(), role, kind, json, link)
        }
        "devices" if args.is_empty() => remote::devices(&room()),
        "revoke" if args.len() == 1 => remote::revoke(&room(), &args[0]),
        "links" if args.is_empty() => remote::links(&room()),
        "unlink" if args.len() == 2 && !args[1].is_empty() => {
            remote::unlink(&room(), &args[0], &args[1])
        }
        "unlink" => usage("unlink needs the desk id and key shown by hotline links"),
        "space" => {
            let compromised = take_flag(&mut args, "--compromised");
            match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["members"] if !compromised => remote::space_members(&room()),
                ["leave"] if !compromised => remote::space_leave(&room()),
                ["remove", id] => remote::space_remove(&room(), id, compromised),
                _ => usage("space takes members, leave, or remove <id> [--compromised]"),
            }
        }
        "backup" if args.len() <= 1 => backup::backup(&room(), args.first().map(String::as_str)),
        "restore" => {
            let yes = take_flag(&mut args, "--yes");
            let release = take_flag(&mut args, "--release");
            match (args.as_slice(), release) {
                ([], true) if !yes => backup::release(&room()),
                ([file], false) => backup::restore(&room(), file, yes),
                _ => usage("restore takes one backup file, or --release alone"),
            }
        }
        "status" if args.is_empty() => door::status(&room()),
        "wire" if args.len() == 1 => door::wire(&room(), &args[0]),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage(&format!(
            "unknown command: {}",
            std::iter::once(command)
                .chain(args)
                .collect::<Vec<_>>()
                .join(" ")
        )),
    }
}

/// `HOTLINE_DATA_DIR`, when it names a room, as `paths::data_root` reads it.
#[cfg(unix)]
fn named_by_environment() -> Option<PathBuf> {
    std::env::var("HOTLINE_DATA_DIR")
        .ok()
        .filter(|dir| !dir.trim().is_empty())
        .map(PathBuf::from)
}

/// Removes `--flag value` or `--flag=value` from `args`.
#[cfg(unix)]
fn take_value(args: &mut Vec<String>, flag: &str) -> Result<Option<String>, String> {
    let prefix = format!("{flag}=");
    if let Some(at) = args.iter().position(|arg| arg.starts_with(&prefix)) {
        let value = args.remove(at)[prefix.len()..].to_string();
        return Ok(Some(value));
    }
    let Some(at) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    args.remove(at);
    if at >= args.len() {
        return Err(format!("{flag} needs a value"));
    }
    Ok(Some(args.remove(at)))
}

#[cfg(unix)]
fn usage(problem: &str) -> ExitCode {
    if !problem.is_empty() {
        eprintln!("hotline: {problem}\n");
    }
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

#[cfg(unix)]
fn serve_options(args: &mut Vec<String>) -> Result<hotline_core::remote::ServeOptions, String> {
    let listen = take_value(args, "--listen")?
        .ok_or("serve needs --listen with one explicit IP:port")?
        .parse::<std::net::SocketAddr>()
        .map_err(|_| "--listen must be an IP:port, with IPv6 in brackets")?;
    if listen.ip().is_unspecified() || listen.port() == 0 {
        return Err("--listen cannot be a wildcard or port zero".into());
    }
    let public_url =
        take_value(args, "--public-url")?.ok_or("serve needs --public-url for the phone's QR")?;
    let tls = take_value(args, "--tls")?;
    let tls_cert = take_value(args, "--tls-cert")?.map(PathBuf::from);
    let tls_key = take_value(args, "--tls-key")?.map(PathBuf::from);
    if tls
        .as_deref()
        .is_some_and(|value| value != "self" && value != "letsencrypt")
    {
        return Err(
            "--tls is self or letsencrypt; use --tls-cert and --tls-key for PEM files".into(),
        );
    }
    if tls_cert.is_some() != tls_key.is_some() || (tls.is_some() && tls_cert.is_some()) {
        return Err("supply both --tls-cert and --tls-key, or --tls, not both".into());
    }
    let letsencrypt = tls.as_deref() == Some("letsencrypt");
    if letsencrypt {
        hotline_core::remote::letsencrypt::check_public(&public_url)?;
    }
    let options = hotline_core::remote::ServeOptions {
        listen,
        public_url,
        tls_cert,
        tls_key,
        letsencrypt: letsencrypt.then(hotline_core::remote::letsencrypt::LetsEncrypt::production),
        // Settled by `serve` once it has read serve.json.
        relay: true,
    };
    options.validate()?;
    Ok(options)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    fn options(flags: &[&str]) -> Result<hotline_core::remote::ServeOptions, String> {
        serve_options(&mut flags.iter().map(ToString::to_string).collect())
    }
    #[test]
    fn served_network_is_explicit_and_never_wildcard_or_ephemeral() {
        assert!(options(&[]).is_err());
        for address in ["0.0.0.0:9443", "[::]:9443", "127.0.0.1:0", "host:9443"] {
            assert!(
                options(&["--listen", address, "--public-url", "https://desk.example"]).is_err()
            );
        }
        let valid = options(&[
            "--listen",
            "127.0.0.1:9443",
            "--public-url",
            "https://desk.example",
        ])
        .unwrap();
        assert_eq!(valid.listen.port(), 9443);
        assert!(valid.tls_cert.is_none());
    }
    #[test]
    fn public_urls_cannot_smuggle_credentials_or_an_unencrypted_route() {
        for url in [
            "http://desk.example",
            "https://person:secret@desk.example",
            "https://desk.example?token=secret",
            "https://desk.example/#secret",
        ] {
            assert!(options(&["--listen", "127.0.0.1:9443", "--public-url", url]).is_err());
        }
    }
    #[test]
    fn tls_flags_cannot_silently_fall_back() {
        for extra in [
            vec!["--tls", "none"],
            vec!["--tls-cert", "cert"],
            vec!["--tls-key", "key"],
            vec!["--tls", "self", "--tls-cert", "cert", "--tls-key", "key"],
        ] {
            let mut flags = vec![
                "--listen",
                "127.0.0.1:9443",
                "--public-url",
                "https://desk.example",
            ];
            flags.extend(extra);
            assert!(options(&flags).is_err());
        }
    }
    #[test]
    fn lets_encrypt_is_chosen_with_tls_and_only_for_an_address_it_can_reach() {
        let with = |listen: &str, url: &str, extra: &[&str]| {
            let mut flags = vec![
                "--listen",
                listen,
                "--public-url",
                url,
                "--tls",
                "letsencrypt",
            ];
            flags.extend(extra);
            options(&flags)
        };
        let chosen = with("10.0.0.5:443", "https://203.0.114.5", &[]).unwrap();
        assert!(chosen.letsencrypt.is_some());
        assert!(chosen.tls_cert.is_none());
        // Behind a mapping the desk may listen on another port; the public URL may not.
        assert!(with("10.0.0.5:9443", "https://desk.example.com", &[]).is_ok());
        let refused = with("10.0.0.5:443", "https://203.0.114.5:9443", &[])
            .err()
            .unwrap();
        assert!(refused.contains("only checks port 443"), "{refused}");
        let refused = with("192.168.1.10:443", "https://192.168.1.10", &[])
            .err()
            .unwrap();
        assert!(refused.contains("--tls self"), "{refused}");
        assert!(
            with(
                "10.0.0.5:443",
                "https://203.0.114.5",
                &["--tls-cert", "c", "--tls-key", "k"]
            )
            .is_err()
        );
        let self_signed = options(&[
            "--listen",
            "127.0.0.1:9443",
            "--public-url",
            "https://desk.example",
            "--tls",
            "self",
        ])
        .unwrap();
        assert!(self_signed.letsencrypt.is_none());
    }
}

#[cfg(unix)]
fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    if let Some(index) = args.iter().position(|arg| arg == flag) {
        args.remove(index);
        true
    } else {
        false
    }
}
