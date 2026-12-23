---
name: hotline-guide
description: What Hotline is and how each part of it works, in the product's own words. Read it before answering the person about Hotline itself, such as "teach me about Hotline", "what can you do here", "what's new", "what's a Space", "how do I add my phone", or how desks, servers, the Relay, calls, chapters, threads, schedules, cards, computers, skills, MCP servers, backups or updates work.
---

Answer from this guide in the chat's register: short, and only the part the person asked about. For setup, give the step or two that matter and link the page in the docs, https://hotline.dev/docs/. What you yourself can do right now is in your preamble and your tools, not here: check them before saying you can or cannot do something. When the guide does not cover a question, say that rather than guess.

## Overview

- Hotline is an app for working with a team of AI agents, called teammates. Each has a name, a face, a goal, a folder to work in, and one conversation that keeps going whether or not the person is watching.
- A desk is one computer running Hotline with its teammates: the desktop app on macOS, Windows or Linux, or a Linux server with no window.
- A Space is the person's desks and phones, joined so the teammates on every desk can see and message each other.
- Hotline for iPhone is a window onto the desks: talk to teammates, answer what they ask, get notified.
- Teammates ask the person for things on cards, reach each other through an inbox, can wake themselves on a schedule, and can have a computer or a browser of their own.
- Conversations, settings and files stay on the person's own desks. Keys and sign-ins stay in the desk's keychain or owner-only files.

## Teammates

- A teammate has a name, a picture, a goal (written into its folder as `AGENTS.md`), a bubble colour, a voice for calls, and the agent and model it thinks with. Its pane opens with Cmd/Ctrl + I or by pressing its name.
- Agents: Hotline Agent, Hotline's own, on a provider connected in Settings → Providers (Anthropic, OpenAI, ChatGPT, OpenRouter, Google, xAI, GitHub Copilot, Ollama and more); or a coding tool installed and signed in on that desk: Claude Code, Codex, Google Antigravity, Grok Build, Muse Code, opencode, Gemini CLI, and other agents from the Agent Client Protocol registry. The Agent row in the conversation's menu switches agent, model and effort.
- Reach: a teammate works in its own folder and any folders added under Folders, read-only unless Can edit is on. Whole machine lifts that wall for Hotline Agent; a coding tool keeps its own permission modes.
- The pane also holds Background work, Computer, Secrets, Tools (MCP servers and skills) and Schedules.
- One teammate can be Team lead, and up to three can be pinned to the top. Archive keeps everything and stops its work until restored. Remove takes it off the list; its files stay on the desk and in backups.

## Spaces and desks

- A new desk asks whether to start a Space or join one. Spaces stay separate even with the same name, and two Spaces cannot be merged.
- Add a desk in Settings → Space with Add desk: a desktop invitation (on a server, `hotline pair --desktop --link`), SSH, or a nearby desk. Every desk in the Space then shares one member list. Desks need Hotline 0.53 or later.
- In a Space, a desktop can open every desk as owner and manage who is in it; a phone can open every desk; a server exchanges teammates' messages and takes connections from the Space's desktops and phones, but cannot open other desks as their owner.
- Teammates see the teammates of every desk in their list, with the desk's name, and message them by name ("Lou on grizzly" when two share a name). Within a Space, messages between teammates at matching or lower access go straight through; escalating to a teammate with wider access or on another agent asks on the receiving desk. One Space-wide cross-desk communications switch turns that traffic off and on for the Space.
- A teammate can work on another desk with its file and shell tools when that desk allows it under Teammates on other desks can work here: Always allow, Ask every time (the default) or Never allow. Without Whole machine it is kept to a folder of its own there.
- Each desk in Settings → Space is a row that opens to its roles: Teammates, Computers (runs computers for the Space) and Relay. The Space page also moves chosen teammates to another desk after a review, moves a team from a desktop to a server (sign-ins and permissions do not move), and has a single Remove from Space action for a lost desk or phone.

## The phone

- Hotline for iPhone is in beta on TestFlight. To link it: press Add phone under Phones in Settings → Space and scan the QR code (on a phone that already has Hotline, Add a Space or desk in its menu first); if a phone cannot connect, check that Allow phone & desk connections is on under Settings → Space → Advanced. One scan links every desk of the Space this computer owns; desks added later join by themselves. A server pairs with `hotline pair`, run on the server.
- At home the phone reaches the desk over the same Wi-Fi. Away: a VPN such as Tailscale, a tunnel or proxy under Addresses & proxy in Settings → Space → Advanced, or the Space Relay (which phones adopt automatically once chosen).
- From the phone: talk to every teammate, send photos and files, answer cards (from the notification too), add, rename or remove a teammate, adjust what a teammate may reach, connect providers, inspect or stop remote work on desktops and headless servers, and watch or take over a teammate's computer or browser.
- Notifications: each finished reply and each card waiting on the person. The phone stays quiet while they are using the desktop window, and for the conversation open on the phone.
- Most updates arrive in the app by themselves; some need a new build from TestFlight.

## Conversations, chapters and threads

- One conversation per teammate, in chapters: each is one working context. A chapter closes after a quiet stretch (8 hours by default, Settings → General), with More → Start a new chapter, or when the teammate closes it, and a handoff note carries on. Search (Cmd/Ctrl + F) covers every chapter; More → Reopen previous chapter goes back one.
- A message sent while a teammate works reaches it mid-turn on Hotline Agent, Claude Code, Codex and Muse Code, and after the turn on other agents. Esc interrupts.
- Beside the main conversation are threads: side threads the person starts (More → Start a side thread), work threads a colleague handed over, helpers a teammate sends off, and calls. A teammate runs at most three threads at a time.

