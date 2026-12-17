---
title: Working in a conversation
description: Sending, steering and stopping a teammate, replies and reactions, attachments, search and chapters.
---

Each teammate has one conversation that goes on for as long as the
teammate exists. This page covers what you can do in it.

## Send, steer, stop

Type in the message box and press <kbd>Enter</kbd>
(<kbd>Shift</kbd> + <kbd>Enter</kbd> starts a new line).

While the teammate is working, its mark in the message box moves with the
kind of work it is doing, beside the teammate's own words for what it is
on. Press it to follow the turn's steps on a page of the conversation's menu.

Once the turn is over, a line under the reply says what the turn left
behind, then the sites of the web pages the teammate opened for it, as a
small stack of their icons, then how long it took. Hover the icons for the
sites' names. Press the line to open the turn's path: the pages it opened
come first, under **Sources**, each opening in your browser, then its
steps.

A source is a page the teammate actually opened, with a fetch, a command
or its browser, or read through a web search that hands it the pages'
content, as Claude Code's own search does. The results of a search that
only lists titles and links, as Hotline's does, are not sources until it
opens one: they stay with the search in the path, where opening it lists
them and marks the ones it went on to read. Pages on your own computer or
local network, such as `localhost`, are not counted.

You do not have to wait for it to finish:

- **Send another message** and it reaches the teammate while it works. On
  Hotline Agent, Claude Code, Codex and Muse Code it joins the task already
  in hand; other agents read it when they finish the turn.
- **Interrupt** the turn with <kbd>Esc</kbd> in the message box, or the
  stop key beside it. If the teammate was answering a colleague's question,
  the colleague is told you interrupted the answer and can ask again.
  **More → Stop the session** stops the agent altogether; your next message
  starts it again.

When a turn fails at the network, at the provider or on a rate limit, its
error card offers **Try again**. That runs the same request again without
repeating your message.

## Replies, reactions and copying

Hover over a message for its one bar: **React**, **Reply** and **Copy**, or
right-click it for the same actions as a menu. **Copy** takes the table or
code under the pointer, or else the whole message. With a few words
selected, right-click copies just those.

- **Reply** quotes the message above the box ("Replying to…"). Press
  <kbd>R</kbd> on a teammate's message to do the same from the keyboard, and
  <kbd>Esc</kbd> to stop replying. Clicking a quote in the conversation goes
  back to the message it quotes.
- **React** offers six emoji, the same ones as on the phone.

## Tables and code

Tables, code and diagrams sit inline in the bubble:

- A table's numbers stand right, and its sources show as site chips.
- Code names its language, and its file when the fence gives one
  (`` ```rust src/lease.rs ``), and colours its syntax. A block of one line
  wraps.
- A diagram that branches is drawn. A straight-line flow is written as one
  line of steps.
- A `[!WARNING]` or `[!CAUTION]` quote is an amber callout. `[!NOTE]`,
  `[!TIP]` and `[!IMPORTANT]` read as plain text.

A table or code block too wide or too long for the bubble is cut: what fits,
faded at the edge, and a line saying what it is ("Table · 7 rows · 8
columns", "24 lines"). From the keyboard, a table or code block takes the
focus and <kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>C</kbd> copies it.

### The open view

Click a table, code block or diagram to open it in the conversation's place.
Pictures, captures of a computer's screen and opened files open the same
way. The band at the top has **←** back (or <kbd>Esc</kbd>), who said it and
when, what it is ("Rust · src/lease.rs · 48 lines") and **Copy**; the
sentence that introduced it is its caption.

- A table stands at its own width, with its head row held as it scrolls.
- Code is numbered here.
- A diagram zooms with a pinch or <kbd>⌘</kbd>/<kbd>Ctrl</kbd>-scroll and
  pans with a drag. **Source** shows what it was written in.

## Link previews

A link gets a card: the site, the title and two lines about the page, with
its picture when it has one. The desk fetches them over https, never from a
local address. **Settings → General → Conversations → Link previews** off
draws no card, picture or site icon, and the desk contacts no site a
teammate linked to.

## Attach files and pictures

The **+** beside the message box (**Attach a file**) adds files. You can also
drop them on the window or paste them. A pasted screenshot becomes an
attachment named "Pasted image" and the time. See
[Pictures](/docs/use/images/) for what a teammate can see in an image.

A teammate can send you files back with `send_file`: a report, a chart, a
screenshot of its computer. A picture shows in the conversation; a PDF opens
when you press **Open**; any file can be saved where you choose. Nothing
opens by itself.

## Search

<kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>F</kbd>, or the magnifier in the title
bar, searches the open teammate's conversation, every chapter of it
(**Here**), or every teammate's (**Everywhere**). With nothing typed, the
search lists the chapters themselves, each with its handoff note.

## Chapters

A model can only hold so much at once, so a conversation is divided into
**chapters**. Each chapter is one working context for the agent. You see a
chapter as a divider across the conversation with a title and a time.

A chapter closes in one of three ways:

- **After a quiet stretch.** **Settings → General → Conversations → Start a
  new chapter after** sets how many quiet hours that takes. The default is
  8. Quiet time counts from the last message, and a turn still running is
  never cut off.
- **When you ask.** **More → Start a new chapter** closes the current one
  now. Do this when you change subject, so the teammate starts clean.
- **When the teammate asks.** A teammate can close its own chapter when it
  finishes a piece of work.

When a chapter closes, a model writes a **handoff note**: the title, the
goal, the outcome, what is still open, the decisions made and the files
touched. The next chapter starts from that note and the last few lines, not
from the whole history. The teammate can still search its earlier chapters
when it needs something from them.

**More → Reopen previous chapter** goes back one chapter: the teammate picks up the
context it had there. You can go back only one step, and only to a chapter
that ran on the same agent; when you can't, the menu item says why.

A long piece of work stays in one chapter. When a Hotline Agent teammate
fills its model's context in the middle of a turn, it makes room and
carries on in the same chapter. Claude Code, Codex and the other harnesses
manage their own context.

## More

The **More** menu in the conversation's header also has:

- **Start a side thread** and **Threads**: see
  [Side threads and helpers](/docs/use/side-threads/).
- **Reveal working directory**, which opens the teammate's folder.
- **Show teammate**, which opens its pane
  (<kbd>⌘</kbd>/<kbd>Ctrl</kbd> + <kbd>I</kbd>, or press the teammate's name).
- **Remove teammate…**, which takes the teammate off the list after asking.
  Its conversation, files and screen captures stay on the desk and in its
  backups.
