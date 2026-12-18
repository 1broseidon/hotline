---
title: Your first teammate
description: Starting or joining a Space, getting an agent ready, naming a teammate and saying hello.
---

A new desk first asks **Start or join a Space?**:

- **Start a Space** names your Space (**Personal** by default) and opens this
  computer's desk.
- **Join a Space** links this computer with a desk you already run, another
  desktop or a [Linux server](/docs/server/), by pasting an invitation
  (`hotline pair --desktop --link` on a server), picking a nearby desk, or
  choosing **Pair over SSH**.

After that, **Welcome to Hotline** opens. Press **Start** (or **Connect**
beside **Team on another desk?** to add an existing desk first). Setup has two
steps.

## 1. Pick an agent

On **Get an agent ready**, connect at least one agent for teammates to run on:

- **Hotline Agent**, Hotline's built-in agent, on an AI service you connect:
  Anthropic, ChatGPT, OpenRouter, xAI, Ollama, GitHub Copilot and more. Sign
  in with an account you already have, or paste an API key. Keys and sign-ins
  stay in your computer's keychain or in files only your account can read,
  never in a conversation or a file a teammate can read. See
  [Providers and keys](/docs/setup/providers/).
- **Your own agents**: coding tools already installed on this computer, such
  as Claude Code, Codex, Google Antigravity, Grok Build and Muse Code (plus
  **Other agents** from the Agent Client Protocol registry). They use your
  own login with that tool; press **Sign in** on a row if one needs it. If an
  agent on this computer is already ready, setup spots it automatically.

Press **Continue**. You can pick differently for any teammate later.

## 2. Create a teammate

On **Meet your first teammate**, give your teammate a **Name** (the die rolls
a new name and drawn face), confirm what it **Runs on**, and pick what it
**Helps with**: **Anything**, **Code**, **Research**, **Writing**, or
**Custom** to write a goal in your own words. For coding tools, the goal is
saved in its working directory as `AGENTS.md`.

Press **Create** to open the conversation. Later teammates are added with
<kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>N</kbd> or the **+** at the foot of the
team list (in a Space with several desks, pick which desk the teammate lives
on at the top of the pane). Behind **More**, that form also has:

- **Model**: which model a Hotline Agent teammate uses.
- **Folder** and **Also reads**: its working directory (leave it blank and
  Hotline makes one in the data directory) and any extra folders it may read
  or edit. See [Folders](/docs/setup/teammates/#folders).
- **Whole machine** (Hotline Agent), **Background work** and **Computer**.
- **Picture**: a drawn face, or its initial.

## Say something

The teammate takes a seat in the team list. Type in the message box and
press <kbd>Enter</kbd> (<kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line).
The teammate starts, reads its folder, and works. A card under the header
follows its steps, and the answer lands in the conversation.
<kbd>Esc</kbd> interrupts a turn.

You can leave. The conversation carries on, and a toast tells you when the
teammate finishes or needs you.

## Where next

- See what to use it for: [Common workflows](/docs/use/workflows/).
- Understand desks and Spaces: [Desks and Spaces](/docs/get-started/room/).
- Give it tools: [Tools, skills and web search](/docs/setup/tools/).
- Give it a desktop: [The computer](/docs/setup/computer/).
- Have it wake itself: [Schedules](/docs/setup/schedules/).
