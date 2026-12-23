---
title: Tools, skills and web search
description: Add MCP servers and skills to the desk, share servers across a Space, grant them to teammates, and set up web search.
---

A teammate's tools come from four places: Hotline's own tools, which every
teammate has; MCP servers and skills you add to the desk (or share across your
Space) and grant per teammate; web search; and, for a teammate with one, its
[computer](/docs/setup/computer/).

## Hotline's own tools

Every teammate, whichever driver runs it, has these in its main
conversation:

| Tool | What it does |
| --- | --- |
| `request_human` | Asks you for something only a person can do, as a **Needs you** card. It does not wait: your answer arrives later as a message. |
| `send`, `read_inbox`, `update_inbox`, `list_teammates` | Puts an item in a colleague's inbox, reads and sorts its own, and sees who is idle, working or waiting. A request to a colleague with more access (a Hotline Agent teammate with **Whole machine**, from one without), or to one that runs on another agent, from a teammate without **Whole machine**, waits for you to allow it. See [Teammates working together](/docs/use/teammates-together/). |
| `send_file` | Sends you a file in the conversation: a report, a chart, a screenshot of its computer. Pictures up to 2000 pixels, other files up to 25 MB. |
| `react` | Puts an emoji on your last message instead of a reply. |
| `open_link` | Opens a link in your own browser when you ask for it — your default, or the one you name ("open it in Brave") — at once at that desk, or after you tap Yes on a card when you ask from your phone or another desk. What a teammate opens to work on goes in its own browser. |
| `browser` | Drives its [desk browser](/docs/setup/browser/), for a teammate with no computer. |
| `ask_cookies` | Asks you to sign its browser in to one site, on one card. See [Sign-ins](/docs/setup/sign-ins/#when-it-asks). |
| `web_search` | Searches the web. See [Web search](#web-search). |
| `generate_image`, `set_avatar` | Draws a picture, and sets its own profile picture. See [Pictures](/docs/use/images/). |
| `search_thread`, `list_chapters`, `new_chapter`, `resume_chapter` | Searches its own history, including earlier chapters, side threads and calls, and opens or reopens a chapter. |
| `schedule`, `loop`, `list_schedules`, `cancel_schedule`, `update_schedule` | Wakes itself later, on chosen days or on an interval, with **Background work** on, and makes one of its jobs quiet or not when you ask. See [Schedules](/docs/setup/schedules/). |
| `computer_status` | Says whether its computer is ready or still downloading. |
| `desk_list`, `desk_ls`, `desk_read`, `desk_grep`, `desk_glob`, `desk_write`, `desk_edit`, `desk_shell` | In a Space, checks which other desks allow cross-desk work and reads, searches, edits files or runs short commands there under that desk's **Teammates on other desks can work here** setting in **Settings → Devices**. Without **Whole machine**, work is confined to a folder of the teammate's own on that desk. |

In a [side thread](/docs/use/side-threads/), or a work thread a colleague
handed it, a teammate has the same tools except `new_chapter` and
`resume_chapter`, since chapters belong to the main conversation. It also
has `archive_thread`, to close the thread when the work is done.

Hotline Agent also has its own file tools and shell, confined to the
teammate's folders, and `subagent` to send work to a
[helper](/docs/use/side-threads/#helpers). Coding tools such as Claude
Code bring their own.

## MCP servers

Tools from elsewhere reach a teammate through the
[Model Context Protocol](https://modelcontextprotocol.io). Servers are added
once, on the desk, under **Settings → Tools → MCP servers**, and granted per
teammate. A server **Runs**:

- **As a command**: a program the desk starts and speaks to over stdio.
  Give it the command and any **Environment** variables it needs, one
  `NAME=value` per line, kept in the keychain.
- **At a URL**: a server that speaks streamable HTTP. **Signs in** is one of:
  - **No sign-in**;
  - **With an account**: OAuth. Hotline completes the sign-in in your
    browser and keeps the tokens;
  - **Token**: a token you paste, sent as a bearer token;
  - **Header**: a token you paste, sent in a header you name.

  Tokens are kept on this machine, bound to that server's address. On a desk
  on a server, the browser can't reach the server's own address, so the
  desktop app catches the browser's return for it and the sign-in finishes
  as it would on this computer. If the port it needs is in use on your
  computer, or the browser did not come back, approve the sign-in, then
  paste the address of the page you land on (it won't load, and that is
  expected) and choose **Finish sign-in**.

Removing a server takes its tools away from every teammate on their next
start.

### Grant servers to a teammate

In the teammate's pane, under **Tools → MCP servers → Grant**:

- **None**: the default for new teammates.
- **Selected**: only the servers ticked below.
- **All**: every server on this desk, including ones added later.

A grant takes effect on the teammate's next start. Coding tools such as
Claude Code receive the same grants through Hotline, alongside whatever
tools the tool configures for itself. Under the grant, the pane lists what
actually attached at the last start.

### Share across Space

In a Space, **Settings → Tools** also shows **Shared in *Space***. Switch a
server on to offer it to every desk in the Space (sharing starts off). A
teammate set to **All** gets it, one set to **Selected** gets it once you tick
it, and one set to **None** does not. Shared servers run on the desk that owns
them, with its sign-ins. **From other desks** lists the servers other desks in
the Space share.

## Skills

A skill is a procedure a teammate reads when a task calls for it: how to
cut a release, how to work a computer, the thing you asked for twice last
week. It is a folder holding a `SKILL.md`, in the
Agent Skills format other agents read too.

**Settings → Skills** has:

- **Folder**: the **Location** of your skills (`~/.agents/skills` by default,
  the folder other agents on this machine read), with **Change…** to pick
  another.
- **Your skills**: each skill in that folder. Switch one on to offer it to
  teammates, or choose **Make all available**. Edits there reach a teammate at
  its next start.
- **From other folders**: a skill from anywhere else. **Add a skill folder**
  copies it into Hotline's data directory.
- **Built in**: Hotline's own procedures, which every teammate has.

Grant what is offered in the teammate's pane, under **Tools → Skills**, with
the same **None**, **Selected** and **All** as servers. Hotline copies the
granted skills into the teammate's working directory under
`.agents/skills/`, so every driver can read them, and removes its copies when
a grant is taken away. Skills you or the teammate wrote there yourselves are
never touched.

## Web search

Every teammate can search the web with `web_search`, with no setup. Each
search asks several search providers at once (Parallel, Exa, Keenable and
Firecrawl) and merges their answers, so one weak provider does not decide
the result. Only the query is sent.

**Settings → Tools → Web search** lists the providers. Switch one off to
stop every teammate using it. Open a provider to save your own **API key** in
the keychain: a provider with a key counts for more and lifts its
free rate limit.

**SearXNG** is a search engine you run yourself, or one you trust. It is off
until you set it up: **Set up** takes the instance's address, such as
`http://localhost:8888`, and a key if your instance sits behind a gateway
that wants one (sent as `Authorization: Bearer` and as `X-API-Key`). Then
switch it on, and every search asks it beside the others. The instance must
serve JSON: add `json` under `search.formats` in its `settings.yml`, or it
answers 403 and Hotline says so.
