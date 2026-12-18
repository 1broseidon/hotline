---
title: Side threads and helpers
description: Talk to a busy teammate about something else, and follow the workers it sends off.
---

A teammate can work on more than one thing at a time. A **side thread** is a
second conversation with the same teammate that you start. A **helper** is
a worker the teammate starts. Both open in the conversation's place, from
the conversation's menu.

## Side threads

Your teammate is in the middle of a long build, and you want to ask it
about something else without derailing it. Choose **More → Start a side
thread** ("Another topic with" the teammate's name, "in parallel").

The thread opens at once in the conversation's place, empty. The first thing you
say in it becomes its title. It is the same teammate, with the same folders,
tools and permissions, but it runs in a context of its own. A new side
thread is told the main conversation's last handoff note and its last few
lines, so it knows what the teammate is busy with. After that, nothing said
in the side thread reaches the main conversation, and the other way round.

The main conversation has one line for each side thread, which opens it.
While a turn of one is running, it is counted with the teammate's other
running threads on the menu key at the top right of the conversation ("3 ≡",
with an amber dot while a thread waits on you), and the menu lists each
thread going now under the conversation. A side thread at rest is reached
from its line, or from **All threads** in the menu. **Back**, or the menu's
**Conversation** row, brings the conversation back.

A side thread lasts as long as the topic does:

- **The teammate never closes it by itself.** It is archived when you tell
  the teammate you are done, or press **End thread** in the thread.
- **A quiet thread is parked.** After three quiet hours, or a restart, no
  agent is running for it, but it stays in the list. Saying something in it
  picks it back up where it left off.
- **An archived thread can come back.** Open it and press **Continue**.

When a side thread is archived, the main conversation keeps its title and a
one-line outcome. A closing note (the goal, what got done, what is still
open, the key files) is written where the teammate's own search can find it,
so the main conversation can ask about it later.

A teammate runs at most three threads at a time. Starting another parks the
one you have left alone longest. Parked and archived threads do not count.

## Helpers

A teammate can hand a piece of its own work to a **helper** (other tools call
it a subagent): a fresh worker that runs as the teammate, in the same folder,
with the same tools and model, but with none of the conversation. The
teammate keeps talking to you while the helper works, and tells you what it
found when the report comes back.

A helper has no line of its own in the conversation; what it found reaches
you in the teammate's words. While one is running, it is counted on the menu
key and listed in the menu. Once the turn is over, the line under the
teammate's reply opens the turn's path as a page of the menu, and the helpers
it started are
there where it started them: helpers started together are one line,
"Started 4 helpers", that opens to each one with how it ended and how long
it took. Open one to read what it was asked, its steps with their times, and
its result, in the conversation's place, while the path stays in the menu. A helper that failed is marked in
red on the line under the reply. Helpers are read-only. Stopping a Hotline
Agent teammate stops its helpers.

A command the teammate left running in the background is the same: a row of
the menu while it runs, a line of its own in the path afterwards.

Hotline Agent teammates start helpers with a tool of their own, up to four
at a time. Claude Code and Codex show their own subagents as helpers the same
way when their adapter reports them; other harnesses show the work as steps
of the teammate's turn.

## All threads

**All threads** in the conversation's menu lists everything beside the open
teammate's main conversation:

- its side threads, and work threads other teammates
  [handed it](/docs/use/teammates-together/#work-threads), first;
- its conversations with other teammates from before 0.50, read-only
  (**Conversation**);
- helpers (**Helper**);
- calls (**Call**).

Each row shows whether it is running, waiting on you, parked or closed, with
its last line. Closed threads fold away at the bottom. A row opens the thread
in the conversation's place, and the list stays in the menu. A permission
card in any thread is answered where it is.

On a wide window the menu stays open beside the conversation until you close
it with its key, and the window remembers. Drag its edge to resize it. In a
narrow window it lies over the conversation. <kbd>Esc</kbd> steps back from a
page to the menu, then closes the menu, then brings the conversation back
from a thread.
