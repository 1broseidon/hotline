<p align="center">
  <img src="assets/hotline-tile.svg" width="88" height="88" alt="Hotline">
</p>

<h1 align="center">Hotline</h1>

<p align="center">
  <strong>Your own team of AI teammates — on your desktop, server, and phone.</strong><br>
  Open source · self-hosted · any model or harness · no cloud in the middle
</p>

<p align="center">
  <a href="https://hotline.dev">Website</a> ·
  <a href="https://hotline.dev/docs/">Docs</a> ·
  <a href="https://github.com/1broseidon/hotline/releases/latest">Download</a> ·
  <a href="https://testflight.apple.com/join/wwK11AS7">iPhone (TestFlight)</a>
</p>

<p align="center">
  <img src="assets/hotline-desktop-phone.webp" alt="Hotline on desktop and phone: named teammates handing off work and checking a page on an agent's own computer, synced live to iPhone" width="100%">
</p>

Most AI tools give you one chat with one assistant, in one tab on someone
else's cloud. Hotline gives you a team of your own, on your own hardware: named
teammates you text and call like people, each with a job and a conversation
that carries on from day to day. They run on your subscriptions, API keys, or
local models, and they keep working while you are away — looking something up,
watching something on a schedule, getting an errand done in a browser, looking
after your machines, or writing and reviewing code.

Each teammate has its own workspace, its own permissions, and its own thread
with you. Teammates can see who else is in the room, write to each other's
inboxes, and hand off work — even across linked desks, like a laptop paired
with a headless Linux server at home.

## Install

Desktop app on macOS or Linux (`x86_64` or ARM):

```sh
curl -fsSL https://hotline.dev/install | sh
```

Headless desk on a Linux server:

```sh
curl -fsSL https://hotline.dev/install | sh -s -- --server
```

For Windows, `.deb`, and `.rpm` builds, grab the
[latest release](https://github.com/1broseidon/hotline/releases/latest). Pair
the [iPhone app on TestFlight](https://testflight.apple.com/join/wwK11AS7)
([pairing docs](https://hotline.dev/docs/phone/)). Android is planned.

## What you get

- **Named teammates that work together.** Give each one a name, a goal, a
  folder, and explicit grants. They pass work through each other's inboxes, and
  run jobs on a schedule or a loop while you are away, then tell you what
  matters.
- **Any model, or the agent you already pay for.** Run Hotline's built-in agent
  on Anthropic, OpenAI, Google, xAI, OpenRouter, a local Ollama, or any
  OpenAI-compatible server — or put a teammate on Claude Code, Codex,
  Antigravity (`agy`), Grok Build, Muse Code, opencode, or any other ACP agent,
  under the subscription you already have.
- **Security that stays out of the way.** Keys and secrets live in your system
  keychain, and a teammate uses them by name without being shown the value.
  Logins are typed for it in its own browser. When it meets a sign-in wall, a
  2FA prompt, or a CAPTCHA, it puts a card on your desk or phone and you handle
  it yourself. A teammate can also have its own **passkey** (its own GitHub
  passkey, say), so you never share yours.
- **A browser and Linux desktop per agent.** Every teammate can use a browser,
  and one switch gives it a full rootless Linux desktop in a container (Docker,
  Podman, or Apple `container`) via
  [Hotline Computer](https://github.com/1broseidon/hotline-computer). Watch it
  work or take the mouse from your desk or phone.
- **Text and voice calls, desk and phone.** Message teammates, approve requests
  from notifications, or call them out loud — every call stays in the thread as
  a transcript they can act on.
- **No cloud middleman.** Reach your desk from your phone over local Wi-Fi,
  Tailscale/VPN, or your own self-hosted end-to-end encrypted relay
  (`--capabilities relay`). Transcripts and files stay on your disk, with no
  account required.
- **Linked desks.** Connect a laptop and a headless Linux server so their
  teammates work in one shared room, each bound by its own machine's grants.

## Sandboxing & limits

- With workspace reach, a teammate on Hotline's built-in agent works in its
  own workspace and the folders you grant it, and its shell is confined to
  those (`bwrap` on Linux, the system sandbox on macOS; on Windows the shell is
  not offered). A teammate you give Whole machine reach is not confined.
- Other agents, like Claude Code, Codex, and opencode, bring their own
  sandboxes and permission rules.
- You can pair a phone as an owner or as a companion. A companion phone can
  talk to teammates and answer their requests, but cannot change a teammate's
  access or its folders; only the desk and an owner phone can.
- The phone app is iOS today, on TestFlight. Android is planned.

## Under the hood

Hotline is built in Rust with a Tauri desktop shell and a companion Expo phone
app.

- [Architecture & design](docs/design.md)
- [Development guide](docs/development.md) and [contributor notes](AGENTS.md)
- [Wire protocol](docs/wire.md), [event log](docs/log.md), and [sessions](docs/sessions.md)
- [Agent computer](docs/computer.md) ([1broseidon/hotline-computer](https://github.com/1broseidon/hotline-computer))

*History:* Hotline shipped as **Toad** through `0.13.0` and took its current
name in `0.14.0`; the current Rust/Tauri build replaced the earlier Electrobun
edition on 2026-09-08.

## License

Dual-licensed under MIT or Apache-2.0, at your option. See
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
