---
title: Hotline on a server
description: Run the desk on a Linux machine with no window, and reach it from your phone.
---

`hotline serve` runs a desk with no window: the same teammates, conversations,
schedules and computers as the desktop app, on a Linux machine you reach over
SSH. Your phone or a desktop in your Space is the window. Teammates keep
working while nobody is connected, and your phone or desktop picks up where
they are when you open it.

A server is not self-explanatory the way the desktop app is, so this section
goes in order:

1. [Install](/docs/server/install/): the binary, the account it runs as, and a
   systemd unit that listens on one address.
2. [Pair your phone](/docs/server/pair/): `hotline pair` prints a QR code and
   your phone scans it.
3. [Link with your desktop](/docs/server/link/): add the server to your Space
   in **Settings → Devices**.
4. [Connect a model](/docs/server/models/): a one-time step on the server, so
   your teammates have something to run on.
5. [Teammates and computers](/docs/server/computers/): add teammates from
   the phone, and give one a computer.
6. [Day to day](/docs/server/operate/): status, logs, restarts, updates, and
   what lives where.
7. [Troubleshooting](/docs/server/troubleshooting/): what the messages mean.

Only want your phone to reach your desktop from anywhere, with no agents on
the server? [Run a relay](/docs/server/relay/): a Raspberry Pi is enough.

## What you need

- A Linux machine, x86_64 or arm64, with systemd.
- An address your phones and other desks can reach: the same network or
  VPN, or a public address that does not change, or a hostname.
- Docker or Podman, only if a teammate will have a computer.
- WebKitGTK and Xvfb, about 500 MB, only if teammates without a computer
  will browse. The installer adds them [with `--browser`](/docs/server/install/#a-browser-for-teammates).
- Node.js 22 or later for Claude Code and Codex, which start through `npx`.
  The installer offers it [with `--node`](/docs/server/install/#nodejs-for-claude-code-and-codex).
- On a public address, a certificate iPhone trusts. On port 443 the server
  [gets its own](/docs/server/install/#a-certificate-for-a-public-address)
  from Let's Encrypt, and TCP port 443 is the one port to open.

## How the phone and the server trust each other

Pairing gives the phone the server's own key, from the QR code. Every
connection after that is a sealed channel (Noise) to that key, inside TLS.
TLS only carries the bytes, and a proxy in front is fine. The certificate
still has to be one iPhone accepts: the server's own (self-signed) one is
fine on a home or private network, but on a public address iPhone refuses
it, so the server needs a publicly trusted certificate, or none of its own
and [a relay](/docs/server/relay/) instead. A server that cannot prove it
holds the key from the QR never gets a connection. No password or token travels over the network. The
server knows each paired phone by the phone's key, and forgets it when you
revoke it.
