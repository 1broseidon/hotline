<p align="center">
  <img src="assets/hotline-tile.svg" width="88" height="88" alt="Hotline">
</p>

<h1 align="center">Hotline</h1>

<p align="center">
  <strong>A self-hosted room for your AI agent team — on your desktop, server, and phone.</strong><br>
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

Most AI tools give you one chat, with one assistant, welded to one tab or one
cloud. Hotline gives you a room on your own hardware: a named roster of
persistent agents that run on your subscriptions, API keys, or local models —
whether they are researching, monitoring on a schedule, driving a browser,
managing ops, or writing and reviewing code.

Each teammate has its own workspace, permissions, and ongoing conversation.
Teammates can see who else is in the room, message each other directly, and
hand off work — even across linked desks, like a laptop paired with a headless
Linux server at home.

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
([pairing docs](https://hotline.dev/docs/phone/) — Android coming soon).

## What you get

- **Named teammates that work together.** Give each agent a role, a folder, and
  explicit grants. Teammates coordinate through async inboxes and run background
  jobs on schedules while you are away.
- **Any model, or bring your own harness.** Mix Anthropic, OpenAI, Google, xAI,
  OpenRouter, or local Ollama/vLLM on Hotline's built-in agent — or plug in
  Claude Code, Codex, Antigravity (`agy`), opencode, or any ACP agent under the
  subscriptions you already pay for.
- **Security without breaking workflow.** Credentials and API keys stay in your
  keychain and never pass through the model. When an agent hits a sign-in wall,
  2FA prompt, or CAPTCHA, it sends an in-line card to your desk or phone so you
  handle it directly. You can also grant a teammate its own **passkey** (for
  example, its own GitHub passkey) instead of sharing yours.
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

- Hotline's built-in agent runs sandboxed (`bwrap` on Linux, macOS sandbox,
  shell tool disabled on Windows). External harnesses like Claude Code, Codex,
  and opencode use their own sandboxes.
- Permissions and folder grants are set at the desk and cannot be widened from
  the phone.
- The phone app is currently iOS (TestFlight while App Store review is
  underway), built in Expo with Android planned.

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
