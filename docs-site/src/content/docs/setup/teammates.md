---
title: Teammates and drivers
description: Hotline Agent, the coding tools Hotline can run as teammates, and what each teammate's pane controls.
---

Every teammate runs on one of two kinds of driver.

## Hotline Agent

Hotline's own agent, running inside Hotline on an AI service you
[connected](/docs/setup/providers/). It has file tools and a shell confined
to the teammate's folders, Hotline's own tools (asking you for help,
messaging a colleague, scheduling itself, searching the web, drawing), any
MCP servers you grant, and helpers it can send off. Pick its model and
reasoning effort from the **Agent** row of the conversation's menu.

## A coding tool you already have

Any of these runs as a teammate, with its own login, tools and permission
modes:

| Teammate | Needs on this machine |
| --- | --- |
| Claude Code | the `claude` CLI, and `npx` |
| Codex | the `codex` CLI, and `npx` |
| Google Antigravity | `agy` 1.5.26 or newer; without it, the registry's own release |
| Grok Build | `grok` (Grok Build 2.0), or the older `cursor-agent` or `grok` 1.x |
| Muse Code | the `muse` CLI, Muse Code 1.4.16 or newer |
| opencode | `opencode` |
| Gemini CLI | `gemini` |

Hotline also reads the [Agent Client Protocol](https://agentclientprotocol.com)
registry of published agents once a day, so other agents that speak it show
up in the picker as they appear. A row the machine cannot start says what is
missing, usually a CLI that is not installed, or installed for another
account or outside the `PATH` Hotline sees.

Hotline does not install the CLIs above for you. `npx` fetches the small
adapter that Claude Code and Codex speak through; the others above speak
to Hotline themselves. An agent the
registry publishes as a ready-made download is fetched the first time it
starts, checked against its published checksum when there is one, and kept
in the data directory.

Claude Code signs in with its own account, through Claude Code itself.
Hotline runs the `claude` CLI you installed and never asks for or holds your
Claude login.

The agent's page shows the model and effort the tool advertises. On the teammate's **Settings** page, **Permissions** says
**Managed by** the tool and
offers the modes it advertises; Hotline passes them on rather than inventing
its own. File reads and writes the tool asks Hotline to do stay inside the
teammate's folders. A tool's own shell is not confined by Hotline: choosing
one trusts its permission model.

A message you send while a Claude Code or Codex teammate is working
reaches the task it is on. Other tools read it when they finish the turn.

### Muse Code

Hotline runs the Muse Code you use in your terminal, as `muse acp`, with
your own Muse login. That needs Muse Code 1.4.16 or newer, where `muse acp`
is on by default; `muse --version` says which you have. Signed out, its
row's **Sign in** runs Muse's own login: approve the code it shows in your
browser. `muse login` in a terminal does the same.

The agent registry also publishes Muse Code as a download. Hotline does not
list that one: Muse Code is always your own `muse`.

### Grok Build

Cursor's agent CLI and xAI's Grok CLI are now one tool, Grok Build 2.0, and
Hotline has one Grok Build agent for it. It runs whichever of them this
machine has, newest first. On an older Cursor or Grok CLI, **Settings →
Updates** offers a switch to Grok Build 2.0 on the Grok Build row; nothing
changes until you press **Switch**. With both older CLIs installed, a
teammate that came from Cursor keeps the Cursor one and every other
teammate keeps Grok.

Teammates that ran on Cursor move to Grok Build when Hotline updates, with
their model, effort and permission mode. A teammate that was in Run
Everything says once that it is now in Always approve. If Grok Build does
not offer the model or effort, the teammate uses Grok Build's default and
its chat says so once. Each starts a new Grok Build session; its chat history stays.

Grok Build's **Always approve** permission mode (Cursor's **Run
Everything**) lets it run its tools without asking. What Grok Build still
asks in that mode, such as its own ask rules or a question for you, comes
as a permission card as usual. If your Grok settings forbid the mode
(`disable_bypass_permissions_mode` in `requirements.toml`), picking it says
"Blocked by Grok Build settings", and a teammate already in it starts
asking and says so once. If Grok Build is set to approve
everything in its own settings, the teammate's chat says so once while it
stays that way.

