# Hotline on a server

`hotline serve` runs the desk with no window: the same room, teammates,
scheduler and Remote access as the desktop app, on a Linux machine you
reach over SSH. To carry connections for your Space, add the server as a desk,
leave it without teammates and turn on [Relay](#relay) in Devices.
It needs no display and no session bus. This page covers
the sealed phone connection. Owner onboarding from the phone (BRO-116)
is separate; until then use the local Door for setup.

## Install

The release has `hotline-server_<version>_linux_x86_64.tar.gz` and
`_linux_aarch64.tar.gz`, holding the `hotline` binary and two systemd
units: `hotline.service` for a full server and `hotline-relay.service` for a
[relay-only server](#a-relay-only-server).

```sh
tar xzf hotline-server_*_linux_x86_64.tar.gz
sudo install -m 0755 hotline-server_*/hotline /usr/local/bin/hotline
sudo useradd --system --create-home --home-dir /var/lib/hotline --shell /usr/sbin/nologin hotline
sudo install -m 0644 hotline-server_*/hotline.service /etc/systemd/system/hotline.service
# Edit the unit's --listen and --public-url for this host before starting.
sudo systemctl edit --full hotline
sudo systemctl daemon-reload
sudo systemctl enable --now hotline
```

The unit runs `hotline serve --store file` with explicit network flags as
`hotline` (or the user the installer was told to use, below), with the room at
`/var/lib/hotline/room`. It sets `HOME`, `PATH` and `HOTLINE_DATA_DIR`
itself instead of reading a login shell, so add to its `PATH` whatever
your teammates' tools need (a harness's install directory, say). Claude Code
and Codex start through adapters that `npx` runs, so they need Node.js 22 or
later on that `PATH` (Claude's adapter, `@agentclientprotocol/claude-agent-acp`,
asks for 22). Hotline Agent and agents with a program of their own, such as
Antigravity, do not. The installer looks for `node` and `npx` on the unit's
`PATH`. On a first install at a terminal, or with `--node`, it installs the
system's `nodejs` and `npm` packages when they are 22 or later; when they are
older it prints NodeSource's commands instead and carries on. `--no-node`
skips the check.
Docker or Podman is needed only for teammates with a computer.

## Harnesses, and the account the desk runs as

The desk finds a harness's CLI (`claude`, `codex`, `gemini` and the rest) on
its own `PATH`, as its own user, and a harness signs in with files in that
user's home (`~/.claude.json`, `~/.codex/auth.json`). The installer picks
that account (below); `systemctl show -p User --value hotline` names it. A
desk on the `hotline` service account, with `HOME=/var/lib/hotline`, cannot
see a CLI you installed and signed in to as yourself: the teammate list shows
the row as not available.

The row says why. When the CLI is installed for another user on this machine:

> claude is installed for agent, but the desk runs as hotline. Run the desk as
> agent (see docs/serve.md), or install claude for hotline.

When it is in the desk's own home or a system folder but not on its `PATH`:

> claude is at /var/lib/hotline/.local/bin/claude, which is not on the desk's
> PATH. Add /var/lib/hotline/.local/bin to PATH in the service unit (see
> docs/serve.md).

Anything else stays "Not installed". The desk only checks that an executable
exists, in `~/.local/bin`, `~/.npm-global/bin` and `~/.claude/local` of each
login account, and never opens anyone's files; a home it may not enter, which
Ubuntu makes the default, says nothing.

Two ways to fix it:

- **Run the desk as the user who has the CLIs.** On a first install, the
  installer does this for whoever ran it, as themselves or with `sudo`. Run
  as root with nobody behind it, as on a fresh VPS, it uses the one person's
  account on the machine if there is exactly one, and the service account
  otherwise; the desk never runs as root. `--user NAME` names someone else
  (`--user hotline` asks for the separate service account):

  ```sh
  curl -fsSL https://hotline.dev/install | sh -s -- --server --user "$USER"
  ```

  It sets `User=`, `Group=`, `HOME` and a `PATH` that starts with
  `~/.local/bin` and `~/.npm-global/bin`, creates `/var/lib/hotline` open to
  enter, and makes the room, `/var/lib/hotline/room`, that user's alone. It
  does not create the `hotline` account. The installer only chooses at the
  first install: `--user` on an installed desk is refused, and an upgrade
  never changes the user.
- **Keep the service account and install the CLI for it,** signing in as that
  account. Its login shell is `nologin`, so open one with
  `sudo -u hotline -H bash`; the unit's `PATH` already starts with its
  `~/.local/bin` and `~/.npm-global/bin`.

To move an installed desk to a user, stop it, hand over the room and drop the
account in with an override:

```sh
sudo systemctl stop hotline
sudo chown -R agent:agent /var/lib/hotline/room
sudo chmod o+x /var/lib/hotline
sudo systemctl edit hotline    # then paste the four lines below
sudo systemctl start hotline
```

```ini
[Service]
User=agent
Group=agent
Environment=HOME=/home/agent
Environment=PATH=/home/agent/.local/bin:/home/agent/.npm-global/bin:/usr/local/bin:/usr/bin:/bin
```

A desk that runs as you runs its teammates' tools as you, with your home in
reach of whatever a teammate is allowed to touch. Use the service account on a
server that is shared or holds anything you would not hand an agent.

## Teammates on other desks working here

A server hosts work from teammates on other desks of its Space, as a desktop
does, under the same setting: "Teammates on other desks can work here",
Always allow, Ask every time (where a new server starts) or Never allow. A
server has no Settings of its own. Change it from Settings → Devices on any
desktop of the Space, under the server's row, or from your phone. Under Ask
every time each request raises a card on your desktops' windows and your
phones; answer it there, once, for a time or always. With none of them connected the card waits five
minutes for one, a phone that gets the server's notifications is sent one,
and then the teammate is told nobody could answer.

Only admit owner devices you trust with every desk. An unlocked owner can
allow work even when it was set to Never, including from the same desktop
that asked. Remove a lost device immediately. Each desk enforces the
removal when it receives it. Check settings and Recent activity on every
desk and replace any exposed keys. Earlier actions cannot be undone.

Run the server under a dedicated, unprivileged account. Even a manually
started server refuses remote work as root. A teammate has no control for
this setting in Hotline, but a Whole machine shell can act as the account,
including changing the file that holds the setting.

The work runs as the account the desk runs as (`systemctl show -p User
--value hotline`), never root:

- Whole machine on: anywhere that account can reach, its paths starting in
  the unit's `HOME`. On the `hotline` service account that is
  `/var/lib/hotline`, which holds the room; on your own account, your home.
  The file tools refuse the room, but a command does not: it can read the
  room's keys and, with `--store file`, its secrets.
- Whole machine off: in a folder of the teammate's own,
  `/var/lib/hotline/room/workspaces/<desk>%2F<teammate>`, and a command runs
  in bubblewrap. Without a working `bwrap` (not installed, or a container
  without user namespaces) the server offers that teammate the file tools
  and no shell.

So on a server, keep Ask every time, or keep teammates' Whole machine off,
unless every teammate in the Space may hold that account. Recent activity,
opened from the server's row menu on a desktop, says what ran.

A server from before this version never hosts this work. A desk of this
version lists it as a Hotline Server too old to host teammates' work and
sends it nothing; update it.

## Listen and TLS

Choose exactly one local IP and a fixed port. The public URL is where the
phone connects, and may be a DNS name or a TLS-terminating proxy:

```sh
hotline serve --store file --listen 192.0.2.10:9443 \
  --public-url https://desk.example:9443 --tls self
```

Replace the example address with this host's actual address. The installer
asks [how phones and other desks reach the server](#how-phones-and-other-desks-reach-it)
once it has the public URL. Wildcards,
port zero and fallback to a different address are refused. If the address
is late at boot, Remote waits for it without widening; the local Door stays
available for status. `--listen` and `--public-url` are required. IPv6 uses
brackets (`--listen '[2001:db8::10]:9443'`). For a supplied certificate use
`--tls-cert /path/fullchain.pem --tls-key /path/key.pem` instead of
`--tls self`; both PEM files must be readable by the service account. The
desk looks at the two files' modified time and size at each new connection
and serves a changed pair from then on, so from 0.53.0-beta.7 a renewed
certificate needs no restart. Connections already open keep the old one. An
older server reads its certificate only when it starts, so there a renewal
needs a restart. A replacement that
cannot be read, whose key does not match, or that is not valid yet or any
more is refused: the desk keeps the certificate it has and logs one line,
`[remote] still serving the previous certificate, because …`.

The remote endpoint still uses TLS, but phone identity trust is the desk's
persistent X25519 Noise key, not the TLS certificate. Certificates can
rotate without revoking sealed pairings. A proxy terminates TLS and
forwards WebSockets to the desk's TLS listener; it only sees Noise
ciphertext for the handshake payloads and application frames. It can
still observe connection timing and sizes and deny service. Do not put
credentials in `--public-url` or its query string.

The certificate still decides whether iPhone connects at all. On a home or
private network the server's own certificate (`--tls self`) is fine. On a
public address iPhone refuses a self-signed certificate, so a server there
needs a publicly trusted one: from Let's Encrypt, for an IP address or a
hostname, which the server gets itself on port 443 (below) or you get
[by hand](#a-certificate-by-hand-on-another-port) where 443 cannot be used,
or from a tunnel or proxy in front of it. The other way is to open no port
and reach the desk [through a relay](#relay). A relay on a public address
needs a trusted certificate of its own.

### How phones and other desks reach it

A first install asks one question once it has the public URL, with the
answer that URL suggests, so Enter is right in the common case: 1 for a
public IP address or hostname, 3 for a private, loopback, link-local or
CGNAT address or a name under `.local`, `.lan` and the like. It never looks
at `--listen` for this: a cloud machine listens on a private address with a
public one mapped to it.

```text
How will phones and other desks reach this server?
  1. Directly, at a public IP or hostname
  2. Through a tunnel or reverse proxy
  3. Only on this network or over a VPN
Choose 1, 2 or 3 [1]:
```

An answer that is not 1, 2 or 3 is asked once more and then stops the
install before anything changes. Without a terminal the address decides, or
`--reach direct`, `--reach proxy` or `--reach private` says. `--letsencrypt`
with a tunnel or proxy, or this network only, chosen by flag or answer, stops
the install before anything changes.

- **Directly.** The desk listens on port 443 (9443 when something on the
  machine has 443, or for a release without the mark below), and on 443 the
  installer offers the [certificate the server gets itself](#a-certificate-for-a-public-address).
  A cloud machine whose own address is private is asked here for its public
  IP that does not change or its hostname, keeping the port and path, with
  Enter keeping the private one.
- **Through a tunnel or reverse proxy.** The installer asks for the public
  `https://` address the tunnel or proxy serves, read as strictly as
  `--public-url`, and that goes into the unit and the pairing QR. The desk
  listens on `127.0.0.1:9443` with its own certificate (`--tls self`):
  loopback, which the internet cannot reach, though other programs on the
  machine can. No certificate is requested and no port needs opening. It
  ends by saying to point the tunnel or proxy at `https://127.0.0.1:9443`:
  it must connect over HTTPS, since the desk listens only with TLS, and on
  that loopback origin accept the server's own certificate. For a proxy on
  another machine, give this machine's own address: then only the proxy's
  machine should reach that port, and the proxy should trust the server's
  own certificate rather than skip the check, which is what the installer
  says at the end. Either way the proxy cannot read or impersonate the
  desk, since the phone checks the desk's own key, but it sees who connects
  and when, and can cut the connection (see
  [Public Cloudflare tunnels](#public-cloudflare-tunnels)).
- **Only on this network or over a VPN.** The installer says that phones and
  other desks will reach the server at that address only on this network or
  over a VPN into it, and the server keeps its own certificate, which phones
  there accept. `--reach private` chooses only the certificate and those
  words: it binds and firewalls nothing, and a public URL served with the
  server's own certificate is still refused by an iPhone.

A re-run never asks, and keeps how the server is reached; `--reach` is for a
first install only. An installed server changes with `--listen`,
`--public-url`, `--letsencrypt` and `--no-letsencrypt`.

### A certificate for a public address

A server on a public IP address or a hostname gets its own certificate from
Let's Encrypt with `--tls letsencrypt`, and needs one open port, TCP 443:

```sh
hotline serve --store file --listen 10.0.0.5:443 \
  --public-url https://203.0.113.7 --tls letsencrypt
```

Let's Encrypt checks the address with tls-alpn-01
([RFC 8737](https://www.rfc-editor.org/rfc/rfc8737)): its validator opens a
TLS connection to port 443 of the public URL's host and offers only the
protocol `acme-tls/1`. The desk answers that one connection on the port it
already serves, with a certificate made for the check that names the address
and nothing else, and closes it. Every other connection gets the desk's own
certificate as before, so nothing listens on port 80 and nothing changes on
the wire. Since the check comes to port 443 and no other, the desk refuses to
start unless `--public-url` has no port (or `:443`). `--listen` may use
another port when the provider maps 443 to it. A private, loopback,
link-local, CGNAT or documentation address, or a name under `.local`, `.lan`,
`.internal`, `.home.arpa` and the like, is refused as well, since Let's
Encrypt could never reach it: use `--tls self` there.

Choosing `--tls letsencrypt` accepts Let's Encrypt's
[subscriber agreement](https://letsencrypt.org/repository/), and the desk
says so in its log when it starts. It registers an account with no email
address; Let's Encrypt learns the address being certified and nothing about
you. Every certificate Let's Encrypt issues goes into public Certificate
Transparency logs, so the address or hostname in it can be found by anyone
who searches them.

The desk never waits for Let's Encrypt. It starts at once with its own
certificate and serves Let's Encrypt's to new connections from the moment it
arrives, without a restart. An IP address gets a certificate from the
`shortlived` profile, valid for 160 hours (about six days); a hostname gets
an ordinary one. The desk renews when Let's Encrypt's renewal information
(ARI) says to, at a random point in the window it gives, or else halfway
through the certificate's life, and names the certificate it replaces, so a
renewal that ARI asked for is exempt from Let's Encrypt's rate limits. A
window that ends before the certificate began, or opens in the last fifth of
its life, is set aside for the halfway point; a window is cut short so the
last fifth stays for retries; and a certificate is never ordered again within
two hours of its start or of when it arrived, whatever the window or a retry
says. What renewal information said last for the certificate held, and when
it may be asked again (its Retry-After, kept to between an hour and a day as
RFC 9773 suggests, so a Retry-After of two days is asked again after one), is
kept in
`ari.json`, across restarts too: the desk orders from that window, or half
the certificate's life, when it is due, without asking again early, and when
asking again fails it keeps to the window it had. Only Let's Encrypt refusing
the replacement itself makes the desk order again without naming the old
certificate; a rate limit, an error or an answer that never came counts as a
failed try. A try that fails is
tried again after five minutes, then after twice as long each time up to an
hour, each wait lengthened by a random part of up to half so that many
servers do not retry together. A `Retry-After` from Let's Encrypt (up to a
week) is waited out when it is later than that, and the time and the count
of failures are kept in `renewal.json`, so a restart does not try sooner
(if that file cannot be written, the log says so); until that time nothing at
all is asked of Let's Encrypt, not even its directory. An account that cannot
be set up is tried again on the same waits, its time kept in `renewal.json`
apart from an order's, which it never moves or clears; once it is set up again
the certificate is scheduled as before, and nothing is ordered just because
the account came back. Setting up the account or
asking for renewal information may take 30 seconds, each answer a minute to
arrive whole, and a whole try ten minutes; a try that takes longer is
stopped, its check withdrawn, and counted as failed. An answer larger than a
megabyte is refused. Meanwhile the desk keeps serving the
certificate it has. It logs one line for each new kind of failure, not for
each try, and writes it where `hotline status` reads it (see
[Check on it](#check-on-it)):

```text
[remote] Let's Encrypt: Let's Encrypt could not check this server on port 443 (…). Check that TCP port 443 is open to the internet, in your provider's firewall and on this machine. Trying again at 2026-12-17T15:04:05+00:00; the server keeps the certificate it has.
```

What it keeps is in `letsencrypt/` in the data directory, a folder only the
desk's user can open (0700, from the moment it is made): `account.json` (the
account's key and the ACME server it belongs to), `certificate.pem` (the
chain and its private key together), `served.json` (the certificate the
running desk serves, for `hotline status`), `ari.json` (what renewal
information last said, and when to ask it again) and, while tries are
failing, `renewal.json`. Each file is 0600 and written whole, to a temporary file
renamed into place. The desk reads them only as small regular files of its
own user that no one else can read: a link, another owner or a looser mode is
treated as no file. A new certificate replaces `certificate.pem` only once it
has been checked as the desk would serve it. Only the certificates in Let's
Encrypt's answer are kept: an answer with a key in it, or another block the
PEM reader knows, is refused, and a block with a label it does not know is
skipped. They are kept with the key this desk made for the order, no other. The key must go with the first certificate, which must be
valid now and name the public URL's host and nothing else; the chain must
lead to a root this machine trusts for that host, as a phone's would; and
the whole file must be no larger than the 64 KiB the desk reads back.
The same checks, but for the root, are made of the kept file at start and whenever it changes,
and one that fails it is as good as none; the desk serves its own and orders
again. An account saved for another ACME server is never used. Deleting the
folder while the desk is stopped makes it register a new account and ask for
a new certificate when it starts.

The desk runs teammates' shells and tools as its own user, so anything that
user can read, they can read too: the certificate's private key and the
account's key included. The folder's 0700 keeps other users of the machine
out, not the desk's teammates. Give a server that gets its own certificate
only teammates you would trust with that key: with it one could pose as
this server to anyone who can be made to reach them instead, or revoke its
certificate.

Port 443 is below 1024, which an ordinary user may not bind. The installer
adds `AmbientCapabilities=CAP_NET_BIND_SERVICE` to the unit for such a port,
and that is the only privilege it grants. An ambient capability passes to
every program the desk runs, which includes every teammate's shell and tool,
so the desk clears its ambient set before it starts anything: it keeps
binding the port itself and its children get no capability. It then reads
its ambient set back from `/proc/self/status`: unless that set reads as
empty (or, on Linux before 4.3, which has none, is not there at all), the
desk stops with a sentence saying so rather than start. Older releases do not
clear it. A release that does carries the mark
`hotline/clears-ambient-capabilities/1` in its binary, and the installer and
`hotline update` each look for it in the release they are about to install.
A release without it is refused, before anything changes, unless systemd,
asked as root about the unit as it has it loaded, drop-ins and all, says it
grants no ambient capability, runs no `--tls letsencrypt` and listens on a
port of 1024 or above, with no daemon-reload pending; what systemd cannot
say counts as no. The installer also wants `ss` there to see the desk's own
process hold its port before it lets the previous version go, and puts such
a release's binary in place only after the new unit is loaded and checked
again. The installer starts or restarts the desk in one place only, a
`--browser` run and every restore included: just before, it has systemd read
the unit again, needs all of `LoadState`, `FragmentPath`, `DropInPaths`,
`AmbientCapabilities`, `ExecStart`, `User` and `NeedDaemonReload=no` from
`systemctl show`, needs the unit loaded and run as the user the run meant,
and judges the binary at `ExecStart` by the mark it carries then; where any
of that fails it starts nothing and says why in a sentence. A restore never
says to start or put back a previous release without the mark. To go back to such a release, first move the server to a port above
1023 on the release it has, then install the older one. By hand, add the
line under `[Service]` with `sudo systemctl edit --full hotline`. Behind a
mapping (443 outside, 9443 on the machine) the unit needs no capability.

The installer offers all of this on a first install reached directly whose
address is public and on port 443, which is the port it suggests. At a terminal it asks,
yes by default, after saying that this accepts the Subscriber Agreement,
that no email address is given, and that the address will be in public
certificate logs. A no keeps the server's own certificate, and the installer
says in one sentence that phones outside this network will refuse it.
Without a terminal, or with `--yes`, only `--letsencrypt` turns it on;
otherwise it says the same in one line, with how to. At the end it says that the one thing
left is to open TCP port 443 to the internet, in the provider's firewall and
on this machine, with the command for this machine's firewall when it finds
ufw, firewalld or Oracle-style iptables rules in use. It changes no firewall
itself. `--no-letsencrypt` keeps the server's own certificate, and on a
re-run turns `--tls letsencrypt` off, even on the same release. When
something on the machine already has port 443 it suggests 9443 instead,
where the server keeps its own certificate and says so in one sentence. A re-run never moves an installed server to
another port or another way of getting its certificate by itself:
`--letsencrypt` on a server whose public URL is on port 443 moves it to this
one, and moving a server that has it off port 443 drops it, with a sentence
saying so.

To go back to the server's own certificate, take `--tls letsencrypt` out of
the unit's `ExecStart` (or put `--tls self` in its place), restart, and
delete `/var/lib/hotline/room/letsencrypt`.

### A certificate by hand, on another port

The installer never runs certbot and never writes, reads or removes a
certbot hook. A public server that cannot use port 443 can still serve a
Let's Encrypt certificate you get and renew yourself, through certbot, which
Let's Encrypt checks over port 80 instead. TCP port 80 must then be open to
the internet, in the provider's firewall and on the machine, when the
certificate is issued and at each renewal. A certificate for an IP address
needs certbot 5.3 or later and Let's Encrypt's `shortlived` profile, valid
for about six days; for a hostname, use `-d desk.example.com` in place of the
last two certbot flags.

```sh
sudo snap install --classic certbot
sudo certbot certonly --standalone --non-interactive --agree-tos \
  --register-unsafely-without-email --cert-name hotline \
  --ip-address 203.0.113.7 --required-profile shortlived
sudo install -d -o hotline -m 0700 /var/lib/hotline/tls   # the user the desk runs as
sudo install -o hotline -m 0600 /etc/letsencrypt/live/hotline/fullchain.pem /var/lib/hotline/tls/
sudo install -o hotline -m 0600 /etc/letsencrypt/live/hotline/privkey.pem /var/lib/hotline/tls/
sudo systemctl edit --full hotline   # add the two flags below to ExecStart
sudo systemctl restart hotline
```

The flags are `--tls-cert /var/lib/hotline/tls/fullchain.pem --tls-key
/var/lib/hotline/tls/privkey.pem`. The desk reads copies, because
`/etc/letsencrypt/live` is root's alone. Certbot renews from its own timer;
to copy each renewal for the desk, give certbot a deploy hook of your own,
for example `/etc/letsencrypt/renewal-hooks/deploy/hotline`:

```sh
#!/bin/sh
# Copies a renewed certificate to where the desk reads it.
set -eu
[ "${RENEWED_LINEAGE:-}" = /etc/letsencrypt/live/hotline ] || exit 0
for name in privkey fullchain; do
    install -o hotline -m 0600 "$RENEWED_LINEAGE/$name.pem" /var/lib/hotline/tls/.$name.pem.new
    mv -f /var/lib/hotline/tls/.$name.pem.new /var/lib/hotline/tls/$name.pem
done
```

From 0.53.0-beta.7 the desk serves the renewed files to its next connection
without a restart; an older release reads them only when it starts, so a
server on one, installed so or moved there with `hotline update --version`,
needs the hook to run `systemctl restart hotline` too. `sudo certbot renew --dry-run`
tries a renewal against Let's Encrypt's staging server. The hook is yours:
if the desk moves to another user, change it.

The installer leaves certificate files a unit names as they are on every
re-run, whoever set them up (an earlier installer's certbot route
included), and says in one line that they are yours to renew. To go back to
the server's own certificate, take the two flags out of the unit and
restart; `sudo certbot delete --cert-name hotline` and removing the hook and
`/var/lib/hotline/tls` tidy up the rest.

Paired phones keep their pairing either way, since they trust the desk's
key and not its certificate. An iPhone away from the server's network
reaches it only while its certificate is publicly trusted.

## What it runs: capabilities

A server runs `agents` (the room, its scheduler, teammates, drivers,
computers, models and provider keys, and the wire at `/v2`), `relay` (the
relay below), or both. `--capabilities` chooses, and is remembered in
`serve.json` in the data directory (`{"capabilities":["relay"]}`), so the
mode belongs to the data and not to the unit:

```sh
hotline serve --store file --listen … --public-url … --capabilities relay
```

A boot with the flag uses it and records it, saying so on stderr when it
changes what the server ran (`capabilities: agents,relay → relay`). A boot
without it runs what the record says, and `agents,relay` when there is no
record, which is what every server ran before the choice. A door of a
capability the server does not run answers `404 not_found` before any
Noise, as an unknown path does: no `/v2`, `/v2/computer/…` or `/v2/link`
without agents. The standalone forwarding service requires `relay`.
A desk chosen by a Space also accepts scoped registrations on its existing
public listener. See [ADR 0006](adr/0006-relay-only-servers.md).

### A relay-only server

`--capabilities relay` is for a small machine, a Raspberry Pi say, that
only carries visitors to your desktops. It takes the room's lock and claims
the secret store, because Remote's TLS and Noise identities live there,
then opens Remote and its loopback Door, and nothing else: no room stream,
vault, index, scheduler, session, driver, MCP, skills, computer, voice,
model catalogue or backups, and it reads no provider key. Nothing of a
room is created in the data directory.

Its Door answers `hotline status` (which says `runs relay`, the address and
how many devices are paired), `hotline pair`, `hotline devices` and `hotline
revoke`. `hotline links`, `unlink` and `wire` are refused with a sentence
saying the server runs only a relay. `hotline pair` there opens a relay
invitation, its only kind; `--companion` is refused, since a phone has
nothing to reach on it.

`packaging/hotline-relay.service` is its unit. Install it as
`/etc/systemd/system/hotline.service`, the name the commands above look up
the served room by, and set its `--listen` and `--public-url` as for any
unit. It carries `--capabilities relay` and a system-only `PATH`, since a
relay runs no teammate tools. `install --server --relay` installs it that
way, as the `hotline` service account; a re-run keeps the mode, refusing
`--relay` on a full server and its absence on a relay. The docs site's "Run
a relay" page walks a Raspberry Pi through it.

Measured idle, on an Apple M5 Max (aarch64, macOS 27), release build, with
nothing paired: a relay-only server holds **14 MB** resident and used under
10 ms of CPU in a minute (below what `ps` resolves); the same server running
`agents,relay` on an empty room holds 25 MB and used 30 ms. The figure on a
Raspberry Pi is still to be measured there.

### Switching modes

Serve again with another `--capabilities`. `remote.json` is not touched, so
every pairing survives and keeps its role:

- **relay → agents,relay** opens the room for the first time, as any new
  server: no teammates, no provider keys, no models; set them up as below.
  A desktop that wants the teammates pairs again as an owner, which replaces
  its relay grant.
- **agents,relay → relay** leaves the room on disk, unopened and unchanged;
  nothing is lost, so no confirmation is asked. Owner and companion grants
  stay saved, and an owner may still stand in on the relay.
- **dropping relay** makes `/v2/relay` `404`; desktops standing in back off
  and keep trying, and relay grants stay saved for a later return.

## Relay

Start a full server and add it to the Space. Give it a publicly reachable HTTPS
address. A desktop with Remote turned on and a public address also works.
In **Settings → Devices**, open that desk's row, turn on its **Relay** role and
review the choice. This does not open another port or configure your router.
You can turn off **Teammates** on an empty server.

The choice is signed once for the Space. Each other desk registers itself
when connected. Desks and phones try a direct connection first. A desk set to
**Always relay** pauses its links when it has no Relay. The Relay sees addresses,
timing, traffic volume and who is connecting. It can interrupt a connection.
It cannot read the sealed traffic it forwards. As a member it still has its own
copy of the Space records and sees messages addressed to it.

To move, choose the new Relay while both are up. Check progress in Devices.
To stop, turn off **Relay** and review which desks may lose access. A desk that
is away can keep trying an old address until it learns the change. Open an
unreachable desk on its own network or pair it again. Removing a Relay cannot
erase what it already observed.

### Standalone pairing

A served desk running `relay` carries visitors for desktops paired with it
as owners or as relays, so a
phone reaches a desktop through the server instead of over a VPN. On the
desktop, add the server (Add a server, with `hotline pair --link` from the
server, or `hotline pair --relay --link` for a grant that may only stand in),
then turn on Remote and choose the server under **Relay**.
The desktop dials out to the server and stands in there, so the server never
needs a way into the desktop's network.

Phones paired after that get the relay address in the QR code. Phones paired
before learn it the next time they connect directly. A phone dials the relay
first and the desktop's own address after. Another desktop linked with this
one (ADR 0003) reaches its link door, `/v2/link`, through the relay the same
way when the desktop's own address does not answer.

The relay joins a phone's socket to one the desktop dials back for it and
passes the Noise records between them as they are. The phone still pins the
desktop's key, so the server cannot read or alter the session; it can only
drop it. See [ADR 0002](adr/0002-a-served-desk-relays-sealed-records.md).
The callback claims its single-use capability in a sealed IK handshake at
`/v2/relay/accept`, using the same device key as its control registration.
The old `/relay/accept/<capability>` route is closed. A capability expires
after 10 seconds and belongs to its registration generation; replacing or
revoking that registration invalidates pending visits and closes joined ones.

Each desktop may have 16 waiting or joined sessions through the relay at
once, out of 256 across the server. Visit rate is 30 a minute per desk with
a burst of 10 (`429 desk_busy` on excess). These limits survive registration
changes. At most 1,024 desk budget records are kept; inactive records leave
only after sessions end and their rate burst replenishes. The server stands
in for up to 64 desktops, independently of its 16 direct-device seats.
Visitors and callbacks release their pending transport permits after upgrade
and authentication respectively; forwarded-IP headers buy no capacity.

The desktop holds at most 32 relayed callbacks and applies the same 16
sessions per desk and four per device as its direct listener. Changing or
deselecting the relay, turning Remote off, losing control, or revoking the
host device cancels its relayed sessions. Joined writes, closes, and control
writes have a 10-second bound. Standing URLs clear before reconnect, whose
backoff resets after `ready` and varies by ±20%. `ready` also carries
`serves`, what the server runs (`["relay"]`, `["agents","relay"]`): it is
the only frame a relay grant ever reads.

The Rust client pairs at the invitation's direct URL, then its relay if the
direct route fails. Authenticated v2 hello frames update the session and
bridge's relay endpoint and the desktop's `desks.json` registry. Discovery
cannot change the pinned key or be supplied by a plaintext TLS proxy.

## Public Cloudflare tunnels

Enforce HTTPS at the Cloudflare edge. The desk only listens with TLS and
native clients already require an HTTPS URL; an edge redirect also prevents
plain HTTP requests from reaching the API. Noise continues to authenticate
the desk and device independently of the proxy certificate.

For `grizzly-tunnel.hotline.dev`, the reviewable rule is
[`packaging/cloudflare/grizzly-https-redirect.json`](../packaging/cloudflare/grizzly-https-redirect.json).
In Cloudflare's **Rules → Redirect Rules**, create a Single Redirect with:

- Match: `(http.host eq "grizzly-tunnel.hotline.dev" and http.request.scheme eq "http")`.
- Dynamic target: `concat("https://grizzly-tunnel.hotline.dev", http.request.uri.path)`.
- Status: **301**; **Preserve query string** enabled.

The JSON is one rule for the zone's `http_request_dynamic_redirect` ruleset.
Using the [Cloudflare Rulesets API](https://developers.cloudflare.com/rules/url-forwarding/single-redirects/create-api/),
append it to the existing ruleset (or update the existing rule with this `ref`);
do not replace the zone's other rules. This repository does not deploy that
ruleset automatically. The operator applies it during the tunnel rollout.
Other public tunnel hosts should use the same rule with their own hostname.
[Always Use HTTPS](https://developers.cloudflare.com/ssl/edge-certificates/additional-options/always-use-https/)
is an alternative when every hostname in the zone should redirect.

The match excludes HTTPS, so secure WebSocket upgrades are not redirected.
Keep the tunnel's origin connection pointed at the desk's **HTTPS** listener.
The installer's tunnel answer sets the desk up for this: on `127.0.0.1:9443`
with its own certificate, which cloudflared on the same machine must accept
(`noTLSVerify: true` in its `originRequest`, for that loopback origin only).
A cloudflared on another machine should verify the desk's certificate
instead, and be the only machine that reaches its port.
Do not add an origin redirect based on client-supplied forwarding headers.

After deployment, check both the root and a path with a query:

```sh
curl --silent --show-error --max-time 10 --output /dev/null --dump-header - \
  'http://grizzly-tunnel.hotline.dev/'
curl --silent --show-error --max-time 10 --output /dev/null --dump-header - \
  'http://grizzly-tunnel.hotline.dev/v2?redirect_probe=1'
curl --silent --show-error --max-time 10 --output /dev/null --dump-header - \
  'https://grizzly-tunnel.hotline.dev/'
```

The first two responses must be 301 with exactly the equivalent HTTPS
`Location`, including `/v2?redirect_probe=1`. The HTTPS root may answer the
API's 404, but must not redirect back to HTTP or loop. The query is only a
redirect probe; authenticated native routes intentionally reject queries.
Reconnect an already-paired native client over WSS, confirm a wire command
and viewer connection, and record the deployed version and rule ID with the
release. These are rollout checks, not claims that this rule is already live.

### Validate admission before rollout

Run `cargo test -p hotline-core remote::tests::admission --locked` for
isolated tests using fresh device keys, temporary state and a local
TLS-terminating proxy. The tests exercise shared proxy-IP saturation,
reconnects, existing sessions and HTTP keepalive expiry without touching a
running desk. They do not model Cloudflare connection pooling.

For controlled Cloudflare staging, use a separate hostname and disposable
served desk with synthetic paired devices. Hold four idle HTTPS or stalled
Noise connections, reconnect a paired device, and confirm the existing
session still works. Repeat with HTTP keepalive requests beyond five seconds;
anonymous origin connections must expire and reconnects must recover. Verify
pairing and revocation as well, then tear down the staging desk. Record the
proxy configuration and observed connection counts. Never run this saturation
check against the production desk.

For the 0.30 release, verify the packaged application and server use the fixed
Rustls resolution with `cargo tree --locked --target all -i rustls` and run
`cargo audit`. The lockfile pins Rustls 0.23.45, which fixes
[RUSTSEC-2026-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285.html).
Record the installed version after upgrading the remote desk; merging the
lockfile change does not update an already-running binary.

## A browser for teammates

A teammate with no computer gets the desk browser here too, where WebKitGTK
4.1 and Xvfb are installed (`install --server --browser` puts them on Debian
and Ubuntu: `libwebkit2gtk-4.1-0 xvfb fonts-wqy-microhei
fonts-noto-color-emoji fonts-liberation2`, about 500 MB). Without them the
desk runs as before and offers no teammate the tool. The desk says which at
start, on a line beginning `Browser:`.

`hotline` never links GTK. The browser is `hotline-browser`, installed
beside it, which the desk asks once at start whether it can run here
(`hotline-browser --probe`: its libraries load, Xvfb is on `PATH`, and it is
the desk's own version), then starts at a teammate's first page and talks to
over a socket. It is the desktop app's Linux browser, drawing on an X display
of its own that refuses any client without its cookie, which only the account
the desk runs as can read. Every page and frame it loads is asked of the
desk's guard first, so the desk's own ports stay shut as on the desktop. The
phone or a desktop linked to the desk, paired as the owner, is its screen: it
watches a teammate's page live, as it watches a computer, only what changed
sent as it changes, takes control, points, hovers, drags, scrolls, types and
pastes as at a desk, chooses Visit anyway past a certificate the browser
refused, and gives it back (a desk's hello says `browserStream`; a phone or
desktop from before it sees the desk's pictures of the page instead). A
device paired as a companion watches. A page's file picker never opens on a server, even for the person, so
nothing is uploaded from this browser. If the browser dies, the teammate's
next page starts it again; one that keeps dying is started again only after
a wait that doubles from a second to a minute, and the teammate is told how
long. Nothing it started is left behind, even under a desk that is a
container's process 1. Its own messages and real errors go to the desk's log
on lines beginning `[browser]`; GTK's and WebKit's routine warnings about a
display with no session (no accessibility bus, no GPU, no settings portal) do
not, and any other warning of theirs is said once, then left out for ten
minutes while it repeats.
Each teammate's
storage is under the room's `desk-browser/`. The browser takes about 400 MB
of memory with one teammate on a simple page, and a teammate browsing heavy
sites 500 to 600 MB of its own.

A server shares no cookies from browsers of its own: a teammate's sign-in ask
offers a login or the person's own sign-in through the phone or a desktop
paired as the owner, never Use Cookies, and Settings has no Cookie Sources.

## Pair a device

On the machine running the desk, as the service account or root:

```sh
hotline pair
# Or grant the existing limited phone seat explicitly:
hotline pair --companion
# Or a desktop that may only stand in on the relay:
hotline pair --relay --link
hotline devices
hotline revoke DEVICE_ID
```

`pair`, `devices`, `revoke`, `links`, `unlink`, `status` and `wire` find
the served room themselves. With no `--data`, no `HOTLINE_DATA_DIR`, and no desk running in
your own data folder, they use the room of the `hotline` service: the
`HOTLINE_DATA_DIR` in the unit's environment (`systemctl show hotline -p
Environment`), then `/var/lib/hotline/room`. If your account cannot read that
room's `door.json`, the command stops and prints the line to run as the
service's user, which is the unit's `User=` (a drop-in may change it):

```sh
sudo -u hotline HOTLINE_DATA_DIR=/var/lib/hotline/room hotline pair --link
```

A room you name is always taken as given, so for a setup the lookup cannot
see, such as a room somewhere else, use that form yourself: set
`HOTLINE_DATA_DIR` or pass `--data`.

Scan the terminal QR with Hotline on the phone. The two-minute invitation
is single-use; the command waits and prints the device name and role.
Treat the QR and terminal scrollback as sensitive until it expires. Cancel
with Ctrl-C. Desktop and served desks pair only through the sealed QR or
link; neither offers a six-digit manual code or a legacy bearer route. The
v2 claim endpoint is absent when no pairing window is open.
Removing every device does not open an owner bootstrap route: run `pair`
again explicitly.

A grant has one of three roles. An **owner** has the same commands and
subscriptions as the local desk, including providers, grants and server
paths. A **companion** (`hotline pair --companion`) keeps the limited phone
command set. A **relay** grant (`hotline pair --relay`, or plain `hotline
pair` on a relay-only server) is for a desktop that stands in on the relay
and nothing else: it opens `/v2/relay` and `/v2/relay/accept`, and `/v2`,
`/v2/computer/…` and `/v2/link` answer it `role_not_permitted` (on a
relay-only server those doors have no route at all). Only a claim that
declares `purpose:"relay"` takes a relay invitation, so a phone's scan makes
no grant. `hotline devices` lists relay grants beside the others, and
`hotline revoke` ends them the same way. An owner desktop may narrow its own
grant to relay, never another device's; nothing widens one. Existing grants without a role remain owners.
Old grants with only a token hash and no public key remain listed and
revocable, but give no access or push delivery. Phones paired with the
six-digit code before 0.33 scan the new QR once.

The default command prints only the QR, never the link as text, so a casual
copy of the terminal does not carry the secret. `hotline pair --json` prints
one JSON payload to stdout; `hotline pair --link` prints only the link.
Both wait for a claim, cancellation or expiry, so an SSH caller must keep the
process alive after reading the first line. Completion and errors use stderr.
The link is `hotline://pair?p=<base64url(JSON)>`, without base64 padding. Its
payload fields are `version` (2), `url` (HTTPS), `deskKey` (base64url X25519),
`secret`, `role`, `expiresAt` (Unix milliseconds), `name`, and, when set,
`public` (the desktop's Public address) and `relay`. The existing phone QR
query keeps `v`, `u`, `k`, `s` and adds `r`, `e`, `n` for the same role,
expiry and name, and `x` and `a` for the public and relay addresses. A client
tries `url`, then `public`, then `relay`. A served desk's own address is its
public one, so it never repeats it. All forms name the same single-use invitation.


## Link the server's teammates with a desktop's

Pairing a desktop makes its window an owner of this desk. Linking (ADR
0003) is a further, deliberate step that lets the two desks' *teammates*
see and message each other. It is made from the desktop, in Settings ›
Desks › Link teammates, over the owner pairing; the desktop then dials this
desk's `/v2/link` with its own desk key, so the listener must be reachable
from it, directly or through a relay. Nothing about either desk's
workspaces, tools, secrets or computers crosses a link: only each side's
roster rows and the messages its teammates send, and each message still
meets the recipient's grants and the first-contact card, which is raised
here, on the recipient's conversation.

```sh
hotline links
hotline unlink DESK_ID KEY
```

Copy the first two columns of the same row from `hotline links`. If the
key reads `unpinned`, the command removes that old link locally. Remove
the other end separately.

`links` prints each linked desk's id and key, whether its channel is `connected` or
`offline`, its name and how many teammates it has. `unlink` ends a link:
the desktop is told now if its channel is open, or refused at its next dial
if not, and drops the link too. Ending a link fails the messages waiting on
it and ends the grants its teammates held here.

## Check on it

```sh
hotline status
systemctl status hotline
journalctl -u hotline
```

`hotline status` asks the running desk, through its loopback Door, for its
version, uptime, store, what it runs, teammates and connected models (a
relay-only server has no teammates or models, and reports its address and
paired devices instead). A server given `--tls-cert` or `--tls letsencrypt`
adds a line such as `tls     Let's Encrypt · expires in 5 days`, and a `!`
line once the certificate is within 48 hours of its end or past it. That
line says to rehearse certbot's renewal for a server given `--tls-cert`, and
for one with `--tls letsencrypt` that the server renews it itself and where
to look if it has not. Before such a server's first certificate arrives the
line reads `tls     the server's own, until Let's Encrypt's arrives`. For
`--tls letsencrypt` the line is the certificate the running desk serves, not
only what is on disk, and a `!` line says when a file there is not being
served and why. While
its tries are failing, a `!` line says what failed, what to check and
when it tries next:

```text
  ! Let's Encrypt could not check this server on port 443. Check that TCP port 443 is open to the internet, in your provider's firewall and on this machine. Next try: 2026-12-17 15:04 UTC.
```

When the service is down it says so and exits 3. While the desk is up but
does not hold its port yet (another program has it, say), or does not say
whether it does, it says so and exits 4; the installer waits on that before
it lets the previous version go.

`hotline wire <command>` sends one wire command (`docs/wire.md`) on the
desk seat and prints the result. It reads the params as JSON on stdin,
never from the command line, so a key in them stays out of shell history
and the process list:

```sh
echo '{}' | hotline wire providers.list
```

It is an escape hatch for what the phone cannot do yet, not the way to run
the desk.

`hotline help` prints every command and its flags.

## Update

```sh
hotline update --check                   # the installed and available versions
sudo hotline update                      # the latest server release
sudo hotline update --version X.Y.Z      # a chosen one, a downgrade included
```

A server with certificate files of its own (`--tls-cert`) moved below
0.53.0-beta.7 needs a restart after each renewal.

`hotline update` (`crates/hotline-cli/src/update.rs`) is only for the
script-installed binary at `/usr/local/bin/hotline`. It downloads the server
archive for this architecture, checks its SHA-256 against the release's
checksums, and swaps the binary with an atomic rename; no unit or room is
written. A running unit is restarted and checked, and a failed start restores
the previous binary. A release whose binary lacks the mark of one that
clears its ambient capabilities is refused, with nothing changed, for a unit
that grants any ambient capability or runs `--tls letsencrypt` (see
[A certificate for a public address](#a-certificate-for-a-public-address)). Rollback restores the executable, not what a newer
release may have changed in the room, so back the room up first
(`hotline backup`). Without root
it prints the `sudo` command to run; `--check` never needs root.

## Back up and restore

```sh
sudo -u hotline hotline backup /var/backups/hotline/desk.hotlinebackup
sudo systemctl stop hotline
sudo -u hotline hotline restore /var/backups/hotline/desk.hotlinebackup --data /var/lib/hotline/room
sudo systemctl start hotline
```

`hotline backup [<file>]` writes one `.hotlinebackup` file of the desk's
teammates, conversations, settings and files; without a name it is
`Hotline-backup-<desk>-<date>.hotlinebackup` in the current folder. A
running desk writes it itself, over its Door, as one moment while turns go
on, so the account running the desk must be able to write that folder. With
no desk running, the command reads the room itself under the room's lock.

`hotline restore <file>` refuses while the desk runs: stop it first. It
reads the whole file and checks it, says what it holds and what it
replaces, whether this desk made it (a file it did not make comes back
with no grants, on Hotline Agent under fresh ids, its schedules ended and
programs left out, and the desk held until `hotline restore --release`), and what of the desk
the restore would lose, and asks for `restore` to be typed (or takes `--yes`). It saves the
desk as it was under `backups/` in the data directory, puts the backup's
data in place, and leaves the desk's secrets, devices, links and identity as
they are. Run both as the account the desk runs as: a room another account
owns is refused. Name the room with `--data` when the desk is stopped, since
no running desk says where it is. What is and is not in a backup, and how a
file is checked, is [backup.md](backup.md).

## The secret store

`--store` is required. `file` keeps secrets as owner-only files under
`<data>/secrets/`; `native` uses the OS credential store, which on a server
usually is not there. The room records the choice in `store.json` and
refuses a desk started on the other one, rather than opening on an empty
store beside keys it cannot reach. Moving a room between stores means
entering its keys and pairing its phones again.

The files are protected by the account the desk runs as and the disk, nothing
more: encrypt the volume, and its snapshots and backups
(`docs/security.md`, "A served desk's secrets are files").

## One desk per room

`serve` takes the room's lock before it opens anything. A second `serve`,
the desktop app, or `hotline restore` on the same data directory is refused
while it runs. The lock goes with the process, however it ends.

A boot that cannot finish ends `serve` with exit status 1 and one line on
stderr saying which step failed: the store, the room, Remote's settings, the
Door, the runtime, the signals, or the OS random source the Door's token
comes from. It fails before `door.json` is written, and it rewrites nothing
it could not read, so an unreadable `remote.json` is still there to look at.

## Stopping

On SIGTERM (`systemctl stop`, `restart`) the desk stops for a restart:

1. New work is refused with "Hotline is restarting. Try again in a moment."
   A schedule that comes due meanwhile is retried after the restart.
2. What the person said that is still waiting behind a teammate's turn is
   written to `pending.json` straight away.
3. Turns already running get up to 30 seconds to finish.
4. A turn still running after that is stopped, and the teammate's
   conversation says so. It is not run again: it may already have done part
   of its work, and doing that twice is worse than asking.
5. Every stream is synced, and the process exits.

On the next start, each line in `pending.json` is handed to its teammate
once, in order, and the file is removed. A line the teammate has read
meanwhile is skipped; a scheduled line whose teammate lost background work
is dropped. None of this is exactly-once. A desk killed outright
(`SIGKILL`, power loss) keeps what was already written and nothing more.

## Files

| Path | What |
| --- | --- |
| `desk.lock` | The room's lock. Never delete it while a desk runs. |
| `door.json` | The Door's loopback port and this process's token, 0600, removed on a clean stop. |
| `store.json` | Which secret store the room uses. |
| `serve.json` | What the server runs, `{"capabilities":[…]}`; absent means both. |
| `letsencrypt/` | With `--tls letsencrypt`, 0700: `account.json`, the Let's Encrypt account's key; `certificate.pem`, the certificate's chain and private key; `renewal.json`, the last failed try, while tries fail. Each 0600. |
| `secrets/` | The file store, 0700, one 0600 file per record. |
| `pending.json` | Lines kept by the last stop for the next start; absent otherwise. |
| `desk-browser/` | Each teammate's browser storage (cookies, sign-ins, cache), a folder each; a deleted teammate's goes with it. |
| `backups/` | The newest three backups a restore made of the desk as it was; `state.json`, the last backup and restore; `made-here.json`, the digests of the backups this desk wrote; `held.json` while restored teammates are held (`hotline restore --release`). |
| `.restore/` | A restore waiting for the desk to start, or one cut short; finished and removed at the next start. |

## Desktop client library

`hotline_core::remote::client::pair(&payload, device_name)` uses the OS secret
store and returns `Result<Paired, String>`: `Paired::Desk(PairedDesk)` for a
desk's invitation, `Paired::Relay(PairedRelay)` for a relay's. A `PairedDesk`
is `{ desk_id, name, url, desk_key, relay, public, relay_declined }`; a
`PairedRelay` has no `relay` and no `relay_declined`. Tests and shells with an
explicitly chosen store use `Client::new(store).pair(...)`, which returns a
`PairedDesk` and refuses a relay's invitation, or `.pair_relay(...)` for the
reverse. Keep the
registry entry; it contains no private key or invitation secret.

`remote::bridge::Bridge::start(&desk).await` returns a bridge whose public
`origin` is `http://127.0.0.1:PORT` and whose `token` is independent of Remote.
Keep the Bridge alive for the desk's lifetime; dropping it closes its sockets.
The window connects to `/ws?token=TOKEN` and speaks the Door wire. Computer
viewers use `/computer/PERSONA_ID/ws`, and a teammate's live browser
`/browser/PERSONA_ID/ws` (a desk whose hello says `browserStream`), with
ordinary text and binary viewer frames. Before each upgrade, the shell calls
`bridge.viewer_token(persona_id, Viewer::Computer)` or `Viewer::Browser` and
passes `hotline-viewer.<token>` as the WebSocket subprotocol. The bridge echoes
it in the handshake. A token is single-use, expires after 30 seconds, and works
only for that persona's one screen on that bridge; reconnects need a fresh one. The owner
`?token=TOKEN` is accepted only on `/ws`, never on a viewer route. Viewer upgrades
require the single-use subprotocol token; query-string tokens and mixed owner/viewer
credentials are refused. Only the server holds the computer's bearer.

`Client::connect` returns a session with a `relay` watch receiver alongside
its wire queues and `state`. The bridge also exposes a `relay` watch receiver
for the shell to persist into its paired-desk registry. Only authenticated,
valid endpoint arrays update these watches: malformed or missing discovery
preserves the prior route; a valid array with no relay clears it. Newer
hello discoveries take precedence across concurrent bridge sessions.

The bridge exposes a watch receiver in `state`. Its wire connection reconnects
with jittered backoff (±20%) from half a second, doubling to 30 seconds, and
every five minutes once the desk has been away five (`remote/backoff.rs`,
shared with the linked-desk dialer); a connection that stood ten seconds
starts it over when it closes, so a desk that says hello and drops at once is
dialled no faster than one that never answers. When the window's own
connection to a desk opens, that desk's linked-desk dialer, if it is waiting,
dials at once instead of finishing its wait; one whose dial was still failing
when it opened dials again as soon as that dial fails. The other way round, when
a desk's link opens, whichever side dialled it, a window's connection waiting to
dial that desk dials then, at most once in ten seconds. A desk that answers the
handshake has twenty seconds to say hello, and as long to answer the window's,
so a slow one is waited for, not called unreachable. The waits run on the monotonic
clock, which on macOS (`CLOCK_UPTIME_RAW`) stands still while the computer
sleeps: a wait cut by sleep finishes its remainder after wake.
It resubscribes for fresh snapshots. The state says `connecting` for the first
dial and after a drop, then `unreachable` once, and stays there while the desk
is dialled again: it moves only when the desk does, so the shell's list is not
sent again for every try. A `client.hello` sent while the desk is away, or caught
unanswered by a drop, is held, not refused, and answered once by the desk
when it returns; other commands are told
at once that the desk is unreachable.
An interrupted command returns an uncertain-outcome error and is never replayed.
The shell should use the state to disable actions while the desk is unreachable.
A rejection authenticated by the pinned desk changes state to `revoked` and ends
reconnect attempts; pair again to restore access. A network failure alone never
sets `revoked`.

Owner file commands use absolute **server** paths:

| Command | Params | Result |
| --- | --- | --- |
| `files.browse` | `path` | canonical `path`, `parent`, `entries` with name/path/directory/size |
| `files.mkdir` | new directory `path` | created `path` |
| `files.download` | `path`, `offset` | name/mimeType/size/offset/base64 `data`/nullable `next`; at most 512 KiB |
| `files.upload_start` | exactly one of new destination `path` or plain filename `name` | `uploadId`, `offset`, destination `path` |
| `files.upload_chunk` | `uploadId`, `offset`, base64 `data` | next `offset`; at most 512 KiB |
| `files.upload_finish` | `uploadId` | destination `path`, `size` |
| `files.upload_cancel` | `uploadId` | no result |

`name` stages below `<desk-data>/uploads/<random>/<name>`; separators, traversal
and drive prefixes are refused. Finished staged files stay there for attachments.
Cancel or disconnect removes an unfinished file and its private staging directory.
Upload calls must stay on the socket that started them. Up to eight uploads can
be staged on it; cancellation or disconnect removes unfinished files. Finish
publishes a complete file without replacing an existing destination. Browse
refuses directories over 10,000 entries; select a more specific server path.
A completed upload's path can be passed to attachments.
Existing `file.read` still reads sent files by message ID.

`computer.cookies.push` takes `personaId` and `transfer` containing `sourceId`
(a stable laptop ID), `browserId`, `profileId`, selected `domains` and `cookies`.
The shell reads the laptop browser and submits only the selected cookies. The
server checks the selection, drops expired cookies, and delivers them to the
teammate's computer through the existing import path. Values do not enter room
or tape records. Source identity keeps laptop imports separate from server-local
browser imports; the reply contains domain counts only. Transfers are bounded
to 8 MiB and 10,000 cookies. Companions cannot use these operator commands.

### Files in a remote computer viewer

The sealed viewer socket accepts text frames `{type:"files", id, op, ...}`.
Replies echo `id` with `{type:"files", id, ok:true, result}` or
`{type:"files", id, ok:false, error}`. Paths belong to the teammate's computer,
not the desk host. Both paired roles can use the viewer's computer files.

| `op` | Fields | `result` |
| --- | --- | --- |
| `list` | `path` (empty means `/home/agent`) | `path`, `home`, `entries:[{name,is_dir,size}]` |
| `download` | `path`, `offset` | `name`, `size`, `offset`, base64 `data`, nullable `next` |
| `upload_start` | new destination `path` | `uploadId`, `offset:0` |
| `upload_chunk` | `uploadId`, `offset`, base64 `data` | next `offset` |
| `upload_finish` | `uploadId` | `path`, `size` |
| `upload_cancel` | `uploadId` | `null` |

Chunks hold at most 512 KiB decoded. Handles belong to one viewer connection;
up to eight uploads and four unfinished downloads are retained. Cancel or
connection closure removes unfinished desk-side upload spools. Downloads retain
the upstream response between sequential chunks, since older computers have no
byte-offset endpoint. File requests use a bounded queue separate from screen
and control forwarding. A timeout invalidates unfinished transfers; restart them.

The desk calls the computer's `/files` and `/files/download` with its bearer in
an Authorization header. It never sends that bearer to the viewer. Uploads
require `/files` to advertise `x-hotline-upload-create-only: 1`; finish sends
`POST /files?path=...&create_only=true`. The computer must publish atomically
without replacing any existing destination, answering 409 on collision. Older
computers without this capability can list and download; uploads ask for an
update instead of risking another file. A failed finish may have reached the
computer, so check the destination before retrying.
