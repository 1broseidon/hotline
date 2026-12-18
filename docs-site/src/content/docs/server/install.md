---
title: Install on a server
description: The binary, the account it runs as, and a systemd unit.
---

## Quick install

On a Linux server with systemd:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server
```

It downloads the server build for your architecture, checks it against the
release's checksums, installs `hotline` to `/usr/local/bin`, writes the unit
below, and starts the desk. It asks for `sudo` when it needs it, for the
[public URL and listen address](#listen-address-and-tls), or takes them as
`--public-url` and `--listen`, and once
[how phones and other desks reach the server](#how-phones-and-other-desks-reach-it).
It suggests port 443. On a public address there the server gets its own
[Let's Encrypt certificate](#a-certificate-for-a-public-address), and the one
thing left for you is to open TCP port 443. Before it starts the desk it
offers [Node.js](#nodejs-for-claude-code-and-codex) at a terminal when the
desk has none. Once
the desk is up it shows a pairing QR for
[Hotline on your iPhone](/docs/phone/); press Ctrl-C to
[pair later](/docs/server/pair/).

The desk runs as you, whether you ran the installer as yourself or with
`sudo`, so it sees the `claude` and `codex` you installed and signed in to.
Run as root with nobody behind it, as on a fresh VPS, it uses the one
person's account on the machine if there is exactly one. Otherwise it creates
a `hotline` service account and tells you how to set up a harness for it
(`sudo -u hotline -H bash`, then install and sign in). The desk never runs as
root. To choose, pass `--user`:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server --user "$USER"
```