**Settings → Providers → New teammates → Agent** sets which agent a
new teammate starts on, and **Model** which model, when that is Hotline Agent.

## Switching agents

The **Agent** row at the foot of the conversation's menu names the agent a
teammate runs on and its model, and opens that agent's page: its effort,
fast mode where the model has one, its models, and the plan it reports.
Back from there is the list of agents: Hotline Agent, Claude Code, Codex,
Google Antigravity, Grok Build and Muse Code, those ready first, then those
that need setting up, each with the one key that does it (**Sign in**,
**Set up**, or **Connect** for Hotline Agent without an account). **Sign in** runs the
agent's own login right on its row, in your browser or in a small terminal
over the window (with **Open** and the address's host when it shows a
sign-in link), and leaves the teammate where it is; signed in, the agent
moves to Ready the next time the list opens. **Set up** opens these docs,
for every agent: Hotline installs no agent itself. Signing in happens at the
desk, not from the phone. Press a
ready agent to move the teammate there; a teammate in the middle of a turn
finishes it first. Every other agent the registry lists is under **Other agents**: they
are less tested and may break.

If the new agent does not start, the teammate goes back to the agent, model
and effort it was on and starts there again. The conversation gets one quiet
line, and the agent's row says why (**Didn't start**, **Needs sign-in**)
with the key that fixes it. A message sent while a switch is under way waits
for it to land or go back.

## The teammate pane

Open it with <kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>I</kbd>, or by pressing the
teammate's name at the head of the conversation. From the top:

- **The card**: its picture, **Name** and **Goal**, each edited in place,
  the **Bubble** colour of its messages, **Team lead**, and its **Voice** on
  [calls](/docs/use/voice/). The goal is written into its working directory
  as `AGENTS.md`.
- **Folders**: see below.
- **Permissions**, what it may reach: **Whole machine** (Hotline Agent) or
  the tool's own modes; **Background work**, whether it may schedule its own
  wakes; **Collaboration**, which colleagues may hand it work, each with
  **Revoke**; and **Local addresses**, the ones its browser may open without
  asking, each with **Remove**. See
  [Desk browser](/docs/setup/browser/#local-addresses).
- **Computer**, the machine: a desktop of its own. See
  [The computer](/docs/setup/computer/).
- **Secrets**, what it signs in with: logins, passkeys and your shared
  cookies, whichever browser it has. See [Sign-ins](/docs/setup/sign-ins/).
- **Tools**: which MCP servers and skills it gets, and what attached at its
  last start. See [Tools, skills and web search](/docs/setup/tools/).
- **Schedules**: see [Schedules](/docs/setup/schedules/).
- **Inbox**: messages and handoffs between this teammate and its colleagues.
- At the foot, **Pin to top**, **Archive** (which hides the teammate and stops
  its work while keeping its conversations and files to restore later) and
  **Remove teammate…**.

Changing anything a teammate's session is built from (its folders, reach,
tools, background work, goal or driver) restarts the session. The
conversation keeps going from where it was.

## Folders

A teammate's own folder is its working directory, shown as **Main
workspace** when Hotline made it. **Choose another folder** moves it to a
project of yours.

**Add folder** gives it more: a repository it should read, or a second
project it may edit, without **Whole machine**. Each extra folder is
read-only unless you turn on **Can edit**.

- Hotline Agent's file tools and shell open each one read-only, or
  read-write with **Can edit**, and nothing outside them.
- A coding tool is passed the folders when it accepts extra folders, and
  keeps its own permissions over them.
- A teammate's computer sees them under `/home/agent/folders`.

Your home folder, `/`, Hotline's own data and the teammate's own folder
cannot be added.
