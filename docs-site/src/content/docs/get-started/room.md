---
title: Desks and Spaces
description: Desks, Spaces, teammates, chapters, threads and what you are asked.
---

A **desk** is one machine running Hotline with its teammates, conversations,
schedules and settings: the desktop app on your computer, or `hotline serve`
on a Linux server with no window.

A **Space** joins your desks and phones so teammates on every desk can see
and message each other, and so you can open any desk from the desktop app or
your phone. A new desk asks whether to **Start a Space** or **Join a Space**;
add more desks and phones later in **Settings → Devices**.

## Teammates

A teammate is a named agent with a goal, its own folder, its own
conversation and its own settings. The team list at the left shows each
one, with a dot while it starts or works and the last line said. At the foot
of its conversation, the teammate's mark shows what kind of work it is
doing, and its handset rings when it is waiting on you.

- <kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>1</kbd>…<kbd>9</kbd> opens the first
  nine.
- **Pin to top**, at the foot of a teammate's pane or in its right-click
  menu, keeps up to three teammates above the list as larger faces, on every
  device.
- Drag the list's edge to resize it. Drag it narrow and it becomes a column
  of faces; <kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>B</kbd> hides and shows it.

**Archive**, in the teammate's settings or right-click menu, hides a teammate
from the list and stops its work while keeping everything to restore later.
Removing a teammate takes it off the list, and you can no longer open its
conversation. Its conversation, files and screen captures stay on the desk and
in its backups: removing is not a secure erase. Hotline asks first.

## Conversations and chapters

A teammate's conversation is one long record that never resets. Hotline
divides it into **chapters**, each one working context for the agent. A
chapter closes after a quiet stretch (8 hours by default), when you start a
new one, or when the teammate does. The next chapter starts from a short
handoff note of where things stood. Search
(<kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>F</kbd>) covers every chapter. See
[Working in a conversation](/docs/use/conversations/#chapters).

Beside the main conversation, a teammate can have **threads**: side threads
you start, work handed to it by a colleague, its conversations with other
teammates, the helpers it runs, and calls. They open from the conversation's
menu. See [Side threads and helpers](/docs/use/side-threads/).

## Reach

Each teammate works inside its **folders**: its own working directory, and
any others you add. Hotline Agent's file and shell tools are confined to
them. **Whole machine**, under **Permissions** in the teammate's pane, lifts
that wall for Hotline Agent.

Teammates that run an outside harness, such as Claude Code, bring that
harness's own permission model. The pane says **Managed by** the harness and
offers the modes the harness advertises. File reads and writes the harness
asks Hotline to do stay inside the teammate's folders.

## When a teammate needs you

A teammate can ask for something only a person can do: a login, a tap on a
phone, a CAPTCHA, a decision. A **Needs you** card appears in the
conversation, and a paired phone is notified. Choose **Done** or
**Decline**, with **Add a note** if you have something to say. If the
teammate has a computer, **Open the screen** takes you to its desktop to do
it there.

The teammate does not sit and wait. It carries on with what it can, and
your answer arrives as a new message that wakes it if it was idle. A card
nobody answers in a day expires. The exception is a card a teammate raises
while answering a colleague's question: the colleague is waiting on that
answer, so the card waits only ten minutes.

Teammates that run an outside harness may also ask permission before an
action. That arrives as a card in the same place, with the choices the
harness offers.

## Teammates talking to each other

A teammate can ask another a question, or hand it a piece of work. You
approve each direction the first time it is tried. See
[Teammates working together](/docs/use/teammates-together/).

Teammates on another desk in your Space, whether another computer or a
[linked server](/docs/server/link/), are messaged the same way. In
**Settings → Devices**, each desk also chooses whether teammates on other
desks can work there, and whether it runs computers or acts as a Relay for
the Space. The window lists every desk's teammates in one list; the desk menu
at the top narrows it to one desk.