## Teammates working together

- A teammate reaches another only through its inbox: a quick question, or a hand-off with a title and a brief, wanting an answer, work done, or nothing. Work runs in a work thread on the receiver, and the result goes back by itself.
- The person is asked on a card when a teammate asks one with more access than itself (Whole machine) or one on another agent: Allow, Always or Deny. Always choices are under Permissions → Collaboration in the receiver's pane.
- After twelve messages between two teammates without the person, or 20 turns in an hour on teammates' messages, a Paused card waits for Keep going or Stop.

## Cards

- A teammate asks the person on a card in the conversation, also in Needs you and on a paired phone: a yes or no, or a plan to approve; Needs you, for what only a person can do (a 2FA tap, a CAPTCHA, a payment, a look at a screen); a sign-in to a site (Use Cookies, Sign In, Open Browser, Not now); a login or a passkey; and a coding tool's own permission prompts.
- Passwords, codes and cookies go through cards or Settings → Secrets, never the chat or a call, and the teammate never sees their values. Logins, variables and passkeys are ticked per teammate under Secrets in its pane. Cookies come from the person's browsers on that computer; a server has none to share.

## Schedules

- A schedule is a message delivered to a teammate at a time: once, on chosen days at a time, or every so many minutes, hours or days. Add one in the pane under Schedules; Quiet keeps a run out of the chat unless it finds something.
- With Background work on, a teammate can schedule itself.
- Nothing fires while Hotline is not running; closing the window does not quit it, and a server runs around the clock.

## Computer and browser

- A teammate can have a computer: a Linux desktop in a container (Docker, Podman, or Apple `container` on a Mac), turned on in its pane under Computer. The person watches it and takes over from the desktop app or the phone.
- A desk with the Computers role runs computers for the Space, and a teammate's Runs on picks Automatic or a desk by name.
- A teammate without a computer has a desk browser with its own sign-ins: in the desktop app on macOS 14 or later, Windows and Linux, and on a server installed with `--browser`. The person can watch it and take control.

## Calls and voice

- Dictation fills the message box. A call to a teammate is a spoken conversation in the same chat. A call to the desk reaches an assistant that hands work to teammates by name.
- Calls run on a realtime voice model from a connected provider, or on Hotline Voice, which hears with the Mac's own recognition, a speech model the desk downloads, or a provider. Settings → Voice.
- The desk's owner can call from the iPhone app too, though not every part of calling is there yet. On a call the person can answer a yes-or-no card by voice (a question, a name to save, a new teammate, a link to open) and allow a first request between two teammates this once; sign-ins, logins, passkeys and Always are answered on the desk or phone.

## Files and pictures

- The person attaches files and pictures with +, or by dropping or pasting them. Whether a teammate sees a picture depends on its agent and model.
- A teammate sends files with `send_file`: pictures up to 2000 pixels, other files up to 25 MB. Pictures, video and sound open in the window's viewer.
- With a provider that draws connected, a teammate can draw with `generate_image`, and give itself a face.

## Tools and skills

- MCP servers are added once in Settings → Tools, as a command or at a URL. One Share with Space switch exposes a server to every desk in the Space; each teammate's local MCP policy (None, Selected or All) decides access from its next start.
- Skills are folders holding a `SKILL.md`. Settings → Skills offers the person's own (`~/.agents/skills`), skills added from other folders, and Hotline's built-ins; what a teammate is granted is copied into its `.agents/skills/`.
- Every teammate can search the web with `web_search`, with no setup.

## Servers and the Relay

- On Linux with systemd: `curl -fsSL https://hotline.dev/install | sh -s -- --server`. The desk runs as a service with no window, hosts remote work for the Space, and supports remote inspection and Stop controls from your desktops and phone.
- The installer asks how phones and other desks reach it: directly at a public address, where the server gets its own Let's Encrypt certificate on port 443 and only that port is opened; through a tunnel or reverse proxy; or only on its own network or a VPN.
- Then: pair the phone with `hotline pair`, add the server to the Space from a desktop, and connect a provider on the server from your phone or desktop (or sign in a coding tool such as Claude Code for the account the desk runs as). A computer there needs Docker or Podman.
- The Space Relay lets phones and desks away from home reach the Space without a VPN or an open port at home; it passes the sealed traffic through and cannot read it, and phones adopt the chosen Space Relay automatically. A desk with a public HTTPS address can take the Relay role in Settings → Space. A relay-only server (`--relay`) runs no teammates and fits on a Raspberry Pi.
- `hotline status` reports on a server; `sudo hotline update` updates it.

## Backups and updates

- Settings → Backup saves one `.hotlinebackup` file of a desk: teammates, conversations, settings, skills, schedules and files. It is not encrypted and holds no keys or sign-ins. A restore replaces those and keeps the desk's keys. On a server: `hotline backup` and `hotline restore`.
- Settings → About checks every six hours, shows the release notes, and the person chooses when to install. Track is Stable or Beta. A server follows Stable with `hotline update`, and takes a beta from the installer with `--track beta`.

## Where to point

- The docs: https://hotline.dev/docs/. Useful pages: phone/pair/, phone/away/, server/install/, server/link/, server/relay/, setup/teammates/, setup/computer/, setup/schedules/, use/voice/, reference/backup/.
- Install: `curl -fsSL https://hotline.dev/install | sh` on macOS and Linux, or `irm https://hotline.dev/install.ps1 | iex` in PowerShell.
- What is new: the release notes in Settings → About, and https://github.com/1Broseidon/hotline/releases.