The unit then runs as you, with your home, and puts `~/.local/bin` and
`~/.npm-global/bin` first on its `PATH`. `--user hotline` asks for the
separate account. It only applies to a first install; an upgrade never changes who the
desk runs as. A desk that runs as you runs its teammates' tools as you, so use
the service account on a server that is shared or holds anything you wouldn't
hand an agent. [Harnesses and the account the desk runs as](https://github.com/1broseidon/hotline/blob/main/docs/serve.md)
covers moving a desk that is already installed.

The installer detects an existing install and reports its version and the
available version. It asks before updating when a terminal is attached;
`--yes` skips that question, as does running without a terminal. An install
already at the requested version is left alone unless you pass `--force`.
Pass `--listen` and `--public-url` again to change them (add `--force` when
keeping the same version); if the desk won't start with the new values,
the previous unit goes back.

For a server that only [relays](/docs/server/relay/) and runs no agents, a
Raspberry Pi say, add `--relay`:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server --relay
```

A re-run keeps what the server is: one installed with `--relay` is updated
only with `--relay`, and one installed without it is never made a relay by
the installer. Each says so and stops before changing anything.

Before it changes anything, the installer asks systemd, as root, how it runs
the `hotline` unit, and stops with a sentence on what to do when systemd
cannot say, has a change waiting for `systemctl daemon-reload` (on any
re-run), or (on a first install) already has a hotline unit or drop-in from
elsewhere. A re-run also stops when there is no `/usr/local/bin/hotline` to
put back. A first install whose new unit systemd, having read it, runs as
another user takes the unit out again, or says it could not. The desk is started
in one place only: systemd reads the unit again just before, and nothing
starts unless systemd says how it runs it, runs it as that user, and gives a
release without the mark no capability, no `--tls letsencrypt` and a port of
1024 or above. A re-run keeps the previous version and its unit until the new
desk holds its port. If any step fails, or the run is stopped, it puts both
back, starts the previous desk the same way and checks that it listens again;
if it cannot, it says plainly that the server is not restored and what state
it is in, and never says to start a previous release without the mark. This is the installer's; `hotline
update` replaces only the binary and checks the desk restarts.

## A browser for teammates

A teammate without a computer can have a web browser of its own on the
server, as it does on the desktop: it reads pages, fills forms and signs in
with the logins you give it, and you watch and take control from your phone
or your desktop app. See [Desk browser](/docs/setup/browser/#on-a-server).
It needs WebKitGTK, a virtual display (Xvfb) and fonts, about 500 MB on
Ubuntu or Debian, x86_64 or ARM, so it is opt-in. Add `--browser`:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server --browser
```

A first install at a terminal asks instead. To add the browser to a server
installed without it, run the installer again with `--browser`. On a
server already on the latest release it only adds the packages and restarts
the desk. A relay runs no
teammates, so `--relay --browser` is refused. On a distribution without
`apt-get`, install WebKitGTK 4.1, Xvfb and fonts yourself, then
`sudo systemctl restart hotline`. The desk says what it found when it
starts:

```sh
journalctl -u hotline | grep Browser:
```

```text
Browser: on for teammates without a computer (WebKitGTK 2.50.4).
```

Without them the line says `Browser: off` and why (see
[Troubleshooting](/docs/server/troubleshooting/#browser-off)), the desk runs
as before, and its teammates have no browser. A server never shares your own
browsers' cookies: when a teammate asks to be signed in, you give it a login
or take control and sign in yourself. See
[Sign-ins](/docs/setup/sign-ins/#on-a-server).

The browser is `hotline-browser`, installed beside `hotline` and started by
the desk at a teammate's first page. Each teammate's pages run in a process
of their own, on a private display no other user on the server can reach.
The browser takes about 450 MB of memory with one teammate on a simple page,
and a teammate browsing heavy sites takes 500 to 600 MB of its own. If it
stops, the desk starts it again at the next page; one that keeps stopping
waits first, from a second doubling up to a minute, and the teammate is told
how long.

## How phones and other desks reach it

A first install asks one question once it has the public URL:

```text
How will phones and other desks reach this server?
  1. Directly, at a public IP or hostname
  2. Through a tunnel or reverse proxy
  3. Only on this network or over a VPN
Choose 1, 2 or 3 [1]:
```

Enter takes the answer the address suggests: 1 for a public IP address or
hostname, 3 for a private one. Without a terminal the address decides, or
pass `--reach direct`, `--reach proxy` or `--reach private`. `--letsencrypt`
is only for the first; with either other answer the installer stops before
changing anything.

- **Directly**: the server listens on port 443 and offers to get its own
  [certificate from Let's Encrypt](#a-certificate-for-a-public-address). A
  cloud machine whose own address is private is asked here for its public IP
  or hostname.
- **Through a tunnel or reverse proxy**: the installer asks for the public
  `https://` address the tunnel or proxy serves, which goes into the pairing
  QR. The desk listens on `127.0.0.1:9443` with its own certificate:
  loopback, which the internet cannot reach, though other programs on the
  machine can. No certificate is requested and no port needs opening. Point
  the tunnel or proxy at `https://127.0.0.1:9443`: it must connect over HTTPS
  and accept the server's own certificate (for Cloudflare Tunnel,
  `noTLSVerify: true`, for that loopback origin only). For a proxy on another
  machine, give this machine's own address, let only the proxy's machine
  reach that port, and have the proxy trust the server's own certificate
  rather than skip the check. The proxy cannot read or impersonate the desk,
  since the phone checks the desk's own key, but it sees who connects and
  when, and can cut the connection.
- **Only on this network or over a VPN**: the installer says the address
  works only there, and the server keeps its own certificate, which phones
  there accept. `--reach private` chooses only the certificate and those
  words: it binds and firewalls nothing, and an iPhone still refuses a
  public URL served with the server's own certificate.

A re-run never asks, and keeps how the server is reached. `--reach` is for a
first install; an installed server changes with `--listen`, `--public-url`,
`--letsencrypt` and `--no-letsencrypt`.

## A certificate for a public address

On a home or private network the server's own certificate is fine. On a
public address iPhone refuses it, so the server needs a certificate iPhone
trusts. With the public URL on port 443, the server gets one from Let's
Encrypt itself and renews it, and needs no other open port.

A first install reached directly offers this when the address in
`--public-url` is a public IP address or a hostname on port 443. At a
terminal it asks, yes by default,
after saying that this accepts Let's Encrypt's
[Subscriber Agreement](https://letsencrypt.org/repository/), that no email
address is given, and that the address will appear in public certificate
logs anyone can search. A no keeps the server's own certificate, which
phones outside the network refuse, and the installer says so. Without a
terminal, pass `--letsencrypt` to turn it on; otherwise the installer says
the same in one line, with how. At the end it says the one thing left: open TCP port 443 to the
internet, in your provider's firewall (its security list or group) and on
the machine. When it finds ufw, firewalld or iptables in use it prints the
command for the machine; it never changes a firewall itself. Pass
`--no-letsencrypt` to keep the server's own certificate; on a server already
installed it turns the certificate the server gets itself off.

The desk starts at once with its own certificate and switches to Let's
Encrypt's as soon as it arrives, without a restart. Let's Encrypt checks the
server on port 443 itself, by the TLS connection phones use, so nothing
listens on port 80. An IP address gets a six-day certificate (160 hours) and
a hostname an ordinary one. The desk renews either when Let's Encrypt
suggests, or halfway through. If a try fails it keeps the certificate it
has, tries again after a wait that grows from five minutes to about an hour
(longer when Let's Encrypt asks it to wait), and `hotline status` says what
failed and what to check:

```text
  ! Let's Encrypt could not check this server on port 443. Check that TCP port 443 is open to the internet, in your provider's firewall and on this machine. Next try: 2026-12-17 15:04 UTC.
```

The desk binds port 443 as an ordinary user: the installer grants its unit
that one capability (`CAP_NET_BIND_SERVICE`), and the desk passes it to none
of the programs it runs. Older releases do not, so the installer and
`hotline update` refuse to put one on port 443; to go back to one, first move
the server to a port above 1023.
Teammates' tools run as the desk's user all the same, so they can read the
certificate's private key; give such a server only teammates you would trust
with it. Behind a provider that maps port 443 to another
port on the machine, listen on that port and keep port 443 in the public URL.

### A certificate of your own

When something on the machine already has port 443, the installer suggests
9443 instead, and there the server keeps its own certificate. The installer
never runs certbot. A public server that cannot use 443 can still serve a
Let's Encrypt certificate you get yourself with certbot, which Let's Encrypt
checks over port 80, so TCP port 80 must be open when it is issued and at
each renewal:

```sh
sudo certbot certonly --standalone -d desk.example.com
```

Copy `fullchain.pem` and `privkey.pem` from `/etc/letsencrypt/live/` to
where the user the desk runs as can read them, add `--tls-cert` and
`--tls-key` with their paths to the unit's `ExecStart`
(`sudo systemctl edit --full hotline`), and restart. To copy each renewal,
give certbot a deploy hook of your own. From 0.53.0-beta.7 the desk serves
the renewed files without a restart; an older release reads them only when
it starts. The commands, with a hook to start from, are in
[docs/serve.md](https://github.com/1broseidon/hotline/blob/main/docs/serve.md#a-certificate-by-hand-on-another-port).

The installer leaves certificate files a unit names as they are on every
re-run, whoever set them up, and says in one line that they are yours to
renew. It never changes a server's port or how it gets its certificate by
itself. To move a server whose public URL is on port 443 to the certificate
it gets itself, run the installer again with `--letsencrypt`. To avoid
opening ports at all, reach the desk [through a relay](/docs/server/relay/).

## Node.js for Claude Code and Codex

Claude Code and Codex start through adapters that `npx` runs, so they need
Node.js 22 or later on the desk's `PATH`. Hotline Agent, and agents with a
program of their own such as Antigravity, run without it. When the desk has
none, a first install at a terminal offers the system's `nodejs` and `npm`
packages, if they are 22 or later. When they are older, as on Ubuntu 24.04,
it prints NodeSource's commands instead and carries on. Pass `--node` to
install without a terminal, or `--no-node` to skip it.

## Beta releases

The server installer uses Stable by default. To install or update to the
release offered to desktops on Beta, run:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server --track beta
```

Add `--relay` for a relay-only server. Beta can point to a final release
when there is no newer beta. The choice lasts for one run: repeat the
command for each Beta update. `hotline update` still follows Stable only.

Back up the desk's data folder and both binaries first. The installer restarts the service
and doesn't restore the old binaries if startup fails. If Stable is older
than your installed beta, wait for it to catch up. Neither track will
replace a known newer version, even with `--force`. To pin a specific release,
use `--version` instead of `--track`.

## Update a server

For a server installed at `/usr/local/bin/hotline` with the `hotline` systemd
unit:

```sh
hotline update --check              # report the installed and available versions
sudo /usr/local/bin/hotline update  # install the latest server release
```

To choose a particular release, including an intentional downgrade:

```sh
sudo /usr/local/bin/hotline update --version X.Y.Z
```

A server with certificate files of its own (`--tls-cert`) moved below
0.53.0-beta.7 needs a restart after each renewal.

The updater downloads the server archive for your architecture, verifies its
SHA-256 checksum, and replaces only the binaries, `hotline` and the browser's
`hotline-browser`, with an atomic rename. The
desk's data folder, pairings and systemd unit stay untouched. If the unit is running, it
restarts and the updater checks that the desk comes back; a failed start
restores the previous binary and tries to restart it. A stopped unit stays
stopped. Without root, the command prints the exact `sudo` command to run;
`--check` never needs root and never changes the install.

Rollback restores the executable, not data changes a newer release may
have made. Keep an encrypted backup of the desk's data folder, taken with the service stopped,
before upgrading or downgrading. If recovery also fails, the updater preserves
the old binary and prints its backup path; inspect `journalctl -u hotline`
before recovering manually.

This command is only for the Linux server binary. Desktop installs use the
app's updater or their package manager; `hotline update` does not overwrite
`.deb`, `.rpm`, AppImage, macOS app or Windows setup installations.

Older releases, including 0.26.0, do not have `hotline update`. For that first
upgrade, rerun the installer once:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server
```

It keeps the desk's data folder, pairings and unit. Use `hotline update` after that.
An older binary without `--version` may be reported as `unknown` when its
running desk's version is not readable; the installer still offers the upgrade.

## Manual install

The rest of this page is the same install done by hand.

## Get the binary

Each [release](https://github.com/1broseidon/hotline/releases/latest) from
0.26.0 carries `hotline-server_<version>_linux_x86_64.tar.gz` and
`hotline-server_<version>_linux_aarch64.tar.gz`, each with the `hotline`
binary, the browser's `hotline-browser` and a systemd unit.
To build it yourself instead:

```sh
cargo build --release -p hotline-cli       # target/release/hotline
cargo build --release -p hotline-browser   # the browser, which needs libwebkit2gtk-4.1-dev
```

## Install it as a service

```sh
tar xzf hotline-server_*_linux_x86_64.tar.gz
sudo install -m 0755 hotline-server_*/hotline /usr/local/bin/hotline
sudo install -m 0755 hotline-server_*/hotline-browser /usr/local/bin/hotline-browser
sudo useradd --system --create-home --home-dir /var/lib/hotline --shell /usr/sbin/nologin hotline
sudo install -m 0644 hotline-server_*/hotline.service /etc/systemd/system/hotline.service
sudo systemctl edit --full hotline     # set --listen and --public-url, below
sudo systemctl daemon-reload
sudo systemctl enable --now hotline
```

The unit runs as the `hotline` account with the desk's data folder at
`/var/lib/hotline/room`. It sets `HOME`, `PATH` and `HOTLINE_DATA_DIR`
itself and reads no login shell, so add to its `PATH` what your teammates
need: a Node install for harnesses run through `npx`, for example.

## Listen address and TLS

`--listen` and `--public-url` are both required.

```sh
hotline serve --store file --listen 192.0.2.10:9443 --public-url https://desk.example:9443
hotline serve --store file --listen 10.0.0.5:443 --public-url https://203.0.113.7 --tls letsencrypt
```

- `--listen` is exactly one local IP and a fixed port. Wildcards (`0.0.0.0`),
  port zero and falling back to another address are refused. IPv6 goes in
  brackets: `--listen '[2001:db8::10]:9443'`. If the address isn't up yet at
  boot, the desk waits for it.
- `--public-url` is where phones and other desks connect: an `https://`
  address with a DNS name or IP, or a TLS proxy in front of the desk. It goes
  into the pairing QR. Don't put credentials or a query in it. A private
  address works only on the server's network or over a VPN into it; the
  installer says so, and its [one question](#how-phones-and-other-desks-reach-it)
  then suggests that answer.
- TLS is self-signed unless you pass `--tls-cert fullchain.pem --tls-key
  key.pem`, which the account the desk runs as must be able to read, or
  `--tls letsencrypt`, with which the desk gets and renews its own
  certificate. That needs a public address and a public URL on port 443,
  and the desk refuses to start without them. On port 443 the unit needs
  `AmbientCapabilities=CAP_NET_BIND_SERVICE` under `[Service]`. `--tls self`
  says the default out loud. Self-signed is fine on a private network; on a
  public address iPhone needs a [trusted certificate](#a-certificate-for-a-public-address).
  From 0.53.0-beta.7 the desk picks up a renewed certificate file without a restart. The phone
  trusts the server's key, not its certificate, so rotating certificates
  never breaks a pairing.
- `--store file` keeps secrets as owner-only files in the desk's data folder. Encrypt
  the disk, and its snapshots and backups. `native` uses the OS credential
  store, which a server usually doesn't have.

Open the port in your firewall for the phones and other desks that will
connect, and nothing else. Only a phone holding a pairing gets past the handshake; to anything
else the port offers nothing but TLS and a closed door.

## Check it's running

```sh
sudo -u "$(systemctl show -p User --value hotline)" HOTLINE_DATA_DIR=/var/lib/hotline/room hotline status
```

A fresh desk says **No teammate can run yet: connect a model provider**.
That is expected: [pair your phone](/docs/server/pair/), then
[connect a model](/docs/server/models/).
