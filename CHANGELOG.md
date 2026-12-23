# Changelog

All notable changes to the Hotline desk are recorded here. Entries before
0.14.0 were written when the app was called Toad and are left as they were.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [Semantic Versioning](https://semver.org/). A tag
`desktop-vX.Y.Z` on this repository is what builds and publishes a release.

## [Unreleased]

### Added

- Antigravity and Grok Build accept text corrections while a teammate works. Grok queues messages with attachments until the next turn.
- Add a desk once for the whole Space. Settings → Space & Devices shows members, recent changes, a shared communication switch and removal for lost devices.
- Eligible owner-paired desktops join the Space after the desk verifies their identities and current grants.
- Settings → Space & Devices groups desks by Space and offers Finish setup for teammate links without owner access.
- A Space QR code grants a compatible phone owner access to eligible desks, including later additions on reconnect. Single-desk pairing remains available.
- The Linux server installer accepts `--server --track beta`. Stable remains the default.
- Spaces group desks in the team list. Member desks link automatically within their Space. Leaving keeps local teammates and history. Rejoining does not restore old approvals or undelivered mail.
- Invite another desk and choose a Relay for your Space.
- A teammate's computer can run on another desk in its Space. Turn on Run teammates' computers here in Settings → Computers; each teammate's Computer settings then offer Runs on, Automatic or a desk by name.
- A teammate can work on another desk in its Space, a Hotline Server included, with the file and shell tools it has at home. Each desk keeps its own setting, Teammates on other desks can work here: Always allow, Ask every time (the default) or Never allow. Settings → Space & Devices shows it under every desk of the Space, and you can change any desk's from any desktop of the Space or your phone. A request's card shows on every window and phone of yours; the first answer counts, and the others say who answered. A teammate without Whole machine is kept to a folder of its own on that desk. Each desk's Recent activity opens from its row's menu.
- A Space computer's screen and files open from any desk in the Space.
- Share individual MCP servers with your Space in Settings → Tools. A teammate’s All setting covers future shares too.
- Archive a teammate from its menu. It keeps everything it had, leaves the team list and does no work until you restore it. Settings can archive a quiet teammate after a time you choose.
- Owners can inspect and stop work from other desks on a Hotline Server.
- A native Antigravity teammate can be set to Always approve. It is off by default.
- Each desk in Settings → Space & Devices is one row that opens to its roles (Teammates, Computers, Relay), its work setting, Recent activity and removal. Several rows can be open at once. Recent activity and the Space's Recent changes open in a sheet.
- A new desk starts with its own Space and can join another.
- Coming from 0.52, one page brings the computers you already paired into your Space. Each joins by itself: at once, when it is updated, or when it is back online. Another desktop asks on its own screen first. Settings → Space shows what each is waiting for, and its teammates stay in your team list meanwhile.
- Your phones come along on the same page. An updated phone then opens every desk of the Space, with nothing to delete or scan again.
- Archived teammates are one list for the whole Space, at the end of the team on desktop and phone. Each is read or restored on the computer it ran on.
- Move chosen teammates between desks of a Space from Settings → Space & Devices, after a review of what moves. Their schedules hold until the move starts.
- A Space can choose a desk as its Relay. The choice is signed, and each desk registers on its own sealed route.
- A picture, video or sound a teammate sends as a file opens in the window's viewer, up to 25 MB.
- A first server install asks once how phones and other desks reach the server: directly at a public IP or hostname, through a tunnel or reverse proxy, or only on this network or over a VPN. Enter takes the answer the address suggests, and `--reach direct|proxy|private` answers without a terminal. Behind a tunnel or proxy the desk listens on 127.0.0.1 with its own certificate and needs no open port.
- `hotline serve --tls letsencrypt` gets and renews the server's own Let's Encrypt certificate on port 443, the port it already serves, so a server on a public address needs only that one port open and no certbot. It starts with its own certificate and switches when Let's Encrypt's arrives. An IP address gets six-day certificates. A renewed certificate is kept only as Let's Encrypt's certificates and the key the server made, once its chain leads to a trusted root for the public URL's host. A failed renewal keeps the current certificate, retries after a wait that grows from five minutes to about an hour or as long as Let's Encrypt asks, and `hotline status` says which certificate is served and what to check. No email address is sent; the address appears in public certificate logs. Only releases that keep the port permission from the programs they run are given port 443 and `--tls letsencrypt`; the installer and `hotline update` read that from the release's binary.
- Reached directly, a first server install suggests port 443 and asks whether to set up `--tls letsencrypt` (only `--letsencrypt` does it without a terminal), then says the one thing left is to open TCP port 443, with the command for the machine's firewall. It is the installer's one certificate route: it never runs certbot, and certificate files a unit already names with `--tls-cert` and `--tls-key` stay as they are, yours to renew. An installed server keeps its port and certificate unless you pass `--letsencrypt` or `--no-letsencrypt`. A re-run keeps the previous version and unit until the new desk holds its port.
- A server given `--tls-cert` and `--tls-key` serves a renewed certificate to new connections without a restart. A replacement it cannot use is refused with one line in the log, and the old certificate stays.
- `hotline status` says who issued a server's supplied certificate and when it expires, and warns from two days before.
- The Linux server installer offers Node.js when the desk has none, since Claude Code and Codex need Node.js 22 or later. It installs the system's package when that is new enough and otherwise names NodeSource's; `--node` and `--no-node` answer without a terminal.
- Settings → Agents shows the agents on the desk or server you chose: which are signed in, their versions and updates, and which still need installing. The agent a new teammate starts with is set there too.
- Sign in to Claude Code, Codex and other agents on a server or another desktop from your own computer or your phone. Codex shows a code to type on its page, and Antigravity a terminal with a link and a place to paste its code. For the others the page opens in your browser and the sign-in goes back to the desk by itself.
- Everything waiting on you is one Needs you list on every desk and phone. A card offers Allow for with a time you pick, Always or Deny.
- Settings → General keeps the Space's name, your name, the accent and the conversation rules for every desk in the Space.
- A draft a teammate writes for you to copy out shows on its own sheet with Copy, folding when long. A card of figures is drawn as a card.
- Settings → Appearance offers four themes, Slate, Sand, Midnight and Plum, each with a light and a dark palette. Mode chooses System, Light or Dark.

### Changed

- A teammate opens a link in your browser on its desk when you ask for that from your phone or another desk, after you tap Yes on a card that names the site, the browser and the desk. Before, it refused unless you were at that computer.
- Check Allow cross-desk communications after upgrading. One Space switch replaces individual pauses. Earlier MCP shares require sharing again on updated desks.
- Desk invitations replace nearby discovery. Move selected teammates between desks in place of the earlier Move Home action.
- A 0.53 desktop requires 0.53 or later to open or link another desk. Teammate links from before Spaces are made again when both desks are in your Space, and what teammates may do across them is asked about again. A teammate-only link does not grant owner access.
- Either end can reconnect a teammate link. Add a desk now opens inside Settings → Space & Devices.
- Space & Devices lists each desk and phone once. Connection and Tools hold network and sharing settings.
- Settings is ordered by whose each page is: the Space at the head, the chosen desk's pages under the desk switch, and this computer's own pages (Appearance, Updates, Backup, About) labelled as its own.
- Picking another agent while a teammate works stops the run as Stop does and moves the teammate at once.
- Updates are on Settings → About, with the version, the track and the release notes. The Updates page is gone.
- A screen capture is kept as a file beside its conversation and shown as a small picture that loads whole when pressed.
- A removed teammate's conversation, side threads, runs and search results are refused to every desk and phone. Its conversation, files and captures stay on disk and in backups, and the question before removing says so.
- The desk's windows never leave their own page and open no windows of their own. Links still open in your browser.
- When a teammate's activity words change, the line eases to its new width and the words fade, with one pass of light. Teammates are asked to keep it to a few words.

### Fixed

- Five messages that sent you to Settings → Devices now name Settings → Space.
- Stop ends an agent that has not ended its turn within five seconds and starts the teammate again in the same conversation.
- Hotline no longer waits on a crowded temporary folder before it quits.
- When a desk does not let teammates from other desks work there, the teammate now points you to Settings › Space, on that desk's row. Before, it named a Devices page that no longer exists.
- Claude Code that is signed out says so and offers Sign in. Before, it looked ready and refused the first message.
- A question a teammate's helper asks stays up until you answer it or ten minutes pass. Before, one asked after the teammate had replied never showed, and one already up went away when the teammate's turn ended or you sent a message.
- A phone or another desktop no longer takes a desk for gone while the desk is busy with something slow, and Allow or Deny goes through at once whatever else is being done for that teammate.
- A question a scheduled job asks shows in the run that asked it, with its answer keys. The run says it needs you and stands open until you answer. Before, the job's page said it needed you and showed nothing to answer.
- A Space lists its computers in one order, the order they joined, on every desk and phone.
- An agent, command, tool server or browser the desk starts is given none of the desk's own open connections. On a Mac, one started at the wrong moment could keep one and answer on it.
- A desk that is slow to answer opens on the first try. Before, a Linux desk with a slow keyring was hung up on after five seconds and shown as unreachable for up to five minutes at a time, while phones could still reach it. A desk whose link comes back is opened again within seconds.
- Reading saved keys no longer holds up a desk's other connections.
- The server installer can finish and explain how to fix the service’s PATH if Node.js was installed but the service still cannot find it.
- Answers to side questions appear in work threads. Stop takes precedence over a late refusal of a correction.
- A change to the Relay cannot undo a separate decision to turn communications off. Conflicting Relay choices at the same revision resolve to a cleared Relay so phones can receive later removals.
- Desk admission and revocation run in order. A shared MCP grant for selected servers stays bound to the desk that offered them.
- Settings → Space & Devices offers Pair again for older pairings that cannot read a Space.
- A sign-in returns to the desk that started it, even if you switch desks while signing in.
- Control borders and radio dots line up on standard-density displays.
- Hotline on Linux no longer crashes when cookies are shared with a browser that has closed.
- A teammate's conversation full of screen captures opens from another desk. Before, it never arrived.
- A file from another desk is shown only when every part arrives in order and adds up to the size the desk gave.
- A desk removed from a Space and added again while offline shows its new work setting, not the old one.
- A teammate's report reaches the chat when it is followed by the teammate saying what the turn left behind. A turn that worked and then said nothing in the chat shows its last line as the reply, or says "Finished without a reply."
- A message with a link, such as a sign-in, reaches the chat at once, even when the teammate keeps working or waits for you after it.
- A teammate's reply after its own background helper or command finishes reaches the chat and your phone, as does what it says after sending you a file. Before, it stayed in the turn's steps unless the teammate posted it.

## [0.52.1] - 2026-12-11

The notes for the person using Hotline are in `docs/releases/0.52.1.md`,
with the known limits of this release.

## [0.52.0] - 2026-12-10

The notes for the person using Hotline are in `docs/releases/0.52.0.md`,
with the known limits of this release.

### Added

- `avatar.preview {seed}` answers the face setup would draw for a teammate
  made with that seed, as the desk's own SVG, writing nothing; a
  `persona.create` draft's `faceSeed` is kept on the teammate so
  `avatar.generate` draws exactly that face, in the bubble the seed gives
  (docs/wire.md). Seeds are 1 to 64 letters, digits, `-` and `_`; the phone
  seat cannot preview, as it cannot `persona.create`, and `persona.update`
  never changes a face seed.
- Google Antigravity teammates show their plan limits like Claude Code's and
  Codex's: Gemini's 5-hour window and week as the main meters, and the other
  models' as meters of their own, each named by its pool ("Gemini 5h" beside
  "Claude/GPT 5h", then "Gemini week" and "Claude/GPT week"; one pool alone
  reads "5h" and "Week"). The desk reads them with
  `agy usage --json`, from the same `agy` and sign-in the teammates run on;
  a signed-out `agy`, an API-key sign-in, or teammates still on the
  registry's packaged server show nothing.
- Gemini Live (`gemini-4-live`) as a call model, on a Google API key: pick
  it under Settings › Voice › Calls › Model once a Google key is connected,
  in any of Gemini's 30 voices. It is charged at $0.12 a minute against the
  Voice budget. Calls on a free-tier key are used by Google to improve its
  products, and Settings says so under the model (docs/voice.md).
- The conversation's menu has one Agent page for the agent a teammate runs
  on and for moving it to another. The menu's Agent row opens it, and Back
  is always the menu. Along its top is a strip of marks: Hotline Agent,
  Claude Code, Codex, Google Antigravity, Grok Build and Muse Code in that
  order, then "···" for every other agent the registry lists, marked less
  tested. Where the pane is too narrow for every mark at full size, each is
  drawn a little smaller, all alike. The
  agent in use has a dot, and one that is not ready is dimmed. The page
  opens on the agent in use with its effort, Fast and models. Pressing
  another mark only looks: a ready agent lists its models, and picking one
  moves the teammate there on that model in one press, its tick beating
  until it starts. A teammate mid-turn finishes the turn first, and a line
  sent meanwhile waits for the switch. When the switch lands the page stays
  where it is, now showing the agent in use. An agent that needs something
  says so under its name with the one key that does it. If the new agent
  does not start, the teammate goes back to the agent, model and effort it
  was on, the page says why ("Didn't start", "Needs sign-in") and the chat
  gets one quiet line.
- The permission mode and Whole machine are on the Agent page now, under
  Permissions for the agent in use, and no longer in the teammate's
  Settings.
- The status pill over the message box is the moving mark alone where it
  said "Getting started", "Thinking" or "Working on it": words there are
  the teammate's own. The pill has a little more room inside.
- Sign in on the Agent page runs that agent's own login, in your browser or
  in a terminal sheet over the window, with no teammate moved; the sheet
  offers "Open" and the address's host once it shows a whole sign-in link,
  and an agent signed in with an API key says so. Sign in is the desk's
  own: a phone is told to do it there. Set up opens the docs for every
  agent, Google Antigravity included: Hotline installs no agent itself.
  Signed in, an agent's models are a press away at once. A sign-in goes on
  while another mark is looked at.

### Changed

- The first run is three quiet steps (ui/src/components/Welcome.tsx): a
  greeting with six drawn faces round the mark (Hello.tsx); then the agents.
  With one ready the step says "You're ready to go" and names what it found:
  the ready rows under Ready ("Detected", or "Connected" for Hotline Agent),
  and under Optional Hotline Agent with Add, the agents that need a sign-in
  or setting up, and Other agents (one sheet listing the best-effort agents
  with a link to each one's site). With none ready the step is "Get an agent
  ready" and Hotline Agent's card leads with a key per account. Hotline Agent
  connects in one sheet over the step: accounts, API key providers and the
  sign-in itself. Then "Meet your first teammate", made with Create. The
  "Why Hotline" page, the engine cards and the progress line are gone. A new
  conversation opens on its own empty state: the teammate's face, "Say hello
  to …" and three things to say as pills that fill the message box
  (Starters.tsx), with no line written in the teammate's voice.
- New teammate from the plus is the wizard's second step too
  (ui/src/components/TeammateForm.tsx): the face it will wear, a name with the
  dice (which rolls the face too), "Runs on" as a row of the ready agents'
  marks with "…" opening the other agents to pick from, "Helps with" as
  chips with the goal's words under them and Custom to write your own, and
  Create. An agent that
  needs a sign-in or an account shows its row with the key beneath; the
  model, the folders, whole machine, background
  work, the computer and the picture are behind More.
- The conversation's menu opens on the teammate: its name, its goal (press a
  long one to read it whole) and its reach, then Threads, the next scheduled run (Next) and the last three files
  it sent (Recent), each shown only when it has something. Search, Files and
  links, and Settings are pinned above Agent at the foot; on a short window
  only the top scrolls.
- The teammate's status is a pill above the message box, in conversations
  and threads alike: the moving mark and the status line, on the bubbles'
  edge, in the name pill's shape. It leaves the message box, where Stop
  stays. The pill's row closes when the teammate is idle and never moves a
  conversation that is scrolled up. "Needs you" on the pill folds and
  unfolds the question card.
- Plan usage in the menu is one row under Agent: a small ring, "Weekly
  usage" and the week's percent. Pressing it opens a dial for each pool of
  limits above it (the week on the outer ring, the 5-hour window inside,
  the numbers and the reset beside it); pressing again or Escape folds it.
  A window near or at its limit shows on the folded row in words. The
  5-hour window is always shown, and usage is no longer on the agent's
  model page.
- Cursor and Grok Build are one agent, Grok Build, as Cursor's agent CLI
  and xAI's Grok CLI merged into Grok Build 2.0. The Grok Build row runs
  whichever this machine has, newest first: `grok` 2.x, a `cursor-agent`
  that has switched, the legacy Cursor CLI (`cursor-agent acp`), or the
  legacy Grok CLI. `cursor` is an alias of `grok-build`, and the ACP
  registry's own Cursor entry is no longer listed.
- Muse Code is a first-class agent, with a mark of its own on the Agent page
  and in the first run. The ACP registry's own Muse Code entry
  (`muse-code`, a download) is no longer listed beside the person's own
  `muse`: `muse-code` is an alias of `muse-acp`, as `cursor` is of
  `grok-build` (`registry::ALIASES`).
- Teammates on Cursor, and a desk default of Cursor, move to Grok Build once
  when the desk opens (`backend-id-grok-build`). Model, effort and mode come
  along; one Grok Build does not offer falls to its default, and the
  teammate's first Grok Build session says "Model set to default" or
  "Effort set to default" once, and "Moved to Grok Build, in Always
  approve." if it was in Run Everything. Cursor's session is not handed to Grok
  Build: the first Grok Build session is a new one, and tapes are kept.
- Run Everything is Grok Build's Always approve (same mode id): the CLI
  starts with `--always-approve` (`--force` on the legacy Cursor CLI) and
  `grok` sessions open in its yolo mode. A permission request that still
  comes in that mode is a card, as for any teammate, and is logged by its
  shape only (tool kind, options, title length), never its command line.
- Picking any other mode while Grok Build runs with `--always-approve`
  starts it again without the flag, and a mode the CLI reports passes the
  same check as a stored one, so the picker and the process agree. A
  session that fails to open starts again in the teammate's stored mode.
- When Grok's `requirements.toml` sets `disable_bypass_permissions_mode`,
  Always approve is refused ("Blocked by Grok Build settings") and a
  teammate already in it starts without the flag, its stored mode is
  cleared, and its chat says once "Always approve is blocked by Grok Build
  settings".
- The warning that Grok Build's own settings approve everything is said
  once per teammate while that stays so (read as TOML across
  `managed_config.toml`, `config.toml` and `requirements.toml`), said again
  after it was off, and never to a teammate the person put in Always
  approve.
- With both legacy CLIs installed, a teammate moved from Cursor runs
  `cursor-agent` and every other teammate keeps the legacy `grok`.
- Settings → Updates runs `grok update` for Grok Build, and offers a legacy
  Grok or Cursor CLI a Switch to Grok Build 2.0 by its own command, only on
  Switch. `--version` probes are bounded (5 s, own process group).
- Google Antigravity teammates run on your own `agy` (`agy acp`, Antigravity
  CLI 1.5.26 or later, found on PATH or in `~/.local/bin`) instead of the
  registry's packaged server, so they use the same program and sign-in as
  `agy` in your terminal. With no `agy`, or an older one, they stay on the
  packaged server as before. Their steps read as before on either: the
  desk's tools, helpers, commands, web searches and files. The desk's tools
  tell `agy` to load them up front, so the model sees them whole, and
  using one raises no permission card, as on the packaged server; every
  other request still asks. A desk tool's request is let through only when
  it is an MCP call (never a command) whose input fits that tool, and only
  while the desk's own endpoint answers each one: if your agy config has its
  own server named `hotline`, the first call that went there stops this for
  the session with "Desk tools now need approval".
- A tool source can no longer be named `hotline` or `hotline_…`: "Name
  reserved for Hotline".
- A teammate on your own `agy` started with agy's gateway, proxy,
  certificate or safety variables set says which, once, as it starts.
- Programs are found only in absolute PATH entries, never through an empty
  or relative one.
- With a teammate on Antigravity, Settings → Updates shows the version of
  your own `agy` it runs on, with nothing to press: `agy` updates itself.
- Registry archives: a zip entry that unpacks to more than it declares is
  refused, and an archive of more than 100,000 entries is refused.
- A live call is a layer on the teammate's main conversation. A live voice reads
  the chat's current chapter as it goes (its newest 20 messages, the tools
  each turn used, file names), so a line typed during the call, a reply or a
  delivered file reaches it, and "redo that" means what was just in the chat.
- Work asked on a live call goes into the main conversation as your line,
  marked as said on the call, and joins or waits behind work already running
  there, as a typed line does. The voice says when it is busy. Stop on the
  call stops that work. Its reply is said on the call once and kept whole in
  the chat. Hanging up ends only the audio: the work and its helpers keep
  running and report in the chat. Before, the work ran on a copy of the
  teammate on the call's own thread, and the closing note could end its
  helpers. Applies to Grok Voice, GPT Realtime, GPT-Live and Hotline Voice's
  local front; Turn by turn is unchanged (ADR 0008, amended 2026-12-07).
- On a live call the voice can start a helper for a separate piece of work,
  stop one helper, the main work or all of it when you say so, and check
  what is running. A helper keeps going after you hang up and posts its
  result to the chat once: said on the call if you are still on it, pushed
  to your phone if not, never both. The note after a call says what is
  still running, and nothing about pending work when nothing is.
- A call is one quiet line under the conversation's band: its mark, state,
  Working, the clock and the voice on the left; whoever needs you, Cut in
  while the teammate talks, and the call's three keys on the right; what was
  said opens under it. The band keeps the window's top line, with the name
  pill and the menu's key. As the window narrows, the voice, Working and the
  clock give way in that order.
- GPT-Live calls are set up as its own app sets them: it hands everything
  but small talk to the teammate in plain words, never claims a result that
  has not come back, is told what work started and ended and none of its
  steps, and plays its speech from the call's audio track through a short
  jitter buffer. Grok Voice and Gemini Live are unchanged.

### Fixed

- Switching a teammate's agent, and opening the list of agents, no longer
  wait two to three seconds once the agent catalogue is on disk: the
  catalogue was scanned once for every agent in it. A switch to Hotline
  Agent now lands in a few milliseconds, and one to Claude Code or Codex in
  about the time the agent itself takes to start. Hotline Agent checks the
  shell's sandbox once per run, not twice per start; every command still
  runs under it.
- The plan name Antigravity gives as each session opens no longer makes the
  kept reading of its limits look fresh, so it is read again when due.
- A desk that can't be reached is no longer dialled a few times a second.
  The window took the bridge's "unreachable" answer to its hello for a core
  too old to talk to, closed the socket and opened another a quarter of a
  second later, and every new socket started the desk's redial from the
  start. The hello now waits for the desk, and the redial (a paired desk's
  and a linked desk's alike) goes from half a second up to thirty, then every
  five minutes once the desk has been away five, never giving up: one that
  comes back reconnects by itself.
- Settings › Desks keeps a desk's "…" menu open, with Unlink and Forget to
  press, while the desk reconnects. Its rows were keyed by place, and a desk
  that moved to the top while it needed the person and back while it
  connected was drawn anew each time, closing the menu under the pointer.
  Unlinking while a dial is opening drops that dial and nothing brings the
  link back.
- "Needs a newer Hotline" shows only when a core says so. Any hello that
  failed, a remote desk unreachable among them, was read as a core too old
  for the window.
- Connection state no longer flickers. A drop shows nothing for eight
  seconds; past that the conversation's name pill keeps its name and a slow
  amber arc goes round it. A desk's teammates go grey, the pill says "Can't
  reach desk", and Settings › Desks says "Can't reach", only after a
  minute away, and then nothing more changes until it is back. Coming back
  shows at once.
- The name pill is the one place a connection problem shows. The line under
  the rail's keys and the bar over the message box are gone, so an unreachable
  or unpaired desk no longer says so three times. Pair an unpaired desk again
  from Settings › Desks.
- A Markdown file opened in the viewer is no longer cut. A table wider than
  the reading column (a shortlist of seven columns, say) lost its last
  columns at the column's edge: it could only be scrolled sideways by a
  trackpad, with the Mac's scrollbar hidden and nothing saying more was
  there. It now scrolls across in its own box, fading at the edge it goes on
  past, and Tab reaches it so the arrow keys scroll it; a cell keeps a few
  words to a line instead of folding to one. A heading with a word longer
  than the column (a file's name, a path) wraps instead of running past the
  edge. A CSV or TSV file's table scrolls the same way. Tables in a
  teammate's message are unchanged.
- A Settings control whose change the desk refuses goes back to what the
  desk holds and says so, instead of looking changed.

### Security

- The desk no longer reads the Grok CLI's sign-in. Grok Build's plan is read
  only from the CLI, by `_x.ai/billing` (1.x) or `_x.ai/account/usage`
  (2.0); the read of `auth.json` (or `GROK_AUTH`) and the token-bearing
  request to xAI's billing endpoint are removed.
- A teammate's mode never crosses a change of agent: it arrives on each
  agent in that agent's default, so Always approve needs a new press every
  time, back on an agent it was picked on too. A switch that goes back
  restores a mode only when the person picked it there, and says again
  "Grok Build skips permission cards" only when the agent it went back to
  was started in Always approve. An agent is never sent a mode id it did
  not list.
- `persona.update` no longer sets a teammate's mode: a patch naming
  `modeId` is refused ("Use the mode picker"), so a mode is only ever set
  through the picker's checks.
- `HOTLINE_VOICE_DUMP`, which writes a GPT-Live call's audio to disk for
  debugging, exists only in a debug build: a release never reads it.

## [0.51.2] - 2026-12-07

The notes for the person using Hotline are in `docs/releases/0.51.2.md`,
with the known limits of this release.

### Fixed

- A Hotline Agent turn keeps its prompt cache while its subagents and
  commands run. The line that tells the model which jobs are running went at
  the end of every request and was gone from the next, so no request began
  with the whole of the one before: on a ChatGPT sign-in a turn with helpers
  running cached nothing past the round that started them (a live turn of 49
  requests held at 38k cached while its prompt grew to 89k, 913k of its 940k
  uncached tokens from that stretch) and every request went over the
  WebSocket in full. The line now goes into the conversation once, where the
  jobs running change, and stays there: the model still hears which jobs run
  whenever that changes, and each job's result still arrives once, as a new
  item at the end.

## [0.51.1] - 2026-12-07

The notes for the person using Hotline are in `docs/releases/0.51.1.md`,
with the known limits of this release.

### Changed

- A ChatGPT sign-in's requests go over one WebSocket per Hotline Agent
  session, as the Codex CLI sends them: a round that only adds to the round
  before names that response (`previous_response_id`) and sends only the new
  items, so a long turn stops sending its whole conversation every round.
  A continuation the backend lost is sent again in full; a connection that
  will not open sends that request over HTTP, and two failures in a row keep
  the session on HTTP. A request that went out and heard no reply is never
  sent again: the turn fails with *Reply never arrived*, which the card
  offers to run again. The server's own refusals (a sign-in it will not
  take, a usage or rate limit) reach the turn as over HTTP and are not
  resent. Every request of a turn, a round tried again included, must name
  the account the turn's first request went on, or the turn ends with
  *Account changed*; a sign-in that names no account sends nothing. Revoking or deleting the sign-in ends its requests and
  replies over either transport and closes its connections, and the turn
  ends. A proxy that applies to ChatGPT, as each turn's HTTP client decides
  it, sends the request over HTTP and closes a direct connection; a request
  goes to `chatgpt.com` alone, checked before it is signed; what the
  connection takes in is bounded, a reply past 64 MiB fails with *Reply too
  large*, and a reply that makes no progress for five minutes is taken for
  lost. A connection idle for 30 seconds or more
  is pinged before it is used again, and one that does not answer within
  5 seconds is replaced before the request is written, so a long turn's wait
  on its helpers never ends in a five-minute hang. `HOTLINE_CHATGPT_TRANSPORT=http` sends
  everything over HTTP as before (`docs/sessions.md`, A ChatGPT sign-in's
  requests).
- A ChatGPT turn sends the `x-codex-turn-state` routing token the backend
  gave it back on every later request of the turn, and the next turn starts
  without one.
- A helper's ChatGPT requests route by its own session and cache key. Sharing
  the parent's was measured live and spread four sessions' requests past what
  one key keeps on one server; `HOTLINE_CHATGPT_HELPER_ROUTE=parent` (or
  `route`) keeps the shared routes, on the parent's own sign-in only.
- Nothing below `info` is ever logged by any library in the desk (`log`'s
  `max_level_info`): a WebSocket handshake's trace carries the bearer.

### Added

- `HOTLINE_CHATGPT_CACHE_TTL=30m` (or `12h`) asks ChatGPT for a longer
  prompt-cache lifetime (`prompt_cache_options`). Off by default: the
  backend may refuse it for some models.
- Each finished round of a Hotline Agent turn writes its input, cached and
  output tokens to `logs/rounds.jsonl` in the data directory, one line per
  round under the turn's id, with how a ChatGPT request was sent. The file
  never holds more than 5 MB (one previous file is kept), is the owner's
  alone on Unix, and is never backed up.

### Security

- serde_json 1.0.157, past RUSTSEC-2026-0649 (a `RawValue` deserialized
  from a map skipped JSON validation).

## [0.51.0] - 2026-12-05

The notes for the person using Hotline are in `docs/releases/0.51.0.md`,
with the known limits of this release.

### Added

- Settings › Backup, and `hotline backup` and `hotline restore` on a server:
  one unencrypted `.hotlinebackup` file of a desk's teammates, conversations,
  settings, skills, schedules, tool and inbound sources and files, never its
  secrets, pairings, links or identity; a restore that checks the whole file
  first, saves the desk as it was, keeps the desk's own secrets, devices and
  links, and brings a file this desk did not make back with no grants,
  schedules ended and programs left out (`docs/backup.md`).
- A backup from another desk is restored as data, not authority: each
  record is rebuilt from the fields its kind keeps, every teammate comes back
  on Hotline Agent in its own default workspace under a fresh id, with no
  secret, folder, skill grant, model or computer, and the person's lines
  lose their attachments. The desk opens held (`backups/held.json`): nothing
  the file brought starts a turn, a schedule, a linked-desk delivery or a
  link preview until **Release** in Settings › Backup, or
  `hotline restore --release` on a server. A restore cut short is finished
  or put back at the next start, and a desk records the SHA-256 of the
  backups it wrote (`backups/made-here.json`) to tell its own from another's.
  A restore put back, failed or killed at any step, brings back every part
  of the desk, the ones no backup carries (`pending.json`, the search index)
  included. A part of the desk that cannot be read (a folder a container
  made, say) is named first in a backup's **Left out** and before a restore,
  and refuses the restore, whose backup of the desk as it was could not hold
  it.
  On a desk on another computer, Settings › Backup gives the two commands to
  run there.
- Teammates message teammates on a linked desk through the inbox
  (`docs/design/agent-inbox.md`, Across a link). An item passes one door on
  the receiving desk (`Room::receive_linked_item`), carrying exactly its
  allow-list (`LinkedItem`), and then the local `send`: its sender is a
  participant with nothing granted, so its first item to each receiver
  raises the first-contact card on the receiving desk. The sending desk
  keeps the item while the other desk sleeps and sends it when it wakes;
  each desk's own clock expires what it holds, receipts carry what became
  of an item (in, held, declined, dropped, combined, closed, expired,
  stopped) as codes each desk words itself, and a five-day backstop closes
  a copy held on a desk that never comes back. Answers and results ride back
  without a card only to an item that crossed. Caps per linked desk: 48 items
  held or unread, five held per receiver, three cards up at once. Both desks
  need 0.51: a desk whose roster does not name the `inbox` feature is
  refused with a sentence saying its Hotline is older.
- Files with a cross-desk inbox item. The item names its files by name, size
  and SHA-256 and carries none of their bytes; the receiving desk fetches
  them a piece at a time inside the link's 1 MiB frames only once its person
  lets the item in, at most ten files and 25 MB an item, under names made
  plain there, and checks each against its hash. Stop, Revoke, deleting the
  receiver, the pair's brake and the link's switch all reach an item that is
  fetching. The first-contact card and the held row say how many files an
  item carries and what they come to; the inbox says Fetching files and
  Sending files.
- "Allow cross-desk communications", one switch per link in Settings ›
  Desks, each desk's own side (`desks.take_messages`). Off sends that desk
  nothing and takes nothing from it, in both directions: every delivery out
  passes `Room::deliver_over`, which refuses while either side is off, the
  roster published there names nobody, and every delivery in is refused at
  the door with `COMMS_OFF` before anything is looked at. What is held and
  every Always stay until it is on again. Turning a side on asks the other
  desk (`federation.ask_comms`, empty params only), which raises one card,
  "<desk> wants cross-desk communications", with Allow and Deny on that
  desk; a Deny answers further asks `declined` for a day with no card, and
  turns the asking side back off. A window that holds an owner seat on the
  other desk (a server paired as owner) shows one switch that sets both
  sides, neither asking the other. Only the desk and an owner seat may set a
  side or answer an ask; a companion phone and a linked desk are refused
  (`docs/security.md`, Allow cross-desk communications).
- Settings › Desks renames a linked desk; a linked desk goes by a short name
  or the one the person gives it, and no two go by one name. A desk this one
  does not dial reads "Linked · asleep" while it is away.
- An ask between teammates is answered from the Needs you line by the
  message box of any conversation, on any desk the window shows ("Fig on
  grizzly is asking Mabel: <title> and 2 more"). One card stands for a
  direction and is written again whenever an ask joins or leaves it, in the
  asker's words with each title, and its keys are held a moment when the
  card under them changes. The conversation the card is on keeps one quiet
  line.
- Permissions › Collaboration in a teammate's Settings lists each Always
  with the agents it covers and whether it is in force where the teammate
  stands now, names a sender on a linked desk by its desk, and revokes one
  (`collaboration.revoke`).
- On a Hotline Voice call from the window, the desk ends the person's turns
  (`endpoint` on `voice.call_start`, `voice.listen`, `voice.partial`):
  Silero VAD v6.3, bundled, on the desk's audio or the client's own words and
  meter, silence counted from the last voiced moment, a commit at 550 ms when
  the words are plainly finished in English and 1200 ms otherwise, 20 s at
  most. The desk's own local hearing model hears an audio turn a pause at a
  time, so a commit after a pause takes its words without hearing the turn
  again. An older desk ignores the field and the window ends turns as before
  (`docs/voice-calls.md`, Where a turn ends).
- One `[voice] marks` line per Turn by turn turn times every stage from the
  person's last voiced frame, and `make voice-bench` plays recorded clips
  into a call on a throwaway release desk and prints each mark's p50 and p90.
- An experimental local front for Hotline Voice calls to a teammate:
  `"localFront": {"model": …}` in `settings.voice`, off unless set and with
  no switch in Settings, puts a small Ollama model on this machine in front
  of the teammate to answer, look things up read-only and hand work over in
  the person's own words, with pre-rendered acknowledgements and
  speculation from the provisional mark (`docs/voice.md`, A local front on
  Turn by turn).

### Changed

- Settings is one design system on every page and sub-page
  (`ui/src/components/settings/Page.tsx`, `Group.tsx`, `Rows.tsx`): a head
  with "← Parent", the title and a line of live state; groups as labels on a
  rule that say where they are kept (this desk's room settings or this
  window); rows with one control at rest, adding and editing on a sub-page,
  a taking-away asked in place; facts as a name and a value. The rail groups
  its pages (Teammates, Access, App) with a glyph each and lists Backup and
  About, and its desk picker is one line that opens a menu of every desk with
  its state and version. Every string on the Settings pages is three to five
  words, with a Docs key where an explanation moved to the docs.
- A teammate's Settings opens on who it is (face, name, colours, goal, voice,
  team lead, permissions), and Folders, Computer, Secrets, Tools, Schedules
  and Inbox are each a page of their own in the conversation's menu with
  "← Title"; opening Settings reads nothing beyond the roster record and the
  room's jobs.
- The conversation's menu and its pages stand on one grid with one set of
  rows, labels, fields, sliders and facts: rows quieter than the
  conversation (13px titles, 12px second lines), no zero counts or full
  stops, folds with a chevron, a keyboard focus ring inside a row's corners,
  schedules and open loops as rows with Cancel and a Quiet switch, and an
  account's model list without a mark every row shares.
- An Always stands for each agent the receiver was on when the person said
  yes (its footing: the agent, and Whole machine on or off for Hotline
  Agent), one record for questions and work alike
  (`collaboration_informed` with `footings`). Moving the receiver to another
  agent suspends it and moving back puts it in force again; growing its
  access on the same footing keeps it, and the person making that change is
  told in one line who hands the teammate work unasked. Only Revoke,
  deleting either teammate or unlinking the sender's desk takes an Always
  away. A 0.50 grant is settled once as the room opens. `allowedSenders` is
  no longer stored, is served as `[]` for the phone before 0.51, and a patch
  naming it is refused.
- An item held for the collaboration card waits for it up to three days
  (was ten minutes, `HUMAN_DEADLINE`), at most five per direction, and a card taken down for any other reason is
  raised again; a request that is no inbox item waits ten minutes. A held
  item's card id carries the receiver's footing, so an answer to the card's
  old words after it is raised again in new ones records nothing.
- The call mode that was Turn by turn is named Hotline Voice in the app and
  its docs, and the live models in the call picker are grouped as Realtime.
- A teammate's reply said on a call leaves out lines that are not speech by
  a fixed rule (a key and value as a program writes them, markup and a
  model's control tokens, a link or code alone), never rewording, and says
  the result is in the chat when nothing is left.
- Every round of a Hotline Agent turn sends its conversation's prompt-cache
  key, one per session for its life: on a ChatGPT sign-in as `session-id`
  and `prompt_cache_key`, on OpenAI's API as `prompt_cache_key`, and nothing
  where a provider routes without one. Before, Rig sent a fresh id per
  request, so each round paid for the whole conversation again.
- ChatGPT sign-in requests are shaped as the Codex CLI's
  (`providers::chatgpt::codex_shape`): the preamble goes first in `input` as
  a developer message instead of a top-level `instructions` field, and every
  item without an id gets Codex's prefix for its type and a v5 UUID of its
  place and content, so ids never change between requests. Measured live on
  5 Dec: about 18% of input tokens cached before, 95% after, over 1.96M
  tokens. `HOTLINE_CHATGPT_CODEX_SHAPE=0` (or `off`, `false`, `no`) sends
  Rig's body untouched.
- A Codex its own installer put in place is updated with `codex update`;
  npm, Homebrew and winget installs stay theirs, and a CLI that is behind
  with no way to update it from Hotline offers no Update and says to update
  it outside Hotline. Update is offered only to an agent that is behind.
- The line that says a paired desk cannot be reached stands on the message
  box's top edge, as the cards do, and over the pane only where there is no
  message box or a card holds that edge.
- Under a turn the inbox woke, what it picked up stands on a row of its own
  with the turn's line under it, so the title is cut only at the column's
  width. A closed item the teammate sent names whom it went to, and
  Hotline's notice is listed by what it is ("Hotline · No answer").
- Settings no longer says "on this Mac", "Keys and sign-ins stay on this
  computer" or "Kept on this machine" for a desk on a server; times have no
  leading zero, dates read "Dec 4" and hosts are not URLs.
- About says "A local-first room for your team of assistants."

### Fixed

- A Hotline Agent turn records the summed usage of every round that
  finished, even when a round was cut by a line sent mid-turn, a stop or a
  retried stream. Before, one cut round left the whole turn with no token
  counts. A turn that fails outright still records none.
- A session remembered just before a chapter closed could be written after
  the close cleared it, so the next chapter reopened the closed one.
- A conversation on a paired desk stopped updating after the desk
  reconnected. The window asks for each subscription once, the bridge keeps
  one whose duplicate was refused and one asked for while the desk was away,
  and a watch the desk refuses says the conversation is not updating and is
  asked for again when the connection opens.
- A turn's steps page said a time while the turn ran ("1ms" over a step
  four seconds in); it says none until the turn ends.
- A stop said on a call with nothing running is answered "There's nothing
  running on this call to stop." instead of a stop that never happened.
- A shared site with no icon under a teammate's Cookies lost the icon
  column, so its name stood off the text edge of the list.

### Removed

- Settings › Import, its `room.import` wire command and the `hotline-import`
  binary, which copied the previous edition's data directory.

### Security

- A file name, teammate name, desk name or title from a linked desk keeps
  no direction override, Hangul filler, blank braille cell or other
  character a reader never sees, so a name can neither read as another kind
  of file nor be blank to the eye. The window's title cleaner lists the
  characters it drops as code point ranges, as the desk's does.
- An unlink forgets the linked desk's Always grants after its ended epochs
  are invalidated and before its record goes, with the door held, so a link
  made again never meets an old grant; a send made while an unlink waits is
  closed by it. Turning a link's switch off or unlinking waits for an item
  at the door, so none checked before lands after.
- An Always taken away while a send's files are staged stops that item: the
  grant is read again as it is delivered.
- Restoring a backup refuses, before anything is moved in, a file with a
  link, device or non-plain entry, a name outside the carried parts of a
  room or one a system cannot hold, the same name twice in any case, a size
  or hash that differs from its manifest, an archive that unpacks to more
  than 200 times its size, or any byte after its end. Backups follow no link
  at any step, and an inbox item's id and files are only plain names
  wherever they are held, read or served.

## [0.50.3] - 2026-12-03

The notes for the person using Hotline are in `docs/releases/0.50.3.md`,
with the known limits of this release.

### Fixed

- Reading a Chromium browser's cookies on macOS returned nothing for every
  site once the browser was on Chromium 158 (Brave from 1.100, Chrome 158).
  Chromium now gives a non-default `--user-data-dir` its own cookie key
  (`KeychainKeyProviderUserDataDirProtection`), so every row of the staged
  copy failed to decrypt and was deleted as the store loaded. The throwaway
  copy is launched with that feature off, on the one `--disable-features`
  switch.
- A large answer from the throwaway browser could stall the read on macOS
  until it timed out: the answers channel is a FIFO, and a wait got no new
  wake-up as it refilled. The reader reads the descriptor directly when a
  wait goes quiet, yielding before each read so the deadline still holds
  against a browser that never stops writing.
- A staged copy of a cookie store could outlive the desk that made it, when
  the desk exited in the middle of a read. Each copy holds a lock its desk
  keeps until the read ends; a sweep at start and before each read removes
  copies whose lock is free.
- A browser that was quit handed over no session cookies. The staged copy's
  preferences say the last session did not end, so they are kept; the
  person's own file is never written.

### Changed

- The throwaway browser resolves no names (`--host-resolver-rules=MAP *
  ~NOTFOUND`), so it opens no connection while it holds the jar.
- The cookie site list offers a site only when one of its cookies is a
  session cookie or has not expired.
- "<Browser> has no current sign-in for <site>." replaces "This browser no
  longer has live cookies for the site.", and a browser whose copy came
  back empty says "Hotline couldn't read <Browser>'s cookies".

### Security

- DOMPurify 3.5.1, past GHSA-qm7q-q8h9-jg8q.

## [0.50.2] - 2026-12-02

The notes for the person using Hotline are in `docs/releases/0.50.2.md`,
with the known limits of this release.

### Fixed

- The desk could stop altogether when a voice call started: every teammate
  silent, nothing written, until it was restarted. Starting a call held the
  list of calls while it wrote the call's link into the teammate's
  conversation, which reads the room's voice slot; twenty-two places in the
  room held that slot while asking the calls a question (the sweep of quiet
  calls, the lead's call, a post during a call, the inbox's on-call check).
  The two orders could meet and wait on each other for good. A start now
  writes to the room with the list released, under a lock of its own that
  only a start takes, and nothing holds the voice slot while it asks the
  calls anything (`Room::calls`).
- The same kind of stop when the person spoke on a call while a request
  between two teammates was being ended, as stopping a teammate or changing
  what it may do does: a person's line was counted as "heard from the
  person" with the list of calls held, and the ending held the exchanges'
  lock while writing a card the calls read. The line is counted after the
  list is released.
- A call that replaces an unspoken one on the same thread keeps the agent
  the first call started.

### Changed

- The name's pill has a pixel more room round its face and name (30 tall,
  from 28), and the menu's key is the same height, re-centred on the top
  line.
- While it counts running threads, the menu's key has a faint line round
  it, so the count and the lines read as one shape; at rest and with the
  menu open it has none.
- A turn the inbox woke reads one way whether or not it opened a chapter:
  the inbox mark, "Picked up a question from Elvis", the item's title, then
  the turn's time and the way into its steps, on one line. Mid-chapter it
  read only "Read a message". The title opens the item and the time opens
  the steps. "Read a message" stays for a turn the person started in which
  the teammate also sorted its inbox, and for an item the window does not
  know. The window works the waking items out from when each was first
  offered to the teammate, as the chapter's line already did; the desk does
  not record them on the turn.

## [0.50.1] - 2026-12-02

The notes for the person using Hotline are in `docs/releases/0.50.1.md`,
with the known limits of this release.

### Fixed

- Updating an agent's adapter read "Updating Claude Code changed nothing: it
  is still 0.113.0." The check for an update that exits cleanly and leaves
  the version where it was, added in 0.50.0 for a CLI under winget, was
  applied to the adapter too, whose installed version is the one its last
  start ran and cannot move until a teammate starts again. Only a CLI gets
  that check now.
- The Speed row (Standard, Fast, Ultrafast) and a model's context sizes
  showed none of their choices as the one in use: the row marks it with
  `aria-checked` and the pressed segment's style matched only
  `aria-selected`.
- Linux, Windows: a page of the conversation's menu under the window's
  controls had about 120px for its back key, title and keys at the pane's
  narrowest, and they ran under the menu's key and the controls ("Files and
  links" under the key; a reply's steps with Latest under the key and the
  turn arrows over Minimize). The page's row stands on the line below; the
  top line is the key's and the controls', as on the menu's first page.
- The back arrow stands in one place on every page of the right pane. A
  reply's steps and the inbox pages began their row on the text edge, a
  column further in than All threads, Search, Files and links, Settings and
  Model.
- In a window that holds more than one desk, a teammate of a desk not on
  screen showed its initial in the rail until that desk was opened: its
  picture was asked of the desk on screen, which refused it. It is read
  from its own desk.
- Linux, Windows: a thread's band narrower than 560px kept its crumb's
  arrow and face and no title. Its verbs leave the band there, as they do
  when the menu is open, where they are found.
- A call card narrower than 430px drew its voice bars behind its keys. They
  stand in the room the keys and the face leave, and are dropped where that
  is under about 48px.
- A table file with one very wide row passed the 2 MB and 5,000-row limits
  and was padded to that width on every row, so a 20 KB file could ask for
  50 million cells. Past 100,000 cells it reads as text a page at a time.

### Changed

- hotline.dev shows the 0.50 window and the 0.14 phone app in every
  picture; the capture script (`site/showcase/capture.mjs`) was brought up
  to the window as it is now.

## [0.50.0] - 2026-12-01

The notes for the person using Hotline are in `docs/releases/0.50.0.md`,
with the known limits of this release.

### Added

- Interrupt by speaking, in Settings › Voice › Calls, on by default: on a
  Turn by turn call this Mac hears, talking over the teammate pauses its
  reply at once, and words it did not say interrupt it, as a tap would, and
  become your next turn; a cough or a "mm-hmm" lets it carry on from where it
  paused. Best with headphones. It turns itself off for the call if the
  reply's own words come back through the microphone.
- Acknowledge while the teammate thinks, in Settings › Voice, is on by
  default. Switching it off is kept as off; a desk with no call assistant,
  or a turn it skips, keeps the teammate's own opening line.
- A teammate makes its own face. Ask it for a face, or for a change to the
  one it has ("give yourself glasses"), and it draws one on this computer
  from one of three DiceBear creature styles, Pixelbot, Moods and Sprouts,
  with no image provider and no network, from its name, its goal and its
  bubble colour. Asked for a change it keeps its style and changes only
  that; it switches style when you tell it to. It is shown the picture it
  made, where its model reads pictures, and can adjust it. Two new tools,
  `face_options` and `make_face`, do this; a face is kept with the recipe
  it was drawn from. Only styles whose artwork is CC0 are used, so none
  needs credit. A teammate that can also make images asks you first
  whether you want a drawn face or a picture made by an image model,
  unless you already said; one that cannot just draws.
- Setup's Picture switch is always offered, and a new teammate starts with a
  drawn face rather than its initial: the desk draws one at once in its
  bubble colour on a dark ground of the same hue, the same face every time
  for the same teammate, and no model turn is spent on it.
- A teammate's face blinks while it works. In the team list, the pins and
  the face at the top of its conversation, a face drawn in Pixelbot, Moods
  or Sprouts shuts its eyes for a moment every few seconds while the
  teammate is working, each at its own rhythm, and holds still when it is
  idle, waiting on you or waiting on its helpers. A face that blinks no
  longer has a beating dot beside it, so one thing moves on the face; the
  mark by the message box moves as before.
  Nothing moves with Reduce motion on. Faces made before this blink after the
  desk next opens; pictures from a file stay still.
- The team list can be put in any order: drag a teammate's row to a new
  place, or use Move up / Move down in its menu. The order is kept by the
  desk, so it survives a restart and every window of that desk shows it. A
  new teammate joins at the end, and a teammate waiting on you keeps its
  place and shows its mark. A desk nobody has arranged lists its team as
  before. The phone keeps its own order.
- **Inbox routing.** Teammates message each other through an inbox instead of interrupting one another. Idle teammates wake shortly after a message arrives; busy ones get a one-line notice and keep working.
- **Inbox view.** Open a teammate's messages from Inbox in their menu: Open, Closed, and Sent, with status (Sent, Seen, Picked up, Later, Answered, Done, Expired) and full history. Picked-up messages link to their work thread. Nothing counts a teammate's unread messages: what it hasn't read is its work, and shows up as threads and cards, not mail.
- **Quieter chat.** Quiet inbox handling puts nothing in the chat; when the teammate writes to you, what it read and sent is on the line under its reply ("Sent a message"), and its path lists each message under Teammates. Asking a teammate to reach a colleague drops the separate "Asked Timo" row; the message row shows status and the reply lands below it. Cards and schedules created from a colleague's message (approvals, sign-in or credential requests, schedules) carry a clickable "From Goldie's message · title" line; replies and files don't.
- **Finished reports.** Chat stays quiet while teammates work on something you asked for. When the exchange completes, your teammate tells you what came of it.
- **Inbox work stays quiet.** A teammate handling its inbox doesn't show as working or blink in the team list. It shows as working again once you write to it.
- **Work for a colleague goes back to that colleague.** What a teammate does for a colleague's message, its result, files and follow-ups, goes back to the colleague, not into your chat.
- **Failed wakes are told.** When a teammate can't be woken for a message (out of quota, not signed in, stopped, or the agent won't start), the message stays unread and the sender gets a notice from Hotline. If the message was sent for you, your chat gets one line, with the time the quota resets when it's known.
- **Hand-offs open in one press.** Pressing a thread a teammate handed over, from Threads, the message box or the chat, opens the thread itself: the brief at the top from whoever handed it over, then the work as it happens. Who handed it over is said once, at the top.
- **Access approvals.** Messaging a colleague with whole-Mac access or on another agent like Codex ("Huck runs on Codex, which sets its own access.") holds the send behind Allow, Always or Deny; same-access teammates do not prompt. The send waits for your answer, so a teammate reports a message as sent only after you allow it. Proposed outside sources (such as webhooks) must be approved at the desk and show read-only on phone.
- **Activity pauses.** Two teammates pause after 12 exchanges without you, and one teammate pauses after 20 colleague-driven turns in an hour, asking Keep going or Stop. Change the hourly limit in Settings › General ("Pause a teammate that works 20 times an hour without you").
- **Scheduled job replies.** Jobs receive colleague replies while running. One-time jobs and a loop's last run wait up to three days ("Waiting on Huck", with Stop or End job to cancel); late replies go quietly to main chat.
- **Expiry and retention.** Unopened or deferred messages expire after three days and notify the sender. Closed messages are removed after 30 days; change this in Settings › General ("Keep closed messages for").
- **Upgrading from 0.49.** Earlier teammate conversations stay read-only under Earlier in Threads ("Conversation with Goldie"). Open 0.49 questions close and notify the sender; running handoffs finish as before.
- **The conversation's menu.** One pane at the right of a conversation, opened by the key in the window's top-right corner, which counts the threads running and shows an amber mark when one needs you. It lists the threads going now as a tree, then All threads, the teammate's Computer or Browser, Search, Files and links and Settings, with the plan's use and the Model row pinned at its foot. Each opens as a page inside the menu with Back. On a narrow window the menu lies over the conversation.
- **One top line.** The teammate's name sits in a pill at the top of the conversation, on the same line as the window's own buttons; pressing it opens the teammate's Settings. Inside a thread the pill reads "← Goldie › thread title", and the arrow or the name goes back; in a tight top line the name gives way first and the thread's title shortens, never printing over where it stands. The menu key stays in its corner and turns into a close key while the menu is open. Messages fade out under the top line instead of touching it.
- **Search and Files and links.** Search finds lines in this teammate's conversation and jumps to them. Files and links lists what was sent either way, newest first.
- **Browser.** A teammate with a browser and no computer has a Browser row, which says "Needs you" when the browser is waiting for you, such as to sign in. The browser's preview no longer covers the window's top line.
- **One key height.** Buttons, icon keys, the segmented control, a card's answers and the keys under a message are all the same height now.
- **On Linux and Windows** the window has one top line, as on the Mac: the conversation runs to the window's top edge with the name pill on the same line as the minimise, maximise and close keys, and the app's mark in the middle is gone. The menu key stands beside those keys, keeps its lines and shows it is open by its fill, so it is not a second X beside the window's close; another pane's close says Close in words there. On Linux, tooltips are the window's own small ones, beside what they name.
- **Plan at a glance.** The menu's foot shows small meters side by side, always there: "This week", the model's own limit when the plan has one (Claude's Fable), and the 5-hour limit once it is past half, amber near a limit, with one line saying when the week resets. The card that opened over the menu is gone.
- **Model page.** The agent and the effort stay put while the models scroll; an agent's models are all on the page up to thirty; Change agent is pinned at the foot with the marks of the agents that are ready.
- **What runs a teammate, on hover.** Pointing at a teammate in the team list or at the name pill shows its agent's mark on its face and the model and effort beside its name ("Huck · Opus 5.5 · High"). At rest neither shows.
- **One team list.** A window that holds more than one computer lists every computer's teammates in one list, as the phone does. The selector over the list is gone, and a teammate says its computer only when it is not this one. Adding a computer is in Settings.
- **Pinned teammates** stand in their own light at the top of the team list, laid out as on the phone.
- **Updates in the team list.** "2 updates available" shows at the foot of the team list, above its buttons, and opens a list with Update on each row: Hotline itself and any agent your teammates use that has a newer version (Claude Code, Codex, Antigravity and others), with who uses it. Hotline downloads first and restarts when you press Restart, waiting until no teammate is working; an agent's update also waits for its teammates to be idle, and they pick it up at their next start. Agents are now checked in the background every six hours. The update card in the window's corner is gone. Settings › Updates says who uses each agent.
- **Quieter conversations.** A teammate that mostly works for colleagues no longer shows stacks of empty times or empty chapters. A chapter a colleague started says so ("Picked up a request from Goldie · title"), and a turn that couldn't answer says why in one line ("Couldn't answer · Usage limit reached · 8 times, 6:34–7:48 PM") instead of hiding it behind an arrow.
- **Faster call pickup.** Turn-by-turn calls load the hearing model and wake the teammate's session as soon as you call. "Acknowledge while the teammate thinks" in Settings › Voice says a short spoken acknowledgment and progress line while the teammate works without interruption.
- **The teammate knows what you heard.** After you cut in, the teammate is told how much of its reply you heard before it answers.
- **Built-in voice.** Speak locally with Gradium's Phonon 31M (English) under Settings › Voice › Speech. It downloads once (about 66 MB), needs no account or network, and starts speaking in a fraction of a second. Not on ARM Linux yet.
- **Voice settings.** Call settings and local hearing and speaking models (Voice models) move to Settings › Voice. Providers holds accounts, defaults, and budgets.
- **Stand-in service keys.** Programs on a teammate's computer and in a workspace-limited desk shell receive a stand-in value; the real key is added on the way to the service (GitHub, OpenAI, and Anthropic built in).
- **Separate sign-in browser.** Logins, sign-in codes, passkeys, and sessions stay in a separate sign-in browser on the teammate's computer and are typed there.
- **Only the newer check counts.** A computer has to prove itself to the desk with the check that came in computer 0.13. One that answers with the older, weaker check, drops back from the newer one, or isn't the computer the desk made gets no secrets. A computer from before 0.13 gets what it got in 0.49.
- **Kept across restarts.** Restarting Hotline while a teammate's computer runs keeps its secrets setup: the desk keeps the computer's key in the system's secret store and deletes it when the computer is removed. When the desk can't check a computer, keys waiting for it say "restart the computer".
- **Open loops.** Unfinished items carry across chapters in the teammate's pane with Ask and Dismiss, close when their scheduled job ends, and go quiet after two weeks.
- **Teammate light.** In the dark theme, a conversation stands in a faint light of its teammate's colour.
- **Document viewer.** CSV files render as tables, Office files and HTML open outside Hotline, and unsupported files offer a download instead of raw text.
- **Model speed.** Models with a fast tier or multiple speeds show a speed choice beside effort.
- **Clearer instructions for teammates.** Teammates are told which card fits each ask (signing in, a login, a yes or no, or something only you can do), never to ask for a password or code in chat or by voice, when a message needs your approval, when to stop and wait, and what to do at a usage limit.
- **Briefings sent once.** A Claude or Codex teammate reopened after a restart is no longer given its standing instructions twice. After its conversation is compacted, it gets them again.
- **Models stay current.** The desk now reads the public model catalogue at models.dev while it runs, at start when its copy is half a day old and when you press Refresh on a provider, so a model a provider adds between releases has its effort levels and name. At start it also lists each connection's own models again. Nothing waits on either, and a failure leaves what was there. Prices and a provider's name and key link always come from the build or go up, never down.
- **Grok Build and Muse Code plans.** A Grok Build teammate's plan is read by asking the Grok CLI itself, so Hotline no longer touches its token. A Muse Code teammate shows its 5-hour and weekly use, read from Muse's own usage command.
- **Muse Code runs as itself.** A Muse teammate now starts your own installed `muse` in its ACP mode in place of a third party's adapter, with Meta's mark and an Effort choice (changing it starts the teammate's session again). This needs Muse 1.4.16 or newer.
- **Antigravity teammates.** A teammate on Google Antigravity shows what its steps did: a command's output, a failed command as failed, a web search with what it searched for, and the desk's own tools with what they answered. Helpers it starts appear as their own threads, named for what they look up. Running out of quota reads as the plan's limit with its reset time. Approval cards name the command, file or site, and offer Allow and Deny; "Allow Always" is not offered for Antigravity yet.

### Fixed

- On a Mac, the microphone meter no longer moves with the teammate's reply:
  it reads only the echo-cancelled voice, not the channels that carry what
  the Mac plays.
- A Mac with no microphone connected no longer quits when a call or
  dictation starts: it says "No microphone found", and a microphone that goes
  away mid-call ends it saying so.
- The words beside a teammate's mark in the message box are never blank
  while it works. Its own words still come first; when it has said none,
  the bar says "Getting started" until its model answers, "Working on it"
  while a step runs, and "Thinking" between steps. After a reply, while
  helpers it started are still at work, the bar keeps what it last said it
  is waiting on, even through messages you send meanwhile, or says "1 helper
  working" or "3 helpers working", and clears when the last one finishes.
  The same words are the teammate's line in the rail and on the phone, in
  place of the name of the tool it was running.
- Dragging a pinned teammate's face along the pins moves it. The window
  keeps drag and drop for files dropped on it, so the page never heard where
  a face was dropped; a face and a row are now moved by pressing and moving
  the pointer, with a line where it will land, and Escape puts it back.
- On the Mac the window's close, minimise and zoom buttons no longer flicker or jump while the window is resized, shown, or leaves full screen: macOS places them now.
- A scheduled job's question reaches you: the teammate shows "Needs you", the menu lists the job as needing you even after it ended, and the card can be answered from the desk.
- A Codex teammate has its Fast switch again with the newer Codex adapter.
- On Windows, checking agents for updates and pairing with a server over ssh no longer flash a console window.
- On Windows, an agent installed with winget (Claude Code) is checked against winget's own newest version and updated with `winget upgrade`. Before, Update ran the agent's own updater, which refuses under winget, and the desk called that a success.
- An update that runs without error but leaves the agent at the version it had now says so ("changed nothing: it is still 2.1.318") and no longer reads as updated.
- On Windows, an agent update whose file is in use for a moment is tried again a few seconds later, and one that stays in use says what to do instead of "Access is denied". A Claude Code installed with winget is found even when its link is not on PATH.
- An arrow key's own hidden character can no longer be typed into the message box.
- In a narrow pane, a turn's earlier and later keys no longer run under the menu key.
- OpenRouter's Refresh works again for a list that holds "always latest" model names.
- Speech provider errors on calls (out of credit, bad key, rate limit) report once and keep the answer on screen instead of saying "Sorry, say that again".
- Spoken call approvals read a short plain summary instead of full commands, paths, and IDs.
- Call prompts no longer leak the desk's turn count into teammate replies.
- Call panes show "Call" once.
- Calls resume listening as soon as a teammate stops speaking, and words said while an earlier turn is closing are answered instead of dropped.
- Replies no longer render multiple times at the bottom of a conversation.
- Failed turns in call, job, and helper panes show a plain sentence instead of raw error data.
- Follow-up quotes no longer reappear after switching teammates.
- Local speech models are pinned to fixed versions so upstream changes do not break installation.
- A teammate's message with a field it doesn't take is refused and names the right ones, so a hand-off is never sent as a question by mistake.
- A resumed Codex teammate no longer shows as working, or holds back its inbox, for five minutes after a restart.
- A Claude Code teammate left idle no longer has its conversation tidy-up interrupted, and no longer wakes about once an hour for nothing. The tidy-up shows as one "Compact conversation" step in the chat, and a message you send meanwhile is answered once it finishes.
- Words said over a reply interrupt it however many replies came before.
- Calls never say a placeholder such as "(Empty reply)", "Nothing." or "N/A".
- On a Mac, a headset that was playing stereo when a call began no longer leaves the call hearing silence while the meter moves, and the teammate's reply no longer moves the microphone meter.
- A Mac with no microphone says "No microphone found" when a call starts instead of failing, and a microphone unplugged mid-call ends the call saying so.
- A teammate on a local Ollama model whose first request Ollama cut to fit a small context length is stopped with "Ollama context too small" and what to change, instead of answering without its instructions. Hotline's built-in agent needs a context length of 32k or more in Ollama; checked on Ollama 0.40.11.
- Helpers a Claude Code or Codex teammate starts from a call, a work thread or a job are counted in the threads control beside the message box.
- A teammate limited to its workspace starts again after the computer restarts. An earlier 0.50 beta refused it on a Mac with "is no longer the folder chosen for this teammate"; folders are now recognised by their disk's permanent ID, and existing teammates carry over at their next start.
- A teammate that cannot start says why in its conversation ("Goldie did not start: …"), so the reason shows on the phone too.
- A change to a teammate that restarts it, such as turning its computer on, is confirmed as soon as it is saved. The phone no longer says "The desktop did not confirm the change" while the teammate comes back.
- A message sent from the phone no longer ends as "Not confirmed" while the desktop is still working on it. The phone's own retry now waits for the first try and gets its answer.
- A message the desktop has taken from the phone is said even if the phone's connection closes mid-way, as when the app goes to the background. Before, it could be lost and leave the teammate stopped.
- A long conversation no longer slows every message. A history too big for the desktop's cache was read through again, several times, for each line; it is now read once.
- A teammate on Claude Code no longer wakes about once an hour with nothing to do. The agent tidying its own idle conversation was taken for a turn and interrupted; it now finishes quietly and shows as one "Compact conversation" step.
- A message to a teammate with a long history and many colleagues no longer waits several seconds before the desktop takes it, which showed on the phone as "Waiting for desktop" on every send. The desktop was reading both whole conversations of every pair of teammates before writing your line down.
- A desktop linked to another no longer reads a working teammate's whole conversation every two seconds to tell the other desktop what it is doing.
- A phone connecting to a desktop whose teammate is at work no longer waits seconds for the conversation and the team list, or misses the connection outright. Opening a long conversation, listing the team, listing threads, the once-a-minute sweep of open cards and the cookie watch each read whole conversations again every time, behind the one lock every new line waits on; they now read only what they need.
- Pictures in a long conversation, and scrolling back through one, no longer read the whole conversation again for every piece of a picture or every page.
- A teammate that reopens its previous chapter no longer stops itself. The turn that asked ends as usual, and the reopened chapter answers.
- A message sent while a reply is still being written after "new chapter" no longer cuts that reply off or drops what was queued behind it. It is answered in the new chapter once the reply finishes.
- A change made from the phone finishes even if the phone locks or the app goes to the background mid-way: turning a computer off, Tools, a secret, a passkey approval, Remote settings. Before, it could be left half-done.

### Security

- Sharing a site's cookies from Chrome, Brave, Edge or another Chromium
  browser no longer opens a debugging port. Hotline reads the browser's
  cookies over a private pipe to the copy it starts, so no other program
  on the computer can connect to that copy while it runs. The copy of the
  profile is kept in a folder only you can open.
- On Windows, cookies can't be shared from Chrome, Brave or Edge for now:
  they are listed as unavailable, with the reason, and only Firefox is
  offered. Signing in on the teammate's browser still works.
- Skills are written through checked folder handles, so a link planted in a workspace cannot redirect the write.
- A phone or other paired device can no longer answer desk-only cards, and a typed answer is marked as typed.
- Passkey requests have a deadline and are bound to the requesting site, both kept by the desk.
- A teammate's workspace folder is tied to the folder it was granted, so swapping the folder for a link elsewhere no longer widens its reach.
- On Linux with kernel 6.12 or newer, a workspace-limited teammate's shell can no longer connect to the desktop session's abstract sockets. Older kernels cannot enforce this, and the shell's own description says so.
- A computer gets a new access token every time it is created.
- The computer's gate forwards only its own tool path, a desk token is no longer passed on a command line, and desk requests no longer follow redirects.
- Agents from the ACP registry: a package is run only at an exact pinned version of a well-formed name, the registry cannot change the package behind Claude Code or Codex or move it below Hotline's own version or hand it options, downloads must be https and are size-capped, and the registry's answer is size-capped. Not yet done, and planned next: npm and Python agents are still started with npx and uvx, which run install scripts and start in the teammate's folder, where a project's own npm settings can supply the package; agents that publish no checksum are trusted as served.
- The library behind the encrypted link to phones and linked desks is updated for a newly published fault in its handshake (RUSTSEC-2026-0626).
- Turning a teammate's computer off stops the computer before the change is confirmed, and so does taking a folder or a secret away from one that stays on. It starts again without what was taken. Before, the computer kept running with what it had. Taking a secret away now ends a reply in progress.

## [0.49.2] - 2026-11-16

### Added

- A teammate can set a job that repeats at a time of day on chosen days,
  such as every weekday at 9:00, as well as one that repeats on an
  interval. Hotline runs it again itself each time, on this computer's
  clock, and keeps it at that time through a late run, a restart and the
  clocks changing. Its row in the teammate's schedules says when it runs,
  such as "Weekdays at 9:00 AM". A desk on an older version reads such a
  job as one that runs once a day.
- You can add such a job yourself: in a teammate's Schedules, Add a
  schedule now offers Once, On days and Every. On days takes the days
  (weekdays to start with) and a time, and reads the choice back under the
  time as its row will say it.
- A repeating job's row says when a run was skipped for being over two
  hours late, such as "Skipped Fri 8:30 AM, over 2 hours late", until the
  job next runs. A teammate's `list_schedules` says the same.
- A teammate can turn Quiet on or off for one of its own jobs when you ask,
  with `update_schedule`, as the checkbox in its schedules does. A job's own
  run cannot change it.
- A teammate's `list_schedules` says which jobs you added and which of its
  own are paused while Background work is off, and gives a paused job no
  next run, as its row in the schedules does.

### Changed

- A repeating job whose time passed more than two hours before Hotline
  could run it, because the computer was asleep, Hotline was closed or
  Background work was off, skips that run and waits for its next time,
  instead of running hours late. A run late by less than two hours still
  runs once, and a one-time job still runs whenever Hotline can.

### Fixed

- Opening this desk again after running a newer version of Hotline on it
  no longer loses what that version saved about teammates' messages to
  each other, or deletes files it was holding for them.
- A scheduled job's run on another agent that never lists or uses
  Hotline's tools now says so on the job's thread when it ends. One whose
  agent never connected to them at all also has its next run start a new
  session. Before, nothing said so. Runs are not held up or started again
  for this.
- An agent that stops on its own lets go of Hotline's tools at once,
  instead of when it is next asked something.
- A scheduled job's run is told only of the tools it has. Before, it was
  told it could schedule, so a teammate asked for something daily would set
  a one-time job and try to set the next from inside its run, where it
  cannot. A run is now told that Hotline repeats its job by itself, or that
  this is its only run.
- A time a teammate gives for a job without a time zone, such as
  2026-11-16T09:00, or a bare date, is a time on this computer's clock.
  Before, it was read as UTC, so a reminder asked for at 9:00 could come
  hours early or late. A time with a zone is still that time.
- A teammate on another agent, such as Codex, keeps Hotline's tools however
  long it sits waiting, on a permission card or anything else. Before, five
  minutes without using them ended its connection to them, and every call
  after that failed with "session not found" until the teammate was
  restarted. The connection now ends only when the teammate's agent does.

## [0.49.1] - 2026-11-13

### Changed

- The line under a reply runs from the left as one line: what the turn left
  behind, the sites it read, then how long it took and the chevron straight
  after, with a dot between each, as on the phone. The time no longer sits
  at the far right of the conversation, away from the reply it is about,
  and on a narrow window it wraps with the words before it. Pressing it
  opens the path as before; the press now covers the words, not the whole
  width.

### Fixed

- A teammate that starts helpers and waits on them sends your phone one
  notification for the ask, when its turn is over, with the last thing it
  said. Before, what it said as it started them and again as each reported
  was a notification of its own, four or five for one ask. A call to the
  teammate still hears each line as it is said, and a card that needs you,
  such as a permission, still reaches the phone at once. A turn you stop
  while it waits sends nothing.

## [0.49.0] - 2026-11-12

### Added

- A teammate says what it is on and what came of it in its own words,
  through two new tools of Hotline's own, `activity` and `outcome`, on every
  backend. `activity` is a kind (thinking, reading, searching, making or
  talking) and a few words, up to 80 characters. `outcome` is one thing the
  turn left behind, up to 120 characters: sent, made, changed, open (still
  going after the reply) or yours (left for you to do), marked failed or
  partial where it did not all happen. An open outcome is updated or closed
  later by its id, on the thread where it was said, or in the teammate's
  main conversation from another of its threads, such as a job. Each is a
  line on the
  thread it was said in, so it survives a reload, and an older phone skips
  it. The desk writes none of these words itself, and a helper is offered
  neither tool.
- Settings › Updates has a Track. Stable, the default, gets final releases.
  Beta also gets the betas that come before one. A desk that goes back to
  Stable keeps its beta until a newer final release is out, and the row says
  so. A beta shows its whole version, such as 0.49.0-beta.1, wherever the
  version is shown.
- The pane for two teammates reads as their one conversation. A handoff
  between them is its request in full with a Handoff chip by the name, the
  work it became, step by step as it happens, and its result as that
  teammate's line. Asides between them stand among the lines with an Aside
  chip. Nothing there needs a second press to be read.
- A sign-in that shows a code, ChatGPT's and GitHub Copilot's, has a Copy
  beside it, as on the phone, and opening the sign-in page copies the code
  too, so it is pasted there instead of typed.
- A helper opened in the right-hand pane reads as its activity, not a
  chat: what its teammate asked of it, then under Activity its steps and
  words in the order they came, each step opening to its output, and its
  Result once it reports. There are no bubbles and no message field; the
  foot says it reports to its teammate when it finishes. The band says
  Working, Done or Stopped with its step count and time, and a helper of
  Hotline Agent's has Stop.
- A helper's row in the composer's threads and in the thread list says its
  latest step.
- A call opened in the right-hand pane reads as a transcript: each line
  under who said it, You or the teammate, and the work the teammate went
  off to do folded where it fell, saying what it checked and how many
  steps, opening to them. The band says Live or Ended, how long the call
  has run, and the voice model, with End call while it is live.
- A job opened in the right-hand pane says Loop or Once, whose it is, how
  often it runs and what it posts, counts down to its next run beside what
  it last posted, and lists each run newest first as a section of its own
  with how it went, what it found and its steps, the one running open as
  it works. End job and Stop are in its band.
- A job's post in the chat is headed by the job's line, Job · its name ·
  posted, which opens the job.
- A handoff open in the right pane shows the request it was handed on a card,
  then the receiver's steps and words as they happen, each reply marked as
  going back to the one who sent it. You can still say something in it, stop
  a turn and end it as before.
- A pair open in the right pane shows its two teammates' lines on two sides,
  each under its face and name, as they talk, with Stop exchange while the
  exchange stands.
- A command a teammate's harness left running opens in the right pane as
  its activity: the command, and its output in a terminal as it writes it,
  with Stop where the desk can stop it. Once it ends, the last of its output
  stays.

### Changed

- The line under a reply is what the turn left behind, in the teammate's
  words: each outcome with its mark, a failure first and in red, then the
  sites of the web pages it read, then how long it took. A turn that left
  nothing and read nothing says only its time. It replaces the count of
  steps and failures. Pressed, it opens the turn's path in the right-hand
  pane: every step, grouped under what the teammate said it was on, with
  each outcome where it was said. A turn held open only for its helpers has
  no line under it until it ends.
- While a teammate works, the mark in the message box moves by the kind of
  work it says it is on, thinking, reading, searching, making or talking,
  with its own few words beside it and none of the desk's: no word for the
  tool in use (Reading, Editing, Running) and no step count after the turn. Talking, to anyone
  but you, is a new movement: the mark puts on a headset and speaks in
  bursts, then listens and nods. With nothing said, the mark moves alone.
  Waiting on you stays the desk's to say. Pressing the mark opens the
  running turn's path in the right-hand pane, as the line under a reply
  does. While a turn waits only on its helpers, the mark rests in the
  message box beside the last words the teammate said, until the turn ends.
- Hotline's house style asks a teammate for the opening line a person would
  say to this particular request, in place of the stock "On it", and for no
  opening line when it can answer at once or is about to ask a question or
  decline. It asks the teammate to say what it is on with `activity` rather
  than in the chat, to say what it is waiting for there while its helpers
  work and keep quiet as each reports until there is an outcome, to write
  outcomes and replies for a person (no process ids, raw paths or commands
  to run unless asked), and to draft and ask before anything that cannot be
  undone, such as sending something in your name, paying, cancelling or
  sharing your information, unless you have said to go ahead.
- The composer says how many of a teammate's threads are running now, "2
  threads ›" in the accent colour, as the phone does: the same threads the
  Threads list shows under Live, so a helper, a background command, or a
  work thread, handoff, pair, call or job with a turn in flight, and never one
  at rest or waiting for an answer. A thread between two teammates counts
  while one of them answers the other, and leaves when the answer is in; the
  phone's Threads list has these threads too. The count opens a short list
  inside the message box, which grows up to hold it while the field stays
  in use: each thread's kind, what it is doing and how long it has run, and
  a row opens the thread in the pane. Its last row, All threads, opens the
  Threads list in the pane, with how many things there are new. The chip
  for each subagent at the composer's corner is gone.
- The conversation's header no longer has a chip for each live side thread.
  A side thread is opened from its line in the conversation or from the
  Threads list, and a running one, like a running helper, is in the message
  box's threads. The rows the 0.49 betas put under a teammate in the rail
  for its working subagents are gone too.
- A long conversation keeps in the page only the lines near the view, a
  gap of their measured height standing in for the rest, so it costs what
  the screen shows of it. With a 2,000-line thread loaded the window uses
  about half the memory it did, and scrolling, coming back to a teammate and
  a reply landing no longer stutter. Text selected across lines, a jump to a
  quoted line, search hits and chapter marks bring their lines into the page.
- A diagram is drawn ahead of the view while the window is at rest, never
  under a scroll or a keystroke, so scrolling up past one no longer stalls,
  and a line being read stays where it is when one above it draws. A thread
  with a diagram in it loads the diagram library when it opens.
- The right-hand pane is one list, Threads: every work thread, handoff,
  helper, command, pair, call and job, and every aside the teammate was
  left, as rows of one shape, the kind's mark, the title, one line of state,
  latest step or result, and the time. An aside opens the thread it came from,
  and once read it is counted on that thread's row. An aside's row is named
  for where it came from and says who told the teammate what ("Juno told
  Pork Chop: …"). It opens on Active: Needs you, Live, New (what the teammate
  was told that you have not read) and Recent (the last 24 hours), with what
  is earlier and routine runs
  folded into one row that opens in place. Chips narrow it to Needs you, Live
  or a kind from the Kind menu: Threads, Helpers, Jobs,
  Calls, Pairs or From teammates (handoffs and asides), a kind's with a Live /
  Ended switch, search reads every row and aside, and the chip last used is
  kept for each teammate. A thread waiting on you shows the card's question
  on its row with the card's own answers, Yes and No or Approve and Deny,
  and Open where the answer is a sign-in or written words. The Subagents
  working, Ended subagents, Jobs and Closed groups and the Noted page are
  gone; Threads in the teammate's menu counts the new asides, and an
  ended job's Remove is in its pane's band.
- A thread's line in the conversation is the job and how it stands, with
  no word for its kind: a pair reads "Talking with Juno" or "Talked with
  Juno", a call its name, length and how it ended. The kind is said where
  you look for detail, in the opened thread's band and the Threads list,
  where a pair is a Pair and a command left running is a Command, instead
  of Thread and Background.
- A helper or a command a teammate starts no longer has a line of its own
  in the conversation, running or finished. While it runs it is in the
  message box's threads. Once the turn is over it is in the turn's path,
  behind the line under the reply: helpers started together are one line,
  "Started 4 helpers", that unfolds to each one with how it ended and how
  long it took, and each opens its own activity in the pane, with Back to
  the path. While the turn waits only on its helpers, the resting mark
  opens the same path. A helper or a command that failed is marked on the
  line under the reply.
- The window calls a subagent a helper everywhere: the Threads list and its
  Kind menu, the message box's threads, the pane's header, Stop's tooltip,
  and the path.
- A helper or a command started by Claude Code or Codex reads as one by
  Hotline Agent does: its start says "Started a helper" or "Started a
  command" in the path, whatever the agent calls its own tool, and once the
  helper's or the command's own line is there the start is not said again
  beside it. A start that failed stays, marked failed. Codex's calls that
  say what a teammate is on and what came of it are those lines in the
  path, not steps named after the tool.
- The line under a reply shows the sites of the web pages the teammate
  read for it as a small stack of their icons with "+N" for the other
  sites, after what the turn left behind and before how long it took.
  Hovering it names the first site and how many more, and a screen reader
  hears the first three by name and how many more. With
  link previews off, or no icon for any of them, the first site is named
  in words. The path the line opens lists those pages first, under
  Sources, each opening in your browser, now also where the path opens
  in place in a thread.
- A reply's sources are the pages the teammate opened. A page it went to
  in its computer's browser or in its desk browser counts, on new turns
  and old ones, as a fetch did. A web search's results are no longer
  sources unless it opened them: the search keeps them in the path, with
  its count of results and an eye on those it opened. Pages on this
  computer or at a .local name (localhost, 127.x, ::1, 0.0.0.0, .local
  names) are not sources, as on the phone.
- A web search that hands the teammate the pages' content counts those
  pages as read. Claude Code's own web search does, so a Claude Code turn
  that answered from its searches alone shows those pages as its sources,
  on new turns and old ones; Hotline's web search, which hands back only
  each result's title, address and a short preview, still lists them.

### Fixed

- A long reply no longer stops the conversation updating as it ends. While a
  reply streams only its own bubble is drawn again, not every line above it.
- A permission card nobody answers in ten minutes says Expired and has no
  buttons, and its teammate stops waiting on you. An answer sent after that
  is refused in words, not applied.
- An idle window no longer wakes several times a second for the browser
  picture's timer, and a conversation you have left lets go of the older
  lines it had loaded.
- With two or more desks in one window, an idle window no longer asks its
  desk for the desk menu every 4 seconds, which made its memory grow while
  nothing happened. The menu reads its desks only while it is open.
- A teammate's computer button is refreshed less often: every 10 seconds
  with the window in front, every minute behind another app, and not at
  all while the window is hidden. It is still refreshed at once when the
  window comes back, a turn moves, or the computer is started or stopped.
- On the Mac a screenshot's thumbnail is drawn from a small copy, so it is
  there at once when it scrolls back into view instead of growing in.
- On Windows a step that read or edited a file is named by the file, as on
  the Mac, not by its whole path.
- Scrolling up a conversation is smooth again. Since 0.48.0 a flick up just
  after opening one could be pulled back to the bottom, and the view
  stuttered as older lines were drawn in above it.
- A Hotline Agent teammate on a model that reads images sees the
  screenshots it takes in its desk browser, as a Claude Code teammate does.
  Until now its `screenshot` was refused, with a note to read the page as
  text instead.
- Signing in to an MCP server with an account no longer sends requests to an
  address inside your network because the server named a host that resolves
  there, and an MCP server at a URL can no longer exhaust the desk's memory
  with a reply that never ends (rmcp 3.9.0; RUSTSEC-2026-0457, 0461 and
  0462). A server you run on this computer, your network or a tailnet still
  signs in, set up by address or by name. One on the internet that points
  its sign-in at a private address is refused, and says so.
- SQLite 3.54.1 (rusqlite 0.41.1; RUSTSEC-2026-0459).
- The plan card under the band's gauge reads Claude Code's newer limits.
  The Fable allowance Claude Code reports after a reply is the Fable line,
  not a second line named "seven day overage included". A Fable line that
  was refused earlier in the week shows the use read since, once that is
  well under the limit, instead of 100% until the reset. Every name stays on
  one line, a long one shortened, and the card grows to fit every line.
- The plan card shows the windows the account has now. A window the
  account no longer has (Claude's 5-hour window, once lifted) goes at the
  next read instead of staying on from an old reading, and a desk with such
  a reading saved heals itself. A window whose reset has passed shows a dash
  until it is read again, not the last period's use, and a window keeps its
  use through Claude Code's report after a reply when that report gives no
  figure, instead of a dash until the next read. A weekly warning clears
  once the week reads well under the line, its limit having been raised.

## [0.48.3] - 2026-11-06

### Added

- A desktop linked to a server watches and drives a server teammate's
  browser live, as it does a teammate's computer: only what changed on the
  page is sent, as it changes, and your pointer, wheel and keys reach the
  page at once, hover and drag included, any character typed and text
  pasted from your computer. On a local network a click shows in about 30 ms
  instead of a third of a second, and a scroll runs at about 50 frames a
  second instead of 6; an idle page sends nothing. Take control and Give it
  back work as before, and only a desktop paired as the owner drives. The
  phone gets it in its next release and keeps the pictures until then.

### Changed

- A server's browser takes about 40 MB less memory: its display runs
  without the GL it never used.

### Fixed

- A message you send stays in view above the composer. Since 0.48.0 it
  could land behind the composer with the jump to the latest showing, and
  stay there until the teammate's next line arrived.
- Older lines loading as you scroll up keep your place. The window and the
  conversation both held it, so the view could be thrown far down the
  conversation as they arrived.

## [0.48.2] - 2026-11-06

### Added

- A server's teammates without a computer get a web browser, as on the
  desktop, and your phone is its screen: Take control, tap, type, and Give it
  back. It is opt-in: install with `--browser`, which adds WebKitGTK and Xvfb
  (about 500 MB), on x86_64 and ARM. Without them the server runs as before.
- A desktop linked to a server opens a server teammate's browser in a viewer
  of its own, from the corner picture or a sign-in ask's Open Browser: the
  page shown large with the browser's own bar, where you take control, tap,
  scroll, type, go back, forward or reload, open an address, and give it
  back. Only a desktop paired as the owner can drive it; others watch.
- Visit anyway works from away: past a certificate a teammate's browser
  refused, a phone or linked desktop paired as the owner can choose Visit
  anyway once it has taken control, as at the desk. The phone's button
  comes in its next release.

### Changed

- On a server, a teammate's sign-in ask offers Sign In and Open Browser, not
  Use Cookies, and Settings has no Cookie Sources: a server shares no
  cookies.
- A server's browser helper is about an eighth of its old size (5 MB, from
  37 MB) and no longer prints a CPU warning as it starts on ARM.
- A server's browser that keeps crashing waits before starting again, from
  a second up to a minute, and the teammate is told how long, instead of
  starting it again at every page.
- A server's log keeps the browser's own lines and real errors, without
  GTK's and WebKit's routine warnings.
- On a server, a refused certificate's warning says to take control from
  your phone or a linked desktop, and a teammate that hits a file upload is
  told the server's browser uploads no files.

## [0.48.1] - 2026-11-05

### Added

- Your phone can take over a teammate's desk browser, as it can its
  computer: Take control, then tap, scroll, type, press keys, go back,
  forward or reload, or open an address, and Give it back. The teammate
  waits while you have it, as it does when you take over at the desk, and
  the picture keeps up while you drive. Only a phone paired as the owner
  can.

### Changed

- A teammate's bubble colour is a little brighter in the dark palette, closer
  to how the phone draws it.

## [0.48.0] - 2026-11-05

### Added

- Cookies in a teammate's Secrets: Add Cookies lists the sites you are
  signed into across your browsers, read only when you open it, and a press
  shares that site's cookies with the teammate's browser, its desk browser or
  its computer alike. Each shared site is a row (From Brave); open it for
  Keep fresh, which copies the site again when your browser's cookies change,
  Ends (1 day or Never), and Remove. The teammate is told which sites it holds
  cookies for at the start of its next turn, never the cookies themselves.
- Settings › Secrets › Cookie Sources: each browser and profile on this
  computer with a switch. One switched off is never read, for anything. In
  Use lists every teammate holding your cookies and opens its pane.
- A teammate with no computer has a browser of its own on the desk (macOS
  14 and later, Linux and Windows): it opens a page, reads it as text or links, and takes a
  screenshot, in a hidden window, without a container or MCP server. A page on this computer
  or the local network opens only after you allow that address and port for
  that teammate (Allow, Always allow or Deny); Hotline's own ports never
  open. It clicks, types, selects and presses keys as a person would, and
  while it works a picture of the page sits in the corner of the
  conversation: click it to watch in its own window, Take control, and Give
  it back. A page there never gets the microphone or camera, and an upload
  field opens a file picker only while you have control. On Windows the
  teammate's pointer isn't drawn over the page, and its browser offers no
  passkeys, yours in Windows Hello included.
- A teammate asks when it needs to be signed in to a site, with its reason,
  on one card: Use Cookies shares that site's cookies from your browser
  (named under it, with a choice when several have it), Sign In takes a
  username and password in the card, saved to Secrets unless you untick it,
  and Open Browser opens its browser for you to sign in yourself. The close
  says Not now, and it won't ask for that site again until you next write
  to it. The same card serves the desk browser and a computer, and the
  teammate never sees a cookie or password.
- SearXNG in Settings › Tools › Web search: your own instance's address,
  and a key if a gateway in front of it wants one, kept in the keychain. Off
  until you set it up and switch it on; then every search asks it beside the
  hosted providers.
- Settings › General › Link previews. Off, the desk contacts no site an
  agent linked to, and no link card, picture or site icon is drawn.
- The desktop app for ARM Linux. Each release carries
  `hotline_<version>_linux_aarch64` AppImage, deb and rpm builds beside the
  x86_64 ones, the install script picks the one for your machine, and an
  ARM install updates itself like any other.

### Changed

- Shared cookies follow a teammate when its computer is turned on or off:
  out of one browser and into the other, read again from your browser, with
  the row unchanged. Bring over browser cookies is gone from Computer; what it
  brought over is listed as rows under Cookies, and the Computer › Browser
  fold is gone with it (passkeys are made under Secrets).
- The desk no longer offers your browser cookies when a teammate's browser
  visits a site you're signed into; the teammate asks instead. The offers
  switch, the Sites list and Never for this site are gone from Settings.
- What a message carries sits on one sheet in its bubble, edge to edge. A
  table's headings are labels, a column of numbers stands right and its
  sources are site chips, each column as wide as its widest chip. Code names
  its language and file and colours its syntax; one long line wraps in the
  bubble. A table or code too wide or too long for the bubble is cut, as on
  the phone: what fits, faded where it goes on (a table's head row never
  fades), a line saying what it is ("Table · 7 rows · 8 columns", "24
  lines"), and a click anywhere opens it. A straight-line flow is said as one
  line of steps; only a diagram that branches is drawn, in the desk's own
  colours, lighting a node only where its source marks one.
- A bubble has one toolbar: react, reply and one Copy, which takes the
  table or code under the pointer as it stands when pressed, or the message.
  From the keyboard a table or code block takes the focus, and ⌘C copies it.
- An object opens in the conversation's place, grown from its bubble. Its
  band has ← back (Escape too), the teammate's face and name and when it
  said it, the object as a fact ("Table · 7 rows × 8 columns", "Rust ·
  src/lease.rs · 48 lines") and Copy; the sentence that introduced it is its
  caption. A table stands at its own width with its head row held as it
  scrolls; code is numbered there and nowhere else; a diagram opens at its
  own size, zooms with a pinch or ⌘-scroll and pans with a drag. A picture,
  a capture of a computer's screen and an opened file wear the same band.
- Headings, lists and inline code read better on every bubble colour. A
  quote has a plain edge; a GitHub `[!WARNING]` or `[!CAUTION]` alert is an
  amber callout, and `[!NOTE]`, `[!TIP]` and `[!IMPORTANT]` read as the
  words around them.
- A teammate opens what it reads or works on in its own browser, its desk
  browser or its computer's. `open_link` is for when you ask: your default
  browser, or the one you name ("open it in Brave"), found among the apps
  that open web links on this Mac. The desk browser tells sites it is
  Safari (Edge on Windows), so Gmail and the like don't call it unsupported,
  and `viewport` shows a page as a phone, a tablet or a wide screen would
  (or at an exact size); its picture in the corner takes that shape.
- A teammate's pane answers three questions: Computer is the machine,
  Secrets is what it signs in with (logins, passkeys and Cookies, whichever
  browser it has), and Permissions is what it may reach, now with Local
  addresses: the ones you told it "Always allow", each with Remove.
- A link's card puts the site first, then the title and two lines of what
  the page is, with its picture beside them only when it has a real one.
  The desk fetches that picture, and every site icon, once over https,
  never from a local address, and keeps it; the window no longer asks the
  site itself. A site without an icon shows none instead of its initial.
- The transcript's lines are drawn as the 0.48 deck has them. A turn's files
  are one block with a count, their size and Save all, a row a file whose
  keys show on hover or focus; one picture is capped with its name and size
  under it, several sit in a strip with a +N tile. A plan shows how far along
  it is in segments, the steps caption is a pill with the count, the
  failures and the time taken, and threads, subagents and calls share one
  row. A permission names who wants to run what, with its answers at one
  weight; Needs you shows who asks; a sign-in asks with one secure key; and
  any settled ask folds to one line. Reactions are chips with a count,
  yours ringed, and a chapter is a labeled pill on its rule.

### Fixed

- A reply's quote names who said it and no longer shows the Markdown it was
  written in.
- A failed turn's card leads with what the report said happened, instead of
  "Turn failed" with the reason hidden under Details.
- Scrolling up a long conversation no longer jumps or sticks: rows not yet
  drawn are laid out in the background with the view held still, and older
  lines arriving keep a scroll made while they loaded.
- An object open from a message closes when you switch teammate or open
  Settings, and nothing behind it takes the keyboard while it is open.
- A run of files keeps its pictures as more files join it.
- A SearXNG instance's redirects are followed only within the instance, so
  its key never goes elsewhere or down to http.
- A Claude Code subagent's run shows the prompt it was given once. The
  adapter can send it twice, once under a stand-in id and again under its
  call's, and the run showed both.
- In a subagent's run beside the conversation, the pill saying what it is
  working on stands level with the conversation's composer instead of a
  little below it.

## [0.47.0] - 2026-11-03

### Added

- An accent of your own: Settings › Appearance › Accent picks one of six
  colours (Mint, Teal, Sky, Iris, Orchid, Rose) for your bubble, keys and
  selections. It is the room's, so every window on the desk draws it; light
  or dark stays each window's own. Mint is the default and nothing changes
  until you pick another.
- A teammate's bubble takes a colour of its own: a soft tint of its face's
  hue, or grey when its face is gold. A Bubble row in its settings offers
  Grey and the six tints to change it. Only that teammate's replies change,
  in its chat, its calls and the answers it gives where it is looped in.

### Changed

- Light mode reads better on white. The small grey timings and hints meet
  WCAG AA, fields, setting groups and the composer show their edges again,
  a teammate's bubble sits a shade deeper, and the mint is a little deeper
  so your bubble and accent keys stand off the page. Dark is unchanged.

### Fixed

- The ring on a chosen colour key sits centred around it; it was drawn a
  touch off to one side.
- A table in a teammate's reply lays out in readable columns. A column used
  to shrink until its words broke a letter to a line; now a column is as
  narrow as its longest word, a bubble with a table may take the whole
  column, and a table wider than that scrolls across.

## [0.46.0] - 2026-11-02

### Added

- A teammate knows its own threads. Every turn opens with a short index of
  its other threads (what is at work, what waits on you, what ended today),
  told whole once and then only as what moved since its last turn there, so
  it can say what is still out without reading anything.
- Threads tell each other things with asides, a note or a nudge heard at the
  start of the teammate's next turn and never posted in your chat. A nudge
  that lands mid-turn wakes the teammate when that turn ends.
- You can talk in a thread a teammate handed to a colleague, Loop in…
  another colleague for one answer there, and End thread. A teammate's
  asides are listed on a Noted page.
- A colleague's question to a busy teammate is answered by a work thread
  seeded with what it needs, which leaves the main conversation a note of
  what it answered.
- A line you send into a work thread while its turn runs joins that turn,
  when the agent takes input mid-turn, so "make it four steps" at step three
  changes the rest instead of waiting for the turn or starting it over. A
  colleague's follow-up to its own handoff joins the turn the same way and
  still gets one result. When the agent can't take it, the thread says the
  line waits for the turn to end. Words spoken on a call still wait their
  turn.
- Settings → Updates lists each agent harness the desk runs, one row each,
  and says when it has an update, whether that is the CLI, its ACP adapter
  or both. Update installs it in the app with whatever the CLI was installed
  with (npm, Homebrew, mise or its own updater); a teammate gets the new
  version at its next start.
- A Claude Code teammate's background commands and subagents show at the
  composer's corner while they run ("Background · …", "Subagent · …"), and
  keep showing after the turn ends until they finish.

### Changed

- The lifecycles behind requests between teammates, threads, a teammate's
  session, its agent, its computer, jobs, calls, the phone link and the
  window's own sends, cards and sign-in are each one explicit state, moved
  one way. What you see: a teammate reads as working from the moment it
  starts, alike in the band, the composer and the transcript; a message is
  kept per teammate and thread until it lands, and refused words come back
  to their own field wherever you went; a card is answered once, lets go if
  its status never moves, and an expired one stops counting as Needs you; a
  provider sign-in that fails goes back to the method list with the reason.

### Fixed

- Claude Code's model list no longer narrows to the model in use after
  subagents have run; a subagent's own picker never becomes the teammate's.
- An agent whose saved conversation took longer than its start allows to
  load no longer goes quiet: its replies are heard again.
- Remote stays on after a start that fails at boot, and tries again on the
  next one.
- A phone's message retried after its connection dropped is sent, or said
  sent, never answered "unknown"; one hung agent start no longer holds up
  every phone.
- A desk restart keeps every line waiting in the main conversation and in
  work threads, including one a turn had taken in, and runs each once.
- A line said into a work thread as it parks wakes it, instead of "That side
  thread is not live".
- A job that ends itself keeps its report, and a job's last firing is not
  refused while it runs.
- A call recovers when the voice detector fires and nobody speaks, a hold
  survives a reconnect, and Reconnecting ends with the next update.
- A teammate's computer is made once when two things wake it at once, and
  the idle sweep leaves one a thread or job is using; a computer left
  running by the last desk is idled.
- Where files carried between teammates landed is written with `/` on
  Windows too.
- On Windows, a teammate's computer starts with a plain bind path and mounts
  a granted folder despite its drive letter's colon, and a field that saves
  as you leave it keeps what you typed when it leaves the screen instead
  (#211, thanks to gt0wn).
- `async-executor` is 1.14.1, as 1.14.0 was yanked.

Thread awareness builds on Kelviny Moura's work in #203. Thank you, Kelviny.

## [0.45.0] - 2026-10-29

### Added

- A teammate's chat opens in a window of its own from the rail's
  right-click menu, beside the main window, to talk to two teammates side
  by side. The main window keeps the rail, toasts, the badge, the hotkeys
  and the menu bar.
- A markdown file a teammate sends opens rendered as a document, with its
  source a press away.
- Fast mode, on the models that offer it, is a toggle in the model menu
  under the effort tabs, with what it costs beside it ("Extra usage only" on
  Claude Code, "Uses more of plan" on Codex) and a bolt on the pill while it
  is on. It is the teammate's choice, put back as a session opens and after
  a model switch, and it says why when the agent cannot turn it on.
- Antigravity offers its thinking levels as effort tabs and its modes
  (Default, Auto Edit, YOLO), and names its plan ("Google AI Pro").
- Cursor lists its base models with their reasoning levels, a context size
  (300K or 1M) and fast mode as controls of their own, instead of one entry
  per variant, and offers Run Everything beside Agent, Plan and Ask, which
  starts Cursor with `--force` (it still keeps to its deny list and to a
  team that forbids it). Its pill wears Cursor's mark, whatever lab's model
  it runs.
- The Computer section's Desktop row starts and stops the computer from the
  row itself, before its chevron. A computer that cannot start says why
  there, and the band's computer key goes as soon as it stops.

- A finished step records when it ended, the web pages it read or found (a
  fetch's page and its title when the tool gave one, a web search's results)
  and, for each file it changed, the lines added and removed.

### Changed

- A turn's work opens in the side pane from its caption or the composer's
  activity row. The caption is one line under the turn's last bubble once
  the turn has ended, with the first three sites' icons and how many more.
  The pane keeps the turn's shape bar and sources in place while its steps
  scroll under a heading that stays put, marks pages actually read with a
  green eye, shows the first four sources and how many more, and steps
  between turns: on the latest it rolls on to each new turn, and stepping
  back holds a turn until you return. A new turn opens a pane of its own at
  once.
- On Windows and Linux the window's controls have a row of their own across
  the top, with the team key and the app's mark, and the panes start under
  it, so a pane's close never stands beside the window's.
- Light mode is set for contrast: every caption meets WCAG AA against the
  plane it sits on, an off switch shows a white knob, and a turn's shape bar
  reads on white.
- Every agent's effort levels read alike, least first and by the same names
  (Grok Build listed them most first, as "Extra High").
- A teammate is told the person's name once, in the preamble it starts on,
  and of a change on the next message, rather than on every message.
- Settings, cards and the new-teammate form share one look: section labels,
  amber for whatever waits on you, and Agent as the runtime's name
  everywhere.
- A teammate's work reads in plain words and counts. While it works the
  composer's row says what it is doing and how many steps so far, with the
  icons of the sites it has read while it reads the web; when the turn ends
  the row says what it came to ("12 steps · 4 sources · 3 files · 1 failed")
  for a few seconds. The line above a reply carries the sites' icons, the
  steps, the files and any failure. The work pane shows Sources as cards,
  Files changed with the lines in and out, then Steps as plain lines with one
  fact at the right ("4 results", "212 passed", "+55 −6", "6.2s",
  "timeout"); a line opens to its Command and Output or Error. Thinking is no
  longer a line of its own: it is read with the step it led to.
- The model menu leads with the agent's own models. Its head names the agent
  and its account ("Claude Code · Max subscription"; for Hotline Agent the
  account it runs on), then the effort of the model in use as one row of
  tabs (Auto, Low, Med, High, Xhigh, Max; Auto is the agent's own choice),
  then the agent's models, one click each, with a check on the one in use;
  past five models, newest first with the one in use always among them,
  the rest are under More models, which lists only those. Choosing a tab or a
  model keeps the menu open: a new model's tabs show at once, dimmed with
  its check beating while a running teammate switches. Change agent, with a
  hint of the others, opens the accounts and agents the menu used to list,
  and Add an account.
- The model menu and the teammate's menu are one: a pill in the band's
  corner names the model and its effort, with the teammate's face at its
  end, beating while it works. Its menu says who the teammate is, then what
  it runs on (the agent and its plan, effort, the agent's models, Change
  agent), then Settings, New chapter, Threads and Remove. A narrow window
  shows the model's mark and the face.
- A teammate on Claude Code, Codex, Cursor or another agent offers its
  models, effort and modes when it is not running, as its agent last offered
  them on this desk, and a choice made then is kept on the teammate and put
  on its next session, dropped only if the agent no longer offers it. Only
  an agent never run on this desk is shown by its name alone.
- A harness teammate's runtime mode (Claude Code's Manual, Accept edits,
  Plan, Auto, Bypass permissions; Codex's) can be chosen in its pane at any
  time, running or not. The desk asks each agent for its modes out of band,
  opening a session with no prompt, when it has not seen them here, and a
  mode chosen at rest is set on the next session before its first turn.
- The model, mode and effort a teammate was given are the ones it keeps:
  what the agent reports never replaces them, and fills only a model the
  teammate has none of. A running teammate still shows what its session
  actually runs.
- Any model's effort can be chosen at any time on Claude Code, Codex and
  Grok Build.
  The desk reads each one's models with every model's own effort levels
  when it reads the plan, from the same CLI and with no model asked, so a
  teammate shows its model and effort before its first turn, even on an
  agent never run here. Grok Build's models and levels come from the list
  its CLI keeps on disk, read with no token and no request.
- A model switch keeps the effort you would expect: the one last chosen for
  that model by the teammate, else by anyone on the desk, else the current
  effort where the new model has it, else the nearest level below it, never
  above; Auto carries over only to a model that has it. The desk chooses, so
  the phone switches the same way, and every effort chosen is remembered for
  its model.
- A teammate's plan is read the way each agent's own tools read it,
  outside any teammate's conversation and with no model asked: Claude Code
  through its CLI, Codex through its app-server, and Grok Build from xAI's
  billing with the Grok CLI's own sign-in. Each login is read when the desk
  starts, every ten minutes while it runs, and when the menu or the gauge
  opens on a reading two minutes old, running teammate or not. Claude Code
  is no longer asked `/usage` in a teammate's session.
- The plan is a small gauge in the band, beside the teammate's computer,
  while its login has a reading: the outer ring the week, the inner the
  five hours, each filled as far round as it is used, all amber near a
  limit. Hovered, focused or clicked it shows the plan ("Claude Code · Max
  subscription"), a line per window whose bar has a tick where use would be
  if spread evenly over the window, and under each when it resets and its
  runway ("Runway: runs out ~Fri 3pm", "Runway: lasts past the reset").

### Fixed

- Grok Build lists every model it has (Grok 4.7 among them), not the two its
  CLI falls back on while it renews an expired sign-in, and a teammate set
  to one of them is still asked for it.
- The side pane stands beside the conversation after an empty desk's first
  teammate; it lay over a wide window, the band and, on Windows and Linux,
  the window's controls.
- A thread with a colleague stops showing Thinking when its turn ends.
- A new release of an agent shipped as an archive (Antigravity) no longer
  leaves the desk's view of its models stale until a teammate starts on it.
- On Linux a tooltip no longer stays over the menu or pane its click opened.

## [0.44.2] - 2026-10-28

### Fixed

- Part of an earlier reply no longer repeats under every turn until Hotline
  restarts. Words an agent was still streaming when its work was stopped, or
  when the agent restarted, stayed drawn at the bottom of the conversation
  with nothing to settle them; a turn's end now clears them, and a stopped
  reply the agent began by itself keeps what it had said.

## [0.44.1] - 2026-10-28

### Changed

- While a teammate works, the composer is two rows, as on the phone: what you
  write on top, and under it the plus, what the teammate is doing in a few
  words, Stop and the voice keys. Pressing what it is doing grows the turn's
  steps up inside the composer. The card behind the composer is gone.
- A card waiting on you shows as an amber "Needs you" in the same row and
  opens in the composer to be answered there, full width, one at a time with
  Next when there are several.
- The work pane reads as a trail: each step a plain heading ("Used Linear",
  "Ran a command") over a quiet line of what ran, its time from the start of
  the turn at the right, joined down the left; opened, a step shows its
  Command and its Output (or Error) as separate blocks, JSON laid out.
- With the team rail down to faces, the conversation's top bar names the
  teammate, as it does with the rail closed.

## [0.44.0] - 2026-10-27

### Added

- Ollama speaks. With a speech model such as `phonon` pulled into a
  connected Ollama, Settings › Providers › Calls › Speech lists its voices,
  as Ollama names them, and a voice chosen there says replies on Turn by
  turn calls through the Ollama server, for nothing. With the desk's own
  hearing, a call needs no cloud provider at all. Ollama not running, or
  with no speech model, is simply not offered.
- Pictures and documents you send show in the conversation, as on the
  phone: a picture as itself over your message, read back from the copy the
  desk kept when you sent it, full size on a click; a document as a card
  with its name, kind and size, and Open. A message of only files draws no
  empty bubble.

### Changed

- Calls choose a Live model or Turn by turn, and the settings follow the
  choice. Settings › Providers › Calls › Model lists, under Live, the
  realtime models your connected providers run (Grok Voice, GPT-Live, GPT
  Realtime), once per login or key, and never one whose provider is not
  connected; a live model shows only its Voice and the Call assistant.
  Turn by turn, where the teammate answers on its own model and the desk
  transcribes and speaks, shows Transcription (moved here from Use for) and
  Speech ("Phonon · Zoey"), each saying what it costs ("Parakeet · free")
  and tagged "on this Mac", or "on this computer" off macOS, when it runs on
  the desk's own machine. "Legacy voice" is gone: a room that chose it reads
  as Turn by turn with its transcription and speech picks unchanged, and a
  failed live call offers Call turn by turn.
- A Turn by turn call from the desk window no longer listens while a reply
  plays, so a reply on the speaker is never cut off by its own echo. Tap the
  call to interrupt; live models still take talking over them.
- Calls answer shorter: a sentence or three unless you ask for more, and a
  recap names its main points and offers the rest.
- A new teammate's first chat shows its goal under its name, and in a folder
  of its own the things to try start on that goal.
- A teammate's goal sits in a field on its sheet, so it reads as editable.
- A card waiting on you says "Needs you" in the accent and leads with its
  question. A settled sign-in card reads like a settled permission: what was
  asked, of which site, and how it ended.
- A teammate at work shows a card tucked behind the top of the composer:
  its mark and what it is doing, and Stop at the right, which leaves the
  composer. Pressing the card, or a run's steps caption, slides a peek up
  over the end of the conversation: four plain lines that follow the newest
  step, under a soft fade, without moving the conversation. A line pressed
  opens that turn in the right-hand pane, flush and full height like a
  thread, with that step open; the peek goes. The card that floated over
  the conversation, and the one docked under the composer, are gone. The
  card and the peek say what the teammate did in a few words ("Ran cargo
  test", "Read 3 files", "Used Linear twice"), steps of one kind in a row as
  one line; the pane still shows each command as it was run. The words are
  the agent's own description of a step when it gives one, else the desk's:
  every step on the tape now carries them, from one list of Hotline's own
  tools and their labels, so the desk and the phone say the same.
- The team rail with faces only is roomier on macOS: the traffic lights and
  the rail's key share its head, so the key stays in one place whether the
  rail shows names, faces or nothing, and the faces are bigger. A face
  pointed at grows out over its own row with the teammate's name and latest
  line, and the dock's keys stand bare until pointed at. The rail keeps an
  even gutter on both sides, and dragging its edge lights the pane's own
  line rather than a second one beside it.
- A resting teammate's top bar keeps the model's name and the effort its
  last session ran at, never a model id or a model without its effort.
- A call's card stands below the top bar when the rail is closed (and on
  Linux and Windows, under the window's controls), at the pane's full width.
- The teammate menu opens on its face and name, centred, with its goal
  under the name when it has one.
- Polish across the window: times sit with the message they date, tables in
  replies are rows without a grid, a run's steps open only as tall as they
  are, states (Done, Working, Thinking, Expired unanswered) and budget
  amounts read in the instrument face, and Add teammate and a run's steps
  label no longer look disabled.

### Fixed

- The model picker lists only chat models. A refreshed list no longer
  offers image, speech, transcription or embedding models as teammates:
  Ollama's `phonon` and embedding models, OpenRouter's image models and
  xAI's Grok Imagine stay out, and so do OpenAI's, Google's, Groq's and
  Mistral's that models.dev knows are not chat. Images, Speech and
  Transcription each list only their own kind. Refresh a provider to clear
  a list saved before. With an Ollama voice chosen, the Speech picker names
  its default voice after the model ("Phonon") instead of "Default".
- A Turn by turn reply long enough to show as several bubbles is said once.
  Its later bubbles were read out again as replies of their own.
- A call's transcript shows a reply said as it was written once, not the
  whole reply and then each of its bubbles again.
- An answer to a yes/no card reaches the teammate as "answered yes" or
  "answered no", not just "answered".
- A team-list preview of a reply that opens with a table shows its words,
  not the table's pipes.
- A waiting card's outline is whole on its left edge.
- On macOS the traffic lights sit on the top bar's centre line from the
  window's first show, not only after it was clicked away from and back.

## [0.43.0] - 2026-10-24

### Added

- Several accounts of any provider. Settings › Providers can add a provider
  you already have: the second starts as "Anthropic 2" and any account can
  be renamed, so two read as "Anthropic · Work" and "Anthropic · Personal".
  A teammate runs on the account it was given: every turn, retry, chapter
  note, picture and call on its model uses that account and only that one.
  Rooms from 0.42 run exactly as before.
- One picker for model, account, effort and agent. The button says the model
  and its effort with its maker's mark. The menu's head is the model in use
  and its account, one large key that opens its models, with an effort
  slider; below it your accounts, headed API, then the agents: Claude Code,
  Codex, Cursor, Google Antigravity and Grok Build by name, the rest in one
  row. Picking a model under another agent moves the teammate there.
- Switching a teammate's agent. A turn in progress finishes first; the new
  agent starts fresh from the chapter, never a stale session of its own.
- Agents' models before any teammate runs on them: the desk looks at its
  named agents as it starts, opening a session without a prompt, so the
  picker never waits on a list. An agent that wants its sign-in says
  "Sign in" on its row, which moves the teammate there to sign in.
- Credential cards: a teammate asks for a login or passkey for a site, and
  the values you type go only to the vault (on the desk and the phone).
- Each login and passkey is automatic or Ask me; an Ask me use waits for
  Approve, Allow 10 minutes or Deny on a card, on the desk or the phone.
- Your browser's session for a site a teammate opens: the desk offers your
  existing cookie, always asking (Use, Not now, Never for this site), and
  Remove takes it back out of the computer. Settings › Computer turns offers
  off or limits them to chosen sites.

### Changed

- New computers run Hotline Computer 0.11.0, which brings the extension as a
  card on the page, Ask me keys and the open-pages list cookie offers need.
  Existing computers keep their version until updated from the teammate's
  pane.
- The window: Settings is the first key of the rail's dock, panes run to the
  window's edges, Add teammate has its own row, and the traffic lights sit
  centred in the top row. Settings has its own dock (back, version,
  shortcuts) and no longer collapses. The teammate's face at the top right
  is its menu: Settings, New chapter, Threads and Remove; the name stands
  in the top row only when the rail is closed.
- The desk and window stay fast on long conversations: cached folds, a live
  roster kept in memory, streaming that wakes the window only for what
  shows, and a socket that answers independent commands at once.
- Not now on a cookie offer quiets that site for a teammate for a day,
  through agent switches and restarts.

### Fixed

- A revoked or removed account never falls back to another: the turn stops
  with "Account no longer connected" and offers the accounts that serve the
  model.
- After an agent switch the conversation's last lines are no longer handed
  to the new agent twice.
- A burst of tool events no longer drops the phone's connection, and a
  stalled phone seat is closed rather than counted open.
- A cancelled shell job no longer runs its next command before it dies.
- Update available is offered for a computer the desk didn't start itself.
- When macOS won't let the desk read your browsers, it says so once instead
  of offering nothing.
- tokio 1.54.1, ctutils 0.4.5 and clipboard-win 5.4.3 (RUSTSEC-2026-0385,
  RUSTSEC-2026-0386 and a yanked crate).
  RUSTSEC-2026-0387 (crypto-bigint, under webrtc's DTLS for calls) is
  ignored with its reason until webrtc takes the fixed release.

## [0.42.0] - 2026-10-21

### Added

- Your name, in Settings › General › You. Tell a teammate what to call you
  and it asks "Save your name as George?" on a card; only a yes saves it. A
  live call greets you by it.
- Files a call's work writes reach your chat, stamped with the call, whether
  or not the teammate sent them: each file on its own, or one card listing
  them all when there are more than three.

### Changed

- On a live voice the voice is the teammate: its name and manner, real work
  done on its own model in the first person, and no "passing that along".
  Calls keep their own thread, with results in chat and one closing note
  after hang-up. Continue by text or call the same thread again; "like we
  said on the call" in your chat reads the call's thread and acts on it.
- Calling the desk reaches its team lead: short roster answers and named work
  sent straight to the teammate.
- A card raised on a call lands in your chat. Yes/no questions, and a
  teammate asking approval of its own plan, can be answered by voice;
  credentials, 2FA, screens, payments and deletions wait for you at the desk.
- Calls close together share one closing note, two minutes after the last
  hang-up, and a reply that lands after hang-up is not posted again when its
  result is already in the chat.
- A short connection drop holds the same call for twenty seconds. A live
  voice that can't connect says why and offers Legacy; it never switches
  silently.
- Legacy voice plays one soft sound when the teammate starts working, then a
  short, varied line every twenty seconds while it keeps working.
- A provider's "Only some" models is now "Chosen": it starts with none
  picked unless a filter was saved, with All on and All off for the models
  shown.
- ChatGPT and GitHub Copilot sign-ins move into your operating system's
  credential store the first time they are used, without signing you out; a
  locked keychain is asked to unlock first, and the old credential stays
  until the move completes. Once moved, an older Hotline cannot read them and
  asks you to sign in again. Removing a ChatGPT sign-in asks ChatGPT to revoke
  its tokens, and a revoked sign-in cannot sign another request.
- Hotline Agent runs on Rig 0.45. A ChatGPT or GitHub Copilot sign-in made
  before stays signed in: Copilot's is moved once into a single record
  beside the login, and turns, calls, images and model lists now share one
  refresh of a sign-in instead of each refreshing it on its own. A tool that
  failed is marked as failed in what the model is sent, and a provider's
  unfamiliar reason for ending a reply no longer fails it.

### Fixed

- An ACP teammate (Codex, Claude and the rest) starts in a folder whose
  `AGENTS.md` is a symbolic link, as repositories that share one
  instructions file across projects keep it. Hotline used to refuse the
  session with "Mutating files through symbolic links is not allowed";
  it now leaves the link and its target alone, as it does any
  hand-written `AGENTS.md`, and still writes nothing through it.
- A long spoken answer no longer ends the call with "The desk sent more
  voice audio than Hotline can play", on a live voice or on Legacy.
- Talking over the voice with a question is heard at once, including after
  the teammate looked something up.
- A pause in the middle of dictation no longer starts work on half a
  sentence.
- Speaking from the phone after a reply has finished no longer counts as
  cutting the teammate off.
- A card tapped without a note tells the teammate whether it was yes or no.
- TLS refuses the distrusted emSign intermediates (rustls-webpki 0.103.16,
  webpki-roots 1.0.10; RUSTSEC-2026-0381, 0382 and 0383).
- GitHub Copilot: chat models no longer return empty replies, and Codex
  models on the Responses route no longer fail with "uniqueItems is not
  permitted".

## [0.41.0] - 2026-10-20

### Added

- A desk has a team lead: one teammate that leads the rest, marked with a
  star in the team list. It keeps its own model, memory and tools. Your
  first teammate leads; to pick another, right-click a teammate (or use
  its pane) and choose Make team lead. With two or more teammates and no
  lead, the window asks you to pick one and suggests whoever has been on
  the team longest.
- Every thread reaches the chat the same way. A work thread, a pair, a job
  and a teammate on any agent (Hotline Agent or ACP) can post one message a
  turn to the chat with `post_to_chat`, and each post says where it came
  from. A work thread can ask its teammate to act on what it posted. The
  chat's own turn and a subagent may not post: the chat is already where
  the first talks, and the second reports to whoever asked.
- A file or image a teammate sends from a work thread, a pair or a job lands
  in the chat, stamped with that thread; the thread keeps a line saying it
  was sent. A quiet job's file is its one post for the turn.
- Jobs run on threads of their own. Each scheduled job and loop has a
  thread, listed in the new Jobs group with its next run and its last post,
  and every firing is a turn there, never in the chat. A loop starts each
  firing from a short note of where it stood, not its whole history, so it
  stays small for days. A firing due while the last one is still running is
  skipped, and the thread says what interval would fit; a job that keeps
  overrunning tells you once. A quiet job posts only what is worth it. You
  can talk to a job in its thread, Stop a firing that is running (it posts
  nothing and the next firing still runs), and Cancel it from its row or its
  thread; a cancelled job posts where it stood.
- A subagent or a job is the teammate itself with one focus: the same
  model, permissions and computer as the chat it came from, less anything
  its teammate left out for the task (a job's thread says "Runs without …"),
  and it can search the chat it came from. A job's question to you, and a
  colleague's answer to it, come back to the job's thread, after a restart
  too, or to the chat once the job has ended.

### Changed

- `hotline-core` is split by area into its own workspace crates, so each
  part has boundaries the compiler enforces and its own tests: the wire and
  tape types (`hotline-contract`), small shared utilities
  (`hotline-support`), the tape, log and search index (`hotline-store`),
  the shell and workspace tools (`hotline-tools`), web search
  (`hotline-websearch`), the room's plain pieces (`hotline-room`), the MCP
  client (`hotline-mcp`) and the speech and realtime engines
  (`hotline-voice`). Nothing a user sees changes; ADR 0007 records the plan,
  the measurements and what is next.
- ADR 0008 sets the next design: every teammate is one agent with arms
  (work threads, subagents, jobs, calls, pairs), every arm reaches the chat
  through one door, and voice changes how you talk to a teammate, never who
  does the work.

### Fixed

- Cancelling a job from the chat works when the agent also passes a report;
  it used to refuse, and the agent retried the same call.

### Not yet wired

- Nothing starts a subagent for a teammate on an ACP agent yet (a call's
  work tool will, in a later release), and an ACP agent's own subagents are
  still shown as they were.
- A job's push notification names its thread, but the phone app does not
  read it yet, so tapping it still opens the teammate.

## [0.40.0] - 2026-10-19

### Added

- A server can run only a relay (ADR 0006). `hotline serve --capabilities
  relay` carries phones to the desktops that stand in on it and runs no
  room, teammates or models, so a Raspberry Pi will do; a desktop paired
  with it as a relay can stand in there and nothing else. The server build
  ships `hotline-relay.service` for it, and the docs site's "Run a relay"
  walks through installing it, pairing a desktop, choosing it under
  Settings › Remote › Relay, and later running agents there with every
  pairing kept.
- `curl -fsSL https://hotline.dev/install | sh -s -- --server --relay`
  installs a relay-only server with that unit, as the `hotline` service
  account. A re-run keeps the server what it is: a relay updates only with
  `--relay`, and `--relay` on a full server is refused before anything
  changes.
- A phone away from home pairs from the QR alone. The pairing QR keeps this
  computer's own address and offers the Public address as a fallback, which
  the phone tries before the relay, and the tunnel hint names the address
  Remote listens on. A phone's hello names the public endpoint and the
  desk's kind and version, and its device list marks the phone itself.
- Colleagues see each other's goal, agent, model and capabilities (computer,
  web search, images, background work, MCP server names), never a path,
  address, login or policy; a linked desk sends only those.
- A teammate can withdraw a "needs you" card it no longer needs: the card
  leaves the desk and the phone and can no longer be answered. An
  unanswered card now expires after 2 hours by default (up to a day if the
  teammate asks), and the teammate is told once.

### Changed

- The 0.40 quality pass: the core is split into smaller modules (no file of
  shipping code over about 1,500 lines, no `mod.rs`), dead code and unused
  dependencies are gone, a workspace lint table and Biome guard the tree,
  errors from boot, discovery, search, the updater and settings carry their
  cause, and `docs/standards.md` says how the code is written. `make
  precheck` runs the Windows, Linux, bare-PATH and shuffled-order checks CI
  runs, and the git hooks in `.githooks` run it before a push.
- The new-teammate picker shows the ACP agent list at once, refreshes it in
  the background, and keeps the last good list when the registry can't be
  reached. A Codex teammate on a model its installed version doesn't
  support says so, instead of failing generically.
- Long conversations open quickly: lines and diagrams render as they scroll
  into view, and loading older lines keeps your place.
- The page an MCP sign-in opens in the browser is a styled card ("Signed
  in" or the error) with a strict Content-Security-Policy and no script.
- Paired desks start side by side at launch, so one that is down no longer
  holds up the rest; it shows unreachable within about 5 seconds and is
  retried.
- Read-only commands such as model lists and search run without blocking
  the window's connection, so a slow provider no longer stalls sending or
  switching teammates.

### Fixed

- A computer's memory and CPU settings say they apply the next time it
  starts, and now they do: a stopped computer whose limits changed is made
  again at its next start, rather than keeping the ones it was made with.
  While a running computer has other limits than its settings, the pane
  offers Restart to apply, which swaps it between turns.
- A provider that refuses turns while its sign-in still works says so, with
  Run again, instead of asking you to sign in again.
- A Hotline Agent teammate with no provider connected says "Hotline Agent
  unavailable", with a button to Settings › Providers, and hands your
  message back to the composer.
- A shell command whose model sends a deadline of 0 runs with no deadline,
  instead of being killed at once.
- After Add teammate, onboarding opens the new teammate's conversation.
- Call keys appear on a fresh desk as soon as calls are ready, not after
  the first exchange.
- A dropdown's tooltip no longer covers the first item of its open menu.
- A teammate card's Threads row lists its pair threads from the thread
  list, and still does against a 0.39 desk.
- Linked desks: a link whose other desk was down keeps dialing and opens
  when it returns, and linking with an older desk says to update it.
- The desk drops a phone whose connection died within about 90 seconds,
  rather than many minutes later.
- On a Mac with Speech Recognition refused, a call or dictation says "No
  words heard" instead of failing silently.

### Security

- rustls 0.23.46 (RUSTSEC-2026-0346 to 0349).
- An agent registry archive installs only whole: no links, no entry outside
  its folder, no set-id or world-writable modes.
- The updater no longer builds ZIP extraction it never runs, and the speech
  engine's build extracts with the patched ZIP release.
- The window's build tooling resolves source-map-js 1.2.2
  (GHSA-68fv-2mgg-jv7q), and the shipped Mermaid bundle embeds KaTeX
  0.18.11 (GHSA-238p-pmpm-9mq7).

## [0.39.0] - 2026-10-16

### Added

- On a direct call the live voice is a full agent (ADR 0005). It answers
  conversation itself, looks things up with the teammate's own desk-side
  tools (search_thread, list_chapters, list_schedules, web_search and the
  MCP servers the teammate is granted), run on the desk under the
  teammate's current lease with each output clipped, and hands only heavy
  or changing work to the working session. Grok Voice and GPT Realtime
  call the tools themselves. GPT-Live delegates, and the call assistant
  answers each delegation with the same tools (or hands it on), its answer
  going back for GPT-Live to say; with no call assistant every delegation
  is handed on.
- A call's turns stay on the call. The DM gets one summary in the
  teammate's own first-person words at hang-up and every 5 minutes, plus
  whatever the person asks to put in the chat (post_to_chat), and the
  teammate's next turn carries on from what was said.
- A teammate can leave a command running. A Hotline Agent teammate that
  starts a server or a watcher and replies without waiting on it has
  answered: the turn ends, a call goes back to listening, and the command
  runs on as a process its session holds. It shows as a chip beside the
  subagents, opening a card with its latest output and Stop, which ends it
  and everything it started without waking the teammate. A process that
  exits on its own wakes the teammate once with its result, said on a call
  if one is going; stopping the session or changing its grant ends it.
- Settings › Providers can turn Live calls and Images Off. Off offers
  nothing: no call is placed, and generate_image is in no teammate's tools.
  Neither is the default.

### Changed

- A live voice answers talk about the call itself (hello and goodbye,
  thanks, can you hear me, testing the line) and sends only work to the
  teammate, so a sound check never lands in the conversation or waits on a
  turn.
- About and Shortcuts sit in a quiet footer at the foot of the Settings
  rail: the version on the left opens About, Shortcuts on the right. The
  rail lists only the sections.
- With no call key, the composer's mic sits flush right.

### Fixed

- GPT-Live no longer goes silent when asked to use a tool. Its ChatGPT
  sign-in refuses the `responses` delegation the desk had declared the
  tools on (HTTP 401 on validation), so every tool request went unanswered.

## [0.38.0] - 2026-10-15

### Added

- Live voice calls. A call to the desk or a teammate runs on a realtime voice
  model that hears the person, answers at once and stops when talked over,
  while the teammate still does the work: the voice front passes the
  person's words on unrephrased, says only what the teammate's turn gave it,
  and is told only scrubbed context (a handoff note, six DM lines and a
  name). Settings › Live calls picks one model from a list grouped by
  provider: Grok Voice on an xAI login or key (the default), GPT Realtime
  (`gpt-realtime-2.1`) on an OpenAI key, or GPT-Live (`gpt-live-1-codex`) on
  the ChatGPT sign-in alone, with no other speech provider connected, placed
  as the Codex app places it. A session is
  renewed before its limit with the conversation carried, so a call outlives
  it. Minutes count against the Voice budget: nothing on a subscription,
  $0.08 a minute for Grok Voice and $0.10 for GPT Realtime on a key. Legacy
  voice keeps the transcribe, answer and speak pipeline, and a call falls
  back to it when no front can open, or with an older desk or phone.
- On a direct call the voice front is the teammate in the first person: it
  acknowledges a request once, as a colleague would, and its progress lines
  say I, rotate and back off from 45 seconds to every 3 minutes.
- A call keeps its whole conversation one press away: the call card's
  transcript key shows both sides, lines relayed from a call are tagged Said
  on the call, and a question the call ended on goes to the teammate to
  answer in writing.
- Search is a real field in the team rail's dock. Teammates by name and every
  conversation's matches rise above it grouped by teammate, and the open
  conversation's chapters show while nothing is typed.

### Changed

- The call key is in the composer: a soundwave in a white circle beside the
  mic while the field is empty, steady in the accent on a call. A call to a
  teammate is an inset card on its conversation, its face filling the card's
  height with the status beside the name and the voice moving beneath. The
  desk's call key sits in the rail's dock and grows into the desk call's
  card there.
- New teammate and Settings move to the title bar's right, and search and
  the desk's call key take their place at the foot of the rail, on the
  composer's line. The … menu is gone: its Shortcuts and About are sections
  of Settings.
- Live calls replaces Calls talk with and Signs in with. The provider list
  says what each provider does (Chat, Images, Voice) where it said how to
  connect, and a teammate's voice is picked from the voices of whatever calls
  speak with.
- Calls one after another fold into one line that counts them.
- Tooltips are two to five words. A call's trouble is two or three words on
  its card, with the full sentence behind an info key, and a microphone that
  will not open is told the same on a call as in dictation (missing, busy or
  refused), with where that system turns it on.

### Fixed

- A remote listener that does not start at launch says why on stderr.

## [0.37.0] - 2026-10-14

### Added

- Linked desks. Link this computer's desk with a server you're connected to
  (Settings › Desks › Link teammates) and the two desks' teammates see each
  other in `list_teammates` and message each other the way teammates on one
  desk do: "Clementine, ask Lou on grizzly to check the CI runners" works.
  The first message still asks the person, on the recipient's desk, and
  nothing about either desk's workspaces, tools, secrets or computers
  crosses. A message to a desk that's away waits and goes when it's back.
  Either side ends the link, on both; `hotline links` and `hotline unlink`
  do it from a server.
- One list of teammates across every desk in the window, with a desk filter
  in place of the desk switcher. Opening a teammate on another desk needs no
  switching, unread counts across desks, and a desk that can't be reached
  keeps its teammates listed, dimmed. A new teammate asks which desk it
  lives on.
- The user guide has a Use Hotline section: workflows, conversations, side
  threads, teammates working together, voice, and pictures. The setup and
  reference pages name what the desk shows today.

### Fixed

- The server edition runs on Debian 12 and Raspberry Pi OS bookworm again.
  0.36.3's server tarballs were built on Ubuntu 24.04 and needed glibc 2.39,
  so `hotline` failed to start there; they are now built on Ubuntu 22.04 and
  need glibc 2.35 or newer, and the release fails if a build asks for more.

## [0.36.3] - 2026-10-13

### Added

- Muse Code can be a teammate's harness, on your own Muse Code login, so a
  Muse subscription works in Hotline. It runs through BrokkAi's `muse-acp`
  adapter and is offered when `muse` is installed.

### Changed

- The bundled model list is refreshed from models.dev. Google gains Gemini 4
  Argon. OpenRouter gains Gemini 4 Argon, LFM2.5-24B-A2B and Muse Wonder, and
  drops fourteen models it no longer serves. ChatGPT offers what a ChatGPT
  sign-in serves today: GPT-6.1 Sol and Daybreak Blue join, and GPT-5.5
  leaves. A teammate already set to GPT-5.5 keeps it.

### Fixed

- GPT-6.1 Sol and Daybreak Blue on a ChatGPT sign-in show their effort levels.
  A model a ChatGPT sign-in lists now takes its efforts, limits and name from
  OpenAI's entry when Hotline's bundled ChatGPT list has not caught up, so the
  next model ChatGPT adds shows them without waiting for a Hotline update.

## [0.36.2] - 2026-10-13

### Fixed

- OpenAI-compatible connections on the Responses API no longer fail every
  turn with "data did not match any variant of untagged enum
  StreamingCompletionChunk" when the server streams a looser shape than
  OpenAI, as Meta's Muse models do. Hotline fills in what such servers leave
  out, and logs any frame it still can't read.

## [0.36.1] - 2026-10-11

### Fixed

- A handoff opened from the threads of the teammate who handed it over names
  the teammate doing the work: the bar reads "The Dude handed this to Pork
  Chop", the reply is labelled Pork Chop, and the row in the list says "to
  Pork Chop" rather than "from The Dude".
- Bringing cookies over on a Mac no longer says no browser was found when
  macOS is keeping Hotline out of the browser's data. The picker names the
  browsers it can't read and opens Privacy & Security › Full Disk Access,
  where Hotline can be allowed. It also finds Firefox, which it looked for in
  the wrong folder on a Mac, and Chrome Beta, Dev and Canary, Chromium, the
  Edge previews, Arc and Vivaldi, including apps installed in ~/Applications.

## [0.36.0] - 2026-10-09

### Added

- The desk's own speech models listen for names. Parakeet hears your
  teammates' names, Hotline and the providers you use as names rather than
  the nearest common word ("Mack", not "Mac"), and Settings › Providers ›
  Transcription has Words to listen for, for anything else it should
  expect. Changes count from the next thing you say.
- Two more free local models: Whisper (large-v3-turbo, 99 languages, slower)
  and Moonshine (English). Each model's row says what it is for in a word
  or two after its name, and a window not in English with only Parakeet
  English installed is told that Parakeet hears more languages.
- The desk counts how each teammate reply on a call was said, by the agent
  and model that wrote it: both versions, a spoken one only, a spoken one
  never closed, no spoken one, or no spoken one and rewritten by the call
  assistant. The counts outlast a restart and come back in `voice.status`,
  ready for a client to say how often a model kept to the format.

### Fixed

- A Claude Code teammate that has answered while only its subagents are
  still working no longer shows as Working: the step that launched a
  subagent is known as one, as Hotline Agent's already was.
- Dictation heard by the desk's model brings the microphone down to 16 kHz
  in one piece, as a call does, instead of a block at a time, which dropped
  a little of every block.

### Changed

- On a call, a teammate is itself, not a quick model in front of it. What
  you say goes straight into its own conversation, in the chapter you are
  in, so it remembers the call as it remembers the chat and nothing is lost
  in a handoff. Its first word now waits on its own model.
- A teammate answers a call twice: a short answer written to be heard, and
  the complete answer written to be read, with the detail, code, tables and
  links. The chat shows the written answer as an ordinary reply, with what
  was said on the call as a quiet line above it that opens in full when
  pressed, and your words in it are exactly what you said. The teammate
  remembers both, so a follow-up knows what you heard and what you could
  only read. An agent that writes only the answer to be read has it said
  again by the call assistant once it is whole, the answer first and the
  details left to the chat, while you hear the call thinking, and the
  transcript line shows what was said. With no call assistant, a spent Chat
  budget or no answer within six seconds, the call reads it up to its first
  code block or table, a few sentences at most; a short line such as "Let
  me check the logs" is said as written. Links are said as "a link",
  and money, percentages and arrows are read as words. The tags around the
  two answers never show, not even in a typed reply later from Claude Code
  or Codex, which remember being asked for them: the chat, side threads,
  subagent runs and phone notifications show the written answer.
- In the desktop app, while a teammate works on what you asked, the call stays on its
  blip-blip until it is done, and keeps listening: just speak, with no tap
  needed, and what you say goes into the work it already has open.
  Speaking stops what it is saying. The call never hears its own voice or
  blip-blip as you, and what it starts to say while you are talking waits
  until you finish, and is dropped if you said something.
- Settings › Providers › Transcription lists the desk's own models under
  one title, Free and private local models, by name and size, with their
  credits behind a button, and Use for drops its subscriptions hint.
- The Call assistant in Settings › Providers › Use for answers calls to the
  desk, and says so. On a call to a teammate it only says again a reply the
  teammate wrote to be read, metered on the Chat budget as its call
  assistant line.

## [0.35.2] - 2026-10-09

### Changed

- Spending is three budgets, Chat, Voice and Images, each with its own
  optional daily and monthly limit, and no limit unless you set one. A
  call is stopped only by a budget it pays into, so a call on a
  subscription or the desk's own voice is never ended by a spent budget,
  and a refused call says which budget is spent. An earlier version's
  shared limits carry over as the Voice and Images limits.
- Hotline Agent teammates on a provider key count against the Chat budget,
  at what each reply actually cost. When it is spent, a turn stops with
  "Chat budget spent" before anything is sent. Sign-ins, local models and
  ACP agents are not counted.
- Settings › Providers › Use for names Transcription and the Call assistant
  as rows of their own, and Add provider lists every service by name again;
  the cards stay in the welcome.
- Subagents still running show at the top right of the message box instead
  of in the conversation's header. One is named, several are counted with a
  menu, and pressing one opens its run beside the conversation. Side threads
  stay in the header.
- On a call, a teammate sounds like itself rather than an assistant in
  front of it. It speaks in the first person with one voice, never as "my
  session" or "the main agent", and gets straight to the point without
  "Good to hear…" openers or sign-offs, asking a question only when it
  needs one. When you ask for something to be done or looked up, such as
  putting the transcript in the chat, it starts on it straight away and
  says so briefly, instead of promising to or saying it can't.

### Fixed

- An answer on a call is one reply. It is still spoken as soon as its
  first sentence is ready, but the call and the chat show it as one message
  instead of a line per sentence, and an acknowledgement is no longer said
  twice when the teammate hands your request over.
- When a teammate on Claude Code or Hotline Agent has answered and only its
  subagents are still working, the answer is its reply in the conversation
  (on Claude Code it stayed in the Working card's steps) and the teammate no
  longer shows as Working. The message box works as it does between turns: a
  message sent then reaches the teammate at once, without stopping the
  subagents. Working comes back if the teammate goes back to work, and what
  it says once a subagent reports lands as any reply does.
- The call assistant's spend is what the provider billed. Each request
  reserves an estimate and is settled to its reported usage, cache reads
  and writes included, instead of keeping the estimate. Claude Haiku 5.5
  has its price, and a model with no listed price is metered at a high
  guard rate that the desk now logs.
- A teammate on an outside agent whose command never finishes starting no
  longer stalls the desk. Your other teammates keep answering, what you
  send them is saved, and Settings › Computer keeps loading. The stuck
  start gives up after 60 seconds, or 5 minutes the first time a command
  runs, since that run may be downloading the agent. The teammate shows an
  error card that names the command so you can try it in a terminal, and
  your next message to it tries again. Quitting Hotline now also stops
  any agent that was still starting, so none is left running.
- The desktop app keeps a log, `logs/hotline.log` in its data folder,
  with what it reports while starting up, why an agent failed to start,
  and any crash message. It is capped at 5 MB, and the previous file is
  kept as `hotline.log.1`.

## [0.35.1] - 2026-10-09

### Added

- When a new version is out, a small card in the window's bottom-right
  corner says "Update available", with Update… to open Settings › Updates.
  Closing it hides that version until a newer one arrives.
- When a teammate's turn fails on the network, at the provider or on a rate
  limit, its error card offers **Try again**, which runs the same request
  again without repeating your message in the conversation.
- Settings › Remote can keep an optional **Public address**. When
  Cloudflare Tunnel, ngrok or a forwarded port gives the desk an https
  address, paired phones learn it and use it away from home. Pairing still
  happens on your own network.

### Changed

- Every Settings screen now looks and works like the setup wizard and New
  teammate. Lists are rounded cards with roomier rows. A setting with a
  good default shows what it is now and opens only to change it (who new
  teammates think with, what computers run on, hearing). Two or three
  options are chips instead of menus (theme, after dictating, how a
  tool server runs and signs in). Hints are one line.
- Tools keeps a web search key behind Add key instead of four key boxes,
  and a tool server's environment is written as NAME=value lines.
- Providers adds a service from the same cards as the welcome. A
  provider's page shows its connection at the top and offers All or Only
  some models, each switched on or off and saved at once.
- Secrets adds a variable or a login from one form, with the two-step code
  folded away.
- The Conversation shortcut is now **Call your agent**, and a new **Call
  the desk** shortcut calls the desk from any app. Both are off until you
  set their keys, and pressing either during a call hangs up.

- The conversation's header shows the teammate's name without repeating
  its goal, which stays on the teammate's pane.
- The teammate's pane calls its own folder **Main workspace** and drops the
  "Also let it read" strip above extra folders.
- Settings › Computer links to how a teammate's computer is built.

### Fixed

- Settings › Updates shows a release's notes as formatted text instead of
  raw markdown, and each release now has notes written for people rather
  than GitHub's list of pull requests. The GitHub Release adds the full
  changelog beneath them.
- The update card and a call's card keep clear of the message box and the
  teammate's pane.
- The server installer edits its service file in a way both Linux and
  macOS `sed` accept, so its tests pass on a Mac.

## [0.35.0] - 2026-10-08

### Added

- A new room opens on a welcome that fills the window and walks you through
  setup in plain words: what Hotline is, four things that set it apart
  (it runs on your computer, you bring your own AI, a teammate can have a
  computer of its own, and you can check in from your phone), how
  teammates think — Hotline Agent, recommended, or an AI coding tool you
  already have — then connecting an AI service from six popular cards
  (Anthropic, ChatGPT, OpenRouter, xAI, Ollama, Copilot, with the rest a
  click away), and your first teammate. Once a service is connected the
  page folds to one card and Continue.
- On a Mac, a call hears you on the Mac itself, free and private, with
  Apple's on-device speech recognition (SpeechAnalyzer on macOS 26 and
  later). Calls then need a voice but no transcription provider, and
  Hearing offers On this Mac beside the desk's choices, kept per computer.
- The composer's microphone dictates: tap to start and stop, or hold to
  talk, and your words fill the field for you to review. Settings ›
  General › Shortcuts has Dictate (⌃⌥H by default) and Conversation, which
  work from any app, and After you stop talking can send the words itself
  after a second and a half, with Esc to cancel. Calling a teammate is the
  phone key in the conversation's band.
- A call shows the phone's animation: the desk's toad opens its mouth with
  the reply, bars round the mark follow the voice, and an arc runs while
  the teammate works.
- New teammate is one card for the name and the job, with goals to start
  from and a die that suggests a name, and every other choice folded to a
  good default.
- Skills can be offered to teammates all at once.
- A teammate can be given extra folders besides its own: a repository it
  should read, or a second project it may edit, without Whole machine. In
  New teammate and on the teammate's pane they sit with its working
  directory under Folders: Also let it read, with Add folder and a Can edit
  switch for each. Hotline Agent's file tools and protected shell open each
  one read-only unless Can edit is on, and nothing outside them; a harness
  is passed them when it takes extra folders and keeps its own permissions,
  while Hotline's own file help for it honours them; a teammate's computer
  sees them under /home/agent/folders. Changing them restarts a running
  teammate, and its computer, so a folder taken away is gone at the next
  step. The home folder, `/`, Hotline's own data and the teammate's own
  workspace cannot be added.
- The desk can hear you itself, free and private, on macOS, Windows, Linux
  and a headless server. Settings › Providers › Use for › Voice › Hearing
  lists two speech models to download once: Parakeet, 25 European languages
  and the most accurate (487 MB), and Parakeet English, small and quick
  (108 MB). Each shows its size, its progress while it downloads, and can be
  cancelled or removed; it is checked against the copy Hotline expects
  before it is used. Once one is installed, calls hear with it first, on
  every device that calls this desk, and it costs nothing against the
  spending limit. Until something can hear you, Voice points at them. About
  credits the models and the engine.
- Dictation works on Windows and Linux once the desk has a speech model:
  the composer's microphone, hold or tap to talk, and the Dictate shortcut
  hear you through the desk, with the meter following your voice and the
  words filling in about once a second. A Mac uses the desk too when its
  Hearing is set to something other than On this Mac. A microphone that
  won't open says whether it is missing, busy or not allowed.

### Changed

- The agent picker shows Hotline Agent on its own, with a link to
  Settings › Providers and the providers it can run on now, and the agents
  you already use (Codex, Claude Code, Cursor and others) as a second list.
- The app icon and the logo are the toad alone, and the titlebar's mark sits
  at the window's centre.
- A Mac's release is built with Xcode 26, and the desk's speech engine is
  linked only from an archive whose checksum matches the one pinned in the
  repository.

### Fixed

- Calling the desk is offered as soon as a provider can hear and speak,
  without restarting Hotline.
- A Grok sign-in shows Voice among what it can do.
- A spending limit of zero turns paid voice off but leaves a subscription's
  free voice working, and the call assistant no longer counts a sign-in or a
  local model against the limit.
- Deleting your last teammate opens an empty room with New teammate, not the
  setup welcome.

## [0.34.0] - 2026-10-07

### Added

- Every teammate can search the web with a new `web_search` tool, with no
  setup. It asks Parallel, Exa, Keenable and Firecrawl at once and fuses their
  answers, so one weak provider no longer decides the result. Duplicates and
  mirrors are merged, error pages and page chrome are dropped, results in the
  query's language and from authoritative sites rank higher, and the answer
  says when no result mentions a distinctive word you searched for. News
  queries favour recent stories from news sites, and a date in the query
  keeps results to that window. A provider that rate-limits or times out is
  left alone for a while, and a repeated search is answered from a short
  cache. Settings,
  Tools has a switch for each provider and an optional key, kept in the
  keychain; a provider with a key counts for more.

### Changed

- The server picker at the top of the sidebar is a compact account button:
  the server's tile and short name, with a dot on the tile while a remote
  server connects, can't be reached or is no longer paired. In the narrow,
  faces-only sidebar it is the tile alone, and its menu ends with "Add a
  server…".

## [0.33.4] - 2026-10-06

### Changed

- The desk now uses the phone's colours. Mint is the accent on both. Your
  bubbles are filled with it, and on a light background, text drawn in the
  accent is darker so it stays readable.
- A bare https link gets a card under its message, and a code block has a copy
  button in its corner, as on the phone.
- Each teammate's screen keeps what you left open there: the threads pane, the
  thread open in it, the teammate's own pane, and an unsent draft in every
  composer.
- While a turn runs, the bar at the top of the conversation shows only the
  pulse, without the line naming the current tool.
- A teammate's runtime is shown by the name Hotline lists it under, instead of
  its npm package name.
- The model catalogue is updated from models.dev.
- Phones on the latest update get lighter frames: shorter history within a
  size limit, no tool output, phone-sized pictures and faces, and a keepalive
  that notices a dead connection.

### Fixed

- The window stays responsive when switching teammates. A thread list no
  longer waits for every picture in the conversation to load. Conversations
  and diagrams you have already viewed open from a cache. Resizing and
  maximising no longer stutter.
- Starting a fresh chapter no longer waits for the handoff note. The chapter
  closes at once and the note fills in when it arrives.
- Link cards, searches, chapter lists, computer status and checks for agents
  and runtimes no longer hold up other commands. A provider that fails is not
  asked again straight away.

## [0.33.3] - 2026-10-05

### Changed

- A thread a teammate handed to another is read along. It reads like a
  conversation between the two of them, with the brief in full in the
  sender's voice, and in place of the composer a line saying who handed what
  to whom, with a way to the sender's conversation to steer it. Its turn can
  be stopped; while the teammate is waiting on you, that line is where you
  answer. The desk turns away anything else typed into it.
- Your conversation with a teammate other teammates keep handing work to no
  longer carries a line for each handoff. One line says what it is working on
  and from whom, and opens its threads.

### Fixed

- When a teammate stops or collaboration is revoked, whoever had messages
  waiting on it is told once, with the teammate's name, instead of once per
  message with its id.
- Starting a work thread, or handing work to a teammate, no longer makes you
  wait several seconds for anything to appear. The thread used to open only
  after its agent was ready, which meant granting the computer, reading the
  conversation it started beside, and starting the harness or connecting every
  tool server. It now opens at once with your task already in it and shows as
  working while the agent comes up, and the first turn begins the moment it is
  ready. Lines you add meanwhile wait their turn, and an agent that cannot start
  says why in the thread instead of leaving it hanging.

## [0.33.2] - 2026-10-05

### Fixed

- A Hotline Agent teammate on GitHub Copilot now remembers what it said.
  Copilot's chat route dropped the text of the teammate's earlier replies
  before the model read them, so it saw only its own tool calls and could post
  the same thing again on every turn, such as a scheduled standup repeated in
  each later reply.

## [0.33.1] - 2026-10-05

### Fixed

- A Hotline Agent reply that reached the chat just before the model's stream
  dropped, or before a stop or new message cut the round short, is now kept in
  the agent's own history. Before, the agent never saw it and could post the
  same reply again on the retry or in its next turn, which is how a scheduled
  standup could arrive three times.

## [0.33.0] - 2026-10-04

### Added

- A server running `hotline serve` relays for the desktops paired with it as
  owners. Choose the server under Remote → Relay on the desktop, and phones
  reach the desktop through the server, without a VPN. The server passes the
  encrypted session along and cannot read it; the phone still checks the
  desktop's own key. The relay address goes to phones in the pairing QR and
  when they next connect, and phones fall back to the desktop's own address.
  Phones need the next app build to use it.

### Changed

- Phones link through the sealed QR or pairing link. The six-digit code and
  older bearer pairing are removed. Phones paired with the six-digit code
  before 0.33 scan the new QR once. Their old grants stay listed as needing a
  re-pair and can still be revoked.

### Fixed

- A handoff's line in the conversation says what it is: "Handed to Mack" in
  the sender's chat and "From Clementine" in the receiver's, where both used to
  read "Side thread".
- An answer's preview skips an opener like "On it." and quotes what came back.
- Answers and handoffs from a colleague show their picture, not an initial.
- The side-thread chip leaves the header while the threads pane is open, which
  lists it, instead of shrinking to "Si…".
- The permission to hand a teammate work says it arrives in a work thread of
  their own, not their main conversation, and so does the handoff tool's own
  description to agents.

## [0.32.0] - 2026-10-04

### Added

- Threads open in the right-hand pane, whatever they are. The pane lists the
  open teammate's work threads, handoffs ("from Mack"), conversations with other
  teammates, subagent runs and calls, work first, with the closed ones folded
  away. Pressing Open on any of their lines in the conversation reads that
  thread in the pane with the conversation's own transcript and cards, so a
  handoff, a peer conversation, a run and a finished call can all be read, and a
  card in any of them is answered where it is. Runs and calls are read-only. The
  floating work card now shows only the turn in progress, and the separate pane
  for a conversation between teammates is gone.
- A handoff to a teammate no longer lands in their main chat. It opens its own
  work thread on them, with their full tools and the context of who sent it, so
  the person can keep talking to that teammate while it works. The result comes
  back to the sender's chat, both chats show a marker for the thread, and a
  handoff's row in the side-thread pane says "from Mack". A teammate may have
  three work threads at once; a handoff to one that is fully busy waits its
  turn. Threads share the teammate's computer one at a time, and one that finds
  it in use is told who has it.
- A permission card raised while a colleague is answering a teammate can now be
  answered, and what two teammates said to each other is found by
  `search_thread`.

- Side threads live in a pane docked on the right, not in the floating work
  card. The pane lists the open teammate's side threads: title, a dot for
  running, waiting on you, parked or archived, the last line and when, with the
  archived ones folded at the bottom. A row opens the thread inside the pane,
  with a back arrow, its own composer, Archive, and Continue on an archived one;
  a parked one says it is parked and that saying something wakes it. Starting a
  side thread, or pressing Open on its line in the conversation, opens the pane
  on it, and More has a Side threads entry for the list. The work card stays for
  a turn's steps and subagent runs.
- The right pane is resizable like the team list: drag its edge (arrow keys
  step it, double-click puts it back), and the width is remembered. In a window
  too narrow for the team, the conversation and the pane side by side, the pane
  lies over the conversation instead of squeezing it. Escape steps back from a
  thread to the list, then closes the pane.
- While a teammate is busy, you can start a side thread with the same
  teammate for another topic: choose "Start a side thread" under More, and it
  opens at once, empty, named by the first thing you say in it. It runs in parallel in its own context, so
  nothing it does reaches the main conversation, and you chat with the teammate
  in it from the right-hand pane for as long as the topic lasts. A chip next to the
  subagents shows it while it runs, and the teammate does not close it on its
  own: it archives when you say you are done or press Archive.
- A side thread is no longer lost when it goes quiet. After a few hours, or a
  restart, it is parked: still open, listed under the teammate's Threads, and
  saying something in it brings it back where it left off. An archived thread
  has a Continue button that reopens it, with the teammate's own memory of it
  when its agent can resume, and from the thread's transcript when it cannot.
- When a side thread is archived, the conversation keeps its title and a
  one-line outcome with Open, and a closing note (goal, what got done, what is
  still open, key files) is written for `search_thread` to find.
- A teammate runs at most two side threads at a time. Only running agents count:
  starting a third parks the one you have left alone longest, and parked and
  archived threads take no place.
- A voice call with a teammate is kept: what you and the voice said, and the
  teammate's reports it relayed, are saved with the call and survive a restart.
  `search_thread` finds them, and the conversation shows one quiet line for the
  call, "Call · 4 min · Hung up". A call a restart cut off is closed and says so.
- Pin up to three teammates to the top of the team. Pinned teammates sit above
  the list as larger faces with their names under them, keep their status,
  unread and working marks, and reorder by dragging (or Move left / right in
  the context menu). Pin or unpin from a teammate's right-click menu or the
  foot of its pane. The pins live on the desk, so every device shows the same
  ones, and Ctrl+1 to 9 count them first.

### Changed

- A permission card in a side thread now reaches your phone as a push, like
  one in the main conversation, and marks the teammate as waiting on you in
  the team list. Answering it from the notification works in the thread. A
  teammate's `search_thread` now also finds what was said in its side threads
  and subagent runs, naming the thread.
- A direct call's voice now talks as the teammate: it remembers what was said
  on the call, knows the teammate's goal, its project's `AGENTS.md` and its
  last chapter's note, and speaks to you as "you". A scheduled prompt in the
  conversation is no longer mistaken for something you said. When it passes
  work on, the teammate is also told what was said on the call that it had not
  heard, ahead of your words, without that showing in the conversation.
- Without a chosen voice model, the desk now picks a mid-tier fast model
  (flash, mini, fast) ahead of the lightest ones, which were too thin to hold
  a conversation.
- A teammate's drawn picture has character: the house style asks for two to
  four taste decisions that tell one story about who it is (a mood in the
  eyes, a marking, hair, what it wears, one small accent) instead of a plain
  jacket and no pins or props, and teammates are told to name theirs when
  they draw themselves.

### Fixed

- A permission card raised in a subagent run is refused at once instead of
  waiting for a button nobody could press: the run's agent is told no and goes
  on.

## [0.31.1] - 2026-10-02

### Added

- Teammates know whether you are writing from the desktop app or your phone,
  without it showing in the conversation, and act on it: at the desktop,
  "open it in my browser" opens your own default browser; from the phone,
  browsing happens on the teammate's computer and comes back as a link,
  screenshot or file.
- A teammate can have its own voice for direct calls, picked on its card from
  the voices the desk speaks with. The teammate pane's header is now one card
  with the picture, name, goal and voice.

### Changed

- A direct call answers at once, in the teammate's own first-person voice,
  while the teammate does the work in its session. Asking how it is going is
  answered from the conversation without interrupting the teammate, and the
  finished reply is told in the teammate's words rather than cut to its first
  two sentences.
- A call points to a list, table, file or link in the chat instead of reading
  it out, says a link as its site's name rather than spelling the address,
  speaks long replies in pieces, and does not repeat a bare acknowledgement.

### Fixed

- Grok live transcription connects again; calls using it no longer report
  that live voice input is busy.
- The first Grok speech clip plays before a full second is buffered.
- Talking over a direct call's reply frees the call for your next turn.

## [0.31.0] - 2026-10-02

### Added

- Call a teammate directly through their existing conversation, session and
  permissions. The call stays with the chosen desk and teammate; only replies
  belonging to that call are spoken. Hold, interrupt and hangup stop speech
  without canceling teammate work already accepted. Call the desk remains
  the primary entry point.
- Desktop and server support for finalized on-device phone transcripts.
  Compatible companion builds with native speech recognition can send text
  without a remote transcription provider or transcription charge. Older
  clients keep the recorded-audio path; the desktop update does not install
  the phone's native module.
- Native Grok speech through an xAI API key, with live transcription and
  streamed speech. Experimental Grok subscription speech uses the existing
  sign-in and must be selected explicitly in Settings > Providers > Use for.
  It is never chosen automatically or switched to paid API speech on failure.
  Access depends on provider entitlement and limits; subscription speech adds
  no estimated API speech spend, while dispatcher and agent costs still apply.
- Mermaid diagrams render inside messages, with a source toggle. Diagrams,
  sent pictures and computer captures open in the window's own viewer, where
  they can be shown at full size.
- Agents the ACP registry ships as prebuilt archives can be teammates. The
  first start downloads the archive for this computer and checks its published
  SHA-256 when one is provided. Later starts reuse the installed version;
  unsupported platforms show why the agent is unavailable.
- Grok draws. Connect xAI with a key or sign in with your Grok subscription
  and teammates can make and edit images with Grok Imagine (up to five
  reference images). A key is charged within the spending cap; the
  subscription draws on your plan.

### Changed

- Calls can play speech as playable chunks arrive instead of waiting for the
  complete reply. Supported providers also receive microphone audio while
  you talk; other providers retain whole clips.
- An empty message input offers a waveform button to call that teammate.
  A draft switches it to Send; Stop stays separate while work is running.
- A subagent a teammate has running shows in the conversation's header, so
  you no longer scroll back to find it. Pressing one opens its task, steps
  and replies in the work card. The header clears when the run finishes;
  its line in the conversation keeps the result and still opens the run.
- ACP teammates, including Claude and Codex, can show subagents as separate
  runs when their adapter accepts and reports ACP's draft subagent capability.
  Adapters that do not report subagent sessions keep showing their work as
  tool calls on the teammate's turn.
- A teammate's face in the rail turns a ring while something is on its way:
  its session starting, which can take a while when an agent is first
  downloaded, or its picture being drawn.
- A ChatGPT or Grok subscription is now the first choice for images when
  you haven't picked one, ahead of paid keys, rather than needing to be
  picked by hand. A subscription that fails can fall back to another
  subscription, never to a paid API.
- Default avatars, including setup, are drawn as the Hotline crew: a matte
  collectible bust with cream eye domes and slot pupils, varied head shapes
  and the teammate's own colour. Custom subjects and themes bypass the crew
  preset, and a photo can be used directly. Existing avatars and protection
  for pictures chosen by the person are unchanged.
- The website has a refreshed introduction, current desktop and phone
  screenshots, and a clearer explanation of a teammate's own computer.

### Fixed

- Voice detection gives an established utterance a quieter continuation
  threshold and 1.2 seconds to pause. Brief noises must contribute enough
  measured speech time to start a turn, and missing meter samples no longer
  end one early.
- Direct teammate calls remain available when speech is configured but the
  desk dispatcher is unavailable, including text calls without remote STT.
- Pasted pictures become attachments in the message input, including on
  WebKitGTK desktops where the image is only available from the system clipboard.
- Reactions under message bubbles are no longer clipped by the row layout.
- Removing an MCP server clears its stale missing rows from the tools list.
- A picture a teammate made showed twice in the conversation when it then
  sent the same file. Sending a picture just posted by `generate_image` is
  now answered without posting it again.
- OAuth MCP sign-in on a server desk can finish from the desktop by pasting
  the browser's final redirect address. Only that sign-in's own callback is
  accepted; a wrong address leaves it waiting (BRO-154).
- Unavailable harnesses explain when the CLI is installed for another account
  or off the desk's PATH, instead of only saying "Not installed". Reasons
  remain visible only to the owner (BRO-139).
- A first server installation runs the desk as the person installing it,
  including through `sudo`, so it can find their harnesses and logins.
  Root-only installs choose the single person's account or a dedicated service
  account. `--user NAME` chooses explicitly; the desk never runs as root and
  upgrades preserve the existing service user (BRO-139).

## [0.30.0] - 2026-09-30

### Added

- Call the desk. The phone button in the title bar starts a voice call with
  the whole room, not one teammate: a dispatcher hears you, answers in a
  sentence or two, hands work to teammates by name, and tells you when it
  lands. The call floats in the window's bottom corner with hold, hang up
  and press-the-mark-to-cut-in, so the conversation and composer stay
  usable. Anything that needs your approval still arrives as a card, never
  a spoken yes. Calls are for the owner's own window and phone; a desk on a
  server takes them the same way (BRO-146, BRO-168, BRO-170).
- Teammates can make images. A `generate_image` tool on every harness draws
  through your connected OpenRouter, OpenAI or Google key, saves the file in
  the teammate's workspace and posts it in the conversation, within the
  spending cap (BRO-174).
- A teammate can set its own profile picture: "make an avatar for yourself"
  draws one and `set_avatar` puts it on the roster (BRO-173). When images
  are available, adding a teammate offers to make one for them, drawn from
  their name and goal within the spending cap (`avatar.generate`).
- Experimental: images through a ChatGPT subscription. Pick "Codex (ChatGPT
  subscription)" for images in Settings > Providers > Use for and they come
  from your ChatGPT sign-in instead of a paid key. It is only ever used when
  picked, never falls back to a paid provider, and does not count against
  the dollar cap; ChatGPT's own limits apply, and the endpoint it uses is
  Codex's internal one, which OpenAI can change (#120).
- Settings > Providers has a "Use for" block: pick which connected provider
  and model draws images, hears you, speaks, and answers a call, each with
  Automatic as the first choice, and set one daily and monthly spending cap.
  Voice follows the same cap once it is set; images and voice still keep
  separate tallies, and the block shows their sum (BRO-175).
- The call assistant can run at a chosen thinking level: pick its model in
  Use for, then Low thinking for a quicker answer from a stronger model,
  where the model offers levels.

### Changed

- A turn's work opens as a card floating under the header instead of a
  pane beside the conversation, one height, following what arrives. Steps
  read cleanly: commands without the shell wrapper and leading `cd`, tool
  ids as words, output without colour codes or progress redraws, a shell
  tool's JSON as what the command printed, an edit as its changed lines,
  and a teammate's thinking as one Thinking row you open. The card belongs
  to its teammate: it hides on Settings and on a teammate with none open,
  and is there again when you come back. In a narrow window it docks under
  the composer instead of covering the conversation.
- A long turn keeps its last message in the conversation and the roster
  preview (#112), and consecutive scheduled runs group into one row (#113).
- The first-run screen offers Connect to a server beside creating a first
  teammate (BRO-151).
- ChatGPT's model list asks as the installed Codex, so new models show on
  Refresh (BRO-162).

### Fixed

- On a served box, `hotline pair`, `devices`, `revoke`, `status` and `wire` find
  the service's room without `HOTLINE_DATA_DIR`: with no `--data`, no
  `HOTLINE_DATA_DIR` and no desk in your own data folder, they use the room the
  hotline service names, then `/var/lib/hotline/room`. When your account cannot
  read that room, the error names it and the `sudo -u` command to run as the
  service's user, and "no door.json" points at the service's room (BRO-152).
- Anonymous connections behind a tunnel can no longer hold a fixed set of
  slots and block paired devices from reconnecting. Pending sockets rotate
  under pressure and expire five seconds after acceptance; authenticated room
  and viewer sockets use separate device-based limits (BRO-163).
- A blank desktop's setup screen offers Connect to a server beside creating a
  first teammate, so a computer that only reaches a server never has to make a
  local teammate to get past it. Pairing switches the window to the new desk
  even when the shell announces the desk list after answering the pairing
  (BRO-151).

### Security

- Update Rustls to 0.23.45 for RUSTSEC-2026-0285, which fixes TLS 1.3 handshake
  messages accepted across encryption-level boundaries (BRO-164).
- Document the Cloudflare rule and rollout checks for redirecting the public
  tunnel hostname from HTTP to HTTPS (BRO-165). The edge change is deployed
  separately from the application.

## [0.29.0] - 2026-09-29

### Added

- The desktop app can be the owner's window onto a desk on a server. Add a
  server from the rail's menu or Settings → Desks by pasting the link
  `hotline pair --link` prints there, or by pairing over SSH, which runs
  `hotline pair --json` through your own `ssh`. The window holds this
  computer's desk and any paired ones side by side, with a switcher in the
  rail; each keeps its own teammates, read marks and conversations.
- On a desk on a server, what you do on this computer's desk works the
  same: folder pickers and "reveal" browse the server's disk, sent files
  open and save from it, attachments are carried up to it, cookies come
  from this computer's browsers, and a teammate's computer opens in the
  window's own viewer, with a Files panel for its home. Desks not on
  screen still toast and count unread.
- Settings → Desks lists desks, their state, and forgets one. A desk that
  no longer recognises this computer says so, with Pair again. A desk this
  computer can't reach yet stays listed with the reason and keeps retrying.

### Changed

- New computers are created on Hotline Computer 0.10.3 or newer, whose
  uploads never replace an existing file; files sent into a computer from
  a paired window need it. An existing computer keeps the release it runs
  until it is updated or removed.
- `hotline pair` shows only the QR, so a casual copy of the terminal never
  carries the pairing secret. `hotline pair --link` prints the link to paste
  into a desktop.

### Fixed

- A long piece of work stays one chapter. When a teammate's model filled its
  context mid-turn, the chapter closed and another opened, over and over
  during a long handoff, and each close cut the handoff's collaboration
  short. The teammate now carries on inside the chapter it was in.
- The starter suggestions no longer appear under a conversation that has a
  history, such as a teammate whose recent work all came through handoffs.
- A desk that isn't on screen counts a new line from the teammate it last
  had open as unread, in the desk switcher and the dock badge.

### Security

- A teammate's computer viewer on a server desk never holds the desk's owner
  credentials: it opens with a single-use token for that one screen, and its
  window can call only the four commands it needs.
- The paired-desk list (`desks.json`) is readable by this user only.

## [0.28.1] - 2026-09-28

### Fixed

- Switching to a teammate with a long history is immediate, and typing no
  longer lags while teammates work. The desktop now opens a conversation on
  its most recent messages, as the phone already did, and loads older ones as
  you scroll up. A search result or quoted reply further back loads back to
  it.

## [0.28.0] - 2026-09-28

### Added

- Every message has react, reply and copy. Hover a bubble for a small bar
  beside it, or right-click it with nothing selected for the same actions as
  a menu; with a few words selected, right-click still copies just those.
  React offers the phone's six emoji. Reactions sent from the phone now show
  as reactions on the desktop too, instead of as messages.
- Settings → General → Appearance picks the theme: System, Light or Dark. The
  window's own title bar and frame follow the choice.

### Changed

- The window stays responsive while a teammate streams a reply into a long
  chapter, and coming back to a teammate shows their conversation at once.
- Search no longer slows down as history grows. The first launch after this
  update rebuilds the search index once, which takes a few seconds on a large
  room.
- The desktop holds one connection to the room instead of several, loads
  Settings the first time you open it, and draws the working teammate's mark
  far more cheaply, most noticeably on machines without a GPU. The mark now
  breathes in small steps rather than a smooth fade.
- Launching no longer waits on your login shell: the PATH it gave last time
  is used at once and checked again in the background. A change to your PATH
  applies from the launch after it is noticed.

### Fixed

- A search that cannot read its index says search is unavailable, in the
  window and to teammates searching their own conversations, instead of
  reporting no matches.
- A teammate's state in the list can no longer stay out of date after a burst
  of activity.
- The install script reports a server whose desk runs as another user as
  running, instead of not started.

## [0.27.0] - 2026-09-27

### Added

- `curl -fsSL https://hotline.dev/install | sh` installs the desktop app, and
  `-s -- --server` installs the headless desk under systemd. Windows uses
  `irm https://hotline.dev/install.ps1 | iex`. Every download is checked
  against the release's checksums. Run again, the script says what is
  installed and what is available, and asks before updating.
- `sudo hotline update` updates a server installed by the script: it checks
  the release, verifies the download, swaps the binary, restarts the service
  and puts the old binary back if the new one doesn't come up. The room and
  its pairings are untouched. `--check` only reports. A server on 0.26.0
  gets this release by running the install script again.
- The owner's phone changes a teammate's access from its card: full access
  for a Hotline Agent teammate, the mode a harness runs in (asking first
  before a mode that stops asking), and whether it may keep its own
  background work. A mode chosen anywhere is now kept across restarts.
- A teammate's computer has a CPU limit as well as memory, set on sliders in
  half steps on the desktop and on the owner's phone. The sliders stop at
  what the machine has, read from Docker or Podman, else the machine itself.
  Apple container gets whole CPUs. The phone can also switch a teammate's
  computer on and off.

### Fixed

- What a harness teammate says after its turn has ended, such as the result
  of work it sent to a subagent or its own background task, reaches the chat
  and the phone when it arrives, not only after your next message.
- On Windows, a terminal window no longer opens every few seconds while the
  teammate pane checks on computers, and a clean install launches instead of
  asking for VCRUNTIME140_1.dll.

## [0.26.0] - 2026-09-26

### Added

- Hotline runs on a server. `hotline serve` is the desk with no window, the
  same room, teammates, schedules and computers, run under systemd on Linux
  and reached from your phone. Each release now carries
  `hotline-server_<version>_linux_x86_64.tar.gz` and `_linux_aarch64.tar.gz`,
  with the binary and a systemd unit. It keeps its secrets in owner-only files
  under the room (`--store file`) and refuses to open a room that another desk,
  the desktop app or an import has open. `hotline status` checks on it.
- A phone pairs with a server by scanning the QR code `hotline pair` prints.
  After that, every connection is a sealed channel to the server's own key,
  so a self-signed certificate or a proxy in front is fine, and no token
  travels. `hotline devices` and `hotline revoke` manage the phones. The
  phone can open a teammate's computer over the same channel.
- Stopping or restarting a served desk is clean. What you said that was still
  waiting is kept and delivered after the restart, turns running get 30
  seconds, and a turn that has to be cut off says so in its conversation.
- Settings → Remote on the desktop can also show a sealed QR code for phones
  that support it. The six-digit pairing is unchanged.
- The docs have a Server section and a Phone section at hotline.dev/docs.

### Fixed

- A harness whose own sign-in expired says so and signs in again privately,
  instead of failing with "Agent connection failed" and replaying the turn.
- What a harness writes about a failure reaches its hint in whole lines, and
  only while a sign-in is actually running.

## [0.25.0] - 2026-09-26

### Added

- You can rename a teammate, change what it's for, or delete it from your
  phone, from Edit on its card. The phone can change only the name and the
  goal; how far a teammate reaches, its tools and its computer still change
  only at the desktop.

## [0.24.0] - 2026-09-26

### Added

- You can add a teammate from your phone. It may set a name, a goal and a
  harness, and the desk gives the teammate a fresh workspace, workspace
  reach, no computer and no background work: a phone never widens that,
  and the desktop still can. Only a harness ready on this desk is accepted,
  and a retried request answers the teammate already made rather than a
  second one.

### Changed

- A colleague's answer reads as part of the conversation: their face,
  their name and the start of what they said, hung under the row before
  it. A "talked with" marker whose answer has arrived no longer shows
  twice, and your own answer to a request stays on its card.

### Fixed

- A pause between two teammates that go back and forth offers live
  controls every time, and keeping going or stopping settles both sides,
  instead of the next pause showing up in old history with dead buttons.
- The result of a handoff that waited on you comes back to the teammate
  that asked for it, even if the desk restarted in between.

## [0.23.0] - 2026-09-26

### Added

- A teammate can hand work to a colleague as well as ask it something. A
  question is answered on the side and leaves the colleague's conversation
  with you alone; a handoff waits for the colleague to finish what it is
  doing, arrives in its own conversation with everything it knows, and the
  result comes back to the teammate that asked. The approval you give a
  pair covers both, and a pair you approved before this release asks once
  more before its first handoff.
- Two teammates that go back and forth twelve times without you pause and
  ask whether to keep going.
- A teammate can see what its colleagues are doing: whether each is idle,
  working, waiting on you or stopped, and what it is working on, never
  what anyone said.
- On the desktop, a reply's steps open in a pane beside the conversation
  that follows the newest line, instead of expanding inside it.
- A paired phone can read back pictures you sent, including ones sent from
  the desktop.

### Changed

- A teammate no longer sits waiting while a colleague answers it or while
  you answer a request. It carries on, and the answer arrives later as its
  own message, waking the teammate if it was idle. A turn that began this
  way says why. Answers survive a restart of the desk and are heard once;
  a request nobody answers in a day is taken down and the teammate told.
- A teammate told you answered a request hears "The person answered"
  rather than "The person did it".

## [0.22.0] - 2026-09-25

### Added

- A message you send to a Claude Code or Codex teammate while it works now
  reaches the task it is on, the way it does for a Hotline Agent teammate,
  instead of waiting for it to finish. Other agents still read it when they
  are done.
- The desk tells a paired phone which teammates are waiting on you, and
  lets it read what two teammates said to each other, ready for the phone
  app to show both.

### Fixed

- A reply from an outside agent that was cut off and followed by another
  shows as two messages instead of one run together.

## [0.21.0] - 2026-09-24

### Added

- A reply sent to your phone can arrive as the teammate's own message,
  with their picture, and a notification about something that needs you
  says what kind of request it is and which one, so the phone can offer
  its answers right in the notification.

### Changed

- Your phone stays quiet while you are using Hotline on the desk, and a
  teammate's reply reaches it as one notification when the teammate is
  done, instead of one for every message along the way.
- A Hotline Agent teammate with tool servers granted sends much less with
  every request: it keeps a list of those servers' tools, one line each,
  and reads a tool's full description only when it is about to use it.
  Large servers, such as Linear's, no longer cost more than the rest of
  the conversation on every step.
- New computers are created on Hotline Computer 0.10.2 or newer, which
  fills a field with a saved login even when the teammate also sends an
  empty text beside it, instead of refusing the fill. An existing computer
  keeps the release it runs until it is updated or removed.

### Fixed

- A teammate on GitHub Copilot's GPT Codex models, or on a Copilot model
  only offered over its newer route, no longer has to put something in
  every box of a tool it uses. It can leave out what it is not using, so
  it no longer types an empty text into a password field beside the
  saved login it meant to fill.
- A teammate knows the day and the time of each message you send, so a
  conversation that runs past midnight no longer believes it is still
  yesterday, and a teammate can tell the morning from the evening.
- A damaged line in the room's records no longer stops every command-line
  tool source from starting. Only a source whose launch values could not be
  moved into the system's credential store waits, and it says why.

## [0.20.0] - 2026-09-24

### Added

- The team list at the left can be resized by dragging its edge. Drag it
  past its narrowest and it becomes a column of faces, each showing its
  name and what it is doing when you hover; drag further and it closes.
  The button at the top left and Ctrl+B (⌘B on a Mac) close and open it
  too, and a drag from the window's left edge brings it back, the way you
  left it. A double-click on the edge resets it. Hotline remembers all of
  it. In a narrow window the list is always the column of faces beside
  the conversation, opened and closed the same way; there is no longer a
  separate screen for the list with a back arrow to reach it. The
  teammate pane opens beside the conversation whenever the list leaves
  room for both, and takes the conversation's place when it does not.
- Settings has a new icon, two sliders, in place of one that read as a
  light-mode sun.

### Changed

- The Hotline mark picks up the phone: a receiver now rests across the
  toad's eyes on the working mark and the app icon, while the title bar
  and the tray keep the plain toad. While a teammate
  works, how it holds the receiver tells you what kind of work it is:
  up at the ear while it thinks, low while it reads, swinging as it
  searches, tucked at the shoulder while it edits, hopping while a
  command runs, and back on the cradle, ringing, when it is waiting on
  you. The three dots are gone: while a reply is on its way the receiver
  lifts off into a moving line above the toad, which watches it, and when
  the reply lands it reels back in and hangs up. The toad wakes up from
  behind the message box when a teammate starts working and sinks back
  down behind it when the work is done.
- A teammate's name appears once, at the head of their conversation, with
  a quiet line beside it saying what they are doing, or what they are for
  when they are not working. Their model and effort have moved there from
  the title bar, which now holds only the mark, and the message box just
  says Message. Pressing the name opens the teammate's pane; the separate
  info button is gone.
- The teammate pane opens on who they are, like a contact card: their
  face, their name and their goal, each edited in place. Under it come
  the working folder, then Permissions, Computer and Tools under their
  own headings, then schedules and threads.

### Fixed

- On Linux, the window's edges and corners show the resize cursor, so you
  can see where to take hold of the window to resize it instead of
  guessing.
- Resizing the window no longer leaves the conversation scrolled up from
  its latest message: if you were at the bottom, you stay there.
- The first message after a long quiet starts the new chapter. A chapter
  that had gone quiet could close a moment after that message arrived,
  leaving the message and its reply in the old chapter, drawing "New
  chapter" one message later, and costing the teammate its memory of the
  reply it had just given.

## [0.19.0] - 2026-09-24

### Added

- A teammate can send you a file in the conversation: a report from its
  workspace, a file from its computer, or a screenshot of its computer's
  screen. It arrives as a message from the teammate, with what it said
  about it. A picture shows in the conversation and opens full size when
  you click it; a PDF opens in your viewer when you press Open; anything
  can be saved where you choose or shown in its folder. Nothing opens by
  itself. Pictures are sent as JPEGs of at most 2000 pixels and other
  files up to 25 MB, and Hotline keeps its own copy, so the file stays in
  the conversation after the teammate's folder or computer changes. A
  paired phone is told of the file like any reply and can fetch it from
  the desk.
- Opening Hotline while it is already running brings its window back
  instead of starting a second copy. Two copies on the same data would
  both run its schedules, answer its phones and write its conversations.
  After an update, the new version waits for the old one to close rather
  than giving up. A development build still runs next to the installed app.
- The desk can show a paired phone a teammate's scheduled jobs and loops,
  kept current as they are made, fire and are cancelled, ready for the
  phone app to list them. The phone can only read them: making,
  cancelling and quieting a job stay at the desk.

### Changed

- Hotline Agent teammates on Claude use Anthropic's prompt caching. Over
  an Anthropic API key, each step of a reply reads the conversation so far
  from the cache instead of paying full price to send it again; through
  OpenRouter, the teammate's instructions and tools are cached. Long
  conversations cost less and start answering sooner.
- A long command costs a teammate's conversation far less. A megabyte
  of build log used to stay in the conversation as 256 KiB and go out
  again with every later request. Now the teammate sees 16 KiB: how
  stdout and stderr each start and end, without colour codes or redrawn
  progress lines, plus the size and the file that holds all of it. A
  finished command's output is shown once, not again when the teammate
  waits on it. Tools from a granted server are cut at 64 KiB, and the
  whole result is kept on disk as before.
- New computers are created on Hotline Computer 0.10.1 or newer: a
  repository describes itself in a manifest and its desktop app builds and
  launches, a screenshot can be of one window or region, and a long
  command answers with its end and where the rest is. It is the first
  release whose screen a teammate can send you. An existing computer keeps
  the release it runs until it is updated or removed; on one older than
  0.10, sending a screenshot says so and points at the teammate's Update.

## [0.18.1] - 2026-09-23

### Changed

- A teammate's computer that is downloading shows as a ring filling in
  where its computer button sits, instead of a progress line in the
  conversation. You keep talking while it downloads, and the button
  appears when it is ready.
- The conversation no longer narrates Hotline's own work. There are no
  more lines saying a computer finished downloading, joined or was
  updated, that the model or provider changed, that a request is being
  retried, that the context was reset, or that a chapter closed without
  a handoff note. What is left is what you and your teammate said and
  did, and any reply that failed.
- If a computer update you pressed cannot download, the teammate pane
  says why under the Update button. Pressing Update again clears it.

## [0.18.0] - 2026-09-23

### Added

- A Hotline Agent teammate can hand work to a subagent: a fresh worker that
  runs as the teammate, in the same folder with the same tools and model,
  but with none of the conversation. The teammate keeps talking with you
  while the subagent works, and tells you what it found when the report
  comes back. Each subagent is one line in the conversation that says how
  it is going; press it to read everything the subagent did. Up to four run
  at once, and stopping the teammate stops them.
- A quiet schedule can speak up when it finds something. A Hotline Agent
  teammate on a quiet run can hand over what it found, once per run. When
  the run ends, the teammate tells you in the conversation like any other
  reply, and you are notified. Everything else the run says stays out of
  the way, and a run that finds nothing is as silent as before, now also
  without a desktop notification.

### Fixed

- Turning Remote off now stops notifications to paired phones. Before, a
  phone that had registered for notifications kept getting them while
  Remote was off. Turning Remote back on resumes them without pairing
  again.
- A message to a teammate that cannot start now says why, for example a
  working folder Hotline cannot write to. The words you typed go back in
  the box. Before, the reason was lost and every message only said "That
  teammate is not running."
- Removing a tool source takes it off every teammate that was granted it.
  Before, each of those teammates kept a warning that the server no longer
  exists. Saving your tool sources also clears any such leftovers from
  earlier removals.
- Updating a teammate's computer no longer stops what the teammate is
  doing. The new version downloads in the background and swaps in once
  the current turn ends. Changing the computer's memory, process limit,
  folders or secrets no longer restarts the teammate either.
- On Linux, choosing a time for a one-off schedule no longer freezes the
  window. Pick the day from a list of the next 30 days, and type the time
  as `9:30`, `14:00` or `2pm`.
- Escape in an open menu closes just the menu. The menu never took focus
  when it opened, so Escape went to the window and closed the whole pane
  the menu was in.

### Changed

- The button that opens a teammate's computer is a computer icon instead
  of the word "Screen".

## [0.17.7] - 2026-09-23

### Added

- xAI and ChatGPT read their model lists from the provider. Refresh on
  either provider's page shows what your account offers today, and a new
  connection reads it straight away. This works for an xAI key and a Grok
  subscription sign-in alike. Until you refresh, the bundled list stays.

### Fixed

- On Linux, installing a `.deb` or `.rpm` update no longer hangs after you
  type your password. With Homebrew's polkit installed, Hotline ran a copy of
  `pkexec` that cannot ask for admin rights. It then fell back to `sudo`,
  and one failed try left a `sudo` waiting on a terminal nobody could see.
  Every later update queued behind it. Hotline now uses the system's own
  password prompt directly, stops waiting after ten minutes, and says why
  an install did not go through.
- A teammate's model menu shows a provider change straight away. Refreshing
  a provider's list, adding or removing a model by hand, connecting a
  provider, or changing "Models shown" used to reach a running teammate only
  after it restarted. The menu now updates without a restart, for idle
  teammates too.

## [0.17.6] - 2026-09-22

### Changed

- The bundled model list is refreshed from models.dev. xAI gains Grok 4.7.
  ChatGPT now offers what a ChatGPT sign-in serves today: GPT-6 Sol and
  GPT-6 Luna join GPT-6 Astra, and GPT-5.6 and GPT-5.4 leave the list. A
  teammate already set to one of the two that left keeps it.

## [0.17.5] - 2026-09-22

### Fixed

- A teammate whose computer cannot start answers anyway. With Docker not
  running, a teammate with its computer turned on failed to start, and the
  next message was met with "That teammate is not running". It now starts
  without the computer and is not told it has one. Its tape says why the
  computer did not start and how to bring it back: fix the cause, choose
  Stop the session, and the next message starts it again with the computer.
- A teammate that cannot be started says why in its conversation, instead
  of the reason being dropped and the next message being refused.

### Changed

- A teammate no longer waits for its computer's image to download before
  it answers. It starts straight away without the computer while the bar
  fills, and knows its computer is on the way: a new `computer_status` tool
  says how far the download has got and can wait for it. Once the image is
  down, the computer joins between turns, never in the middle of one, and
  the conversation carries on.

## [0.17.4] - 2026-09-22

### Fixed

- A GitHub Copilot sign-in from before 0.17.3 no longer needs Refresh
  before Grok and the newer OpenAI models answer. The first Copilot turn
  on such a sign-in reads the account's model list itself and records
  which endpoint each model uses. If Copilot cannot be reached, the turn
  goes ahead on the old route and the list is tried again a few minutes
  later.
- Tools given to a Copilot model on the Responses route are sent as strict
  schemas, as Copilot's Responses endpoint expects, so a Grok or gpt-5.x
  teammate's file reads and commands arrive well-formed.

## [0.17.3] - 2026-09-22

### Fixed

- GitHub Copilot's Grok and newer OpenAI models answer again. Copilot
  serves those only on its Responses endpoint and refused every request
  with "not accessible via the /chat/completions endpoint", while Rig sent
  everything but the Codex family there. Discovery now records which
  endpoints the account's list offers for each model, beside the login,
  and a model offered `/responses` alone is driven there, signed as
  Copilot expects and with the effort in the Responses shape. Sign in
  again or press Refresh under Settings → Providers once, so the list is
  read with its endpoints; a login made before this release has no
  endpoints on file and stays on the old route until then.

## [0.17.2] - 2026-09-21

### Added

- A computer image being pulled is a line on the teammate's tape that
  fills in, not a notice and then a minute of silence. The runtime names
  each layer as it starts and finishes it, and the line counts them on a
  bar, rewriting itself in place; done, it says what came down and how long
  it took, and a failed pull says so where it stood. Docker and Podman are
  counted; Apple's runtime shows the bar without a count.
- The teammate pane's Desktop fold has Check now under Updates, so a newer
  computer release can be asked for at once instead of on the desk's own
  schedule. The offer to update follows straight away when there is one.

## [0.17.1] - 2026-09-21

### Fixed

- A Claude Code teammate sees its Hotline tools and its computer again.
  Hotline's loopback server and the computer's server both listed their
  tools without the cache hints MCP 2026-07-28 requires, and Claude Code,
  which negotiates that version and validates the reply, refused the whole
  listing and retried until it gave up: `request_human`, `list_teammates`,
  `schedule` and every `computer__` tool were absent while stdio servers
  such as ketch and recoil worked. The listing now says it may not be cached
  and belongs to one teammate. The computer side ships in Computer 0.9.1,
  which the desk now pins.

## [0.17.0] - 2026-09-21

### Added

- A passkey is made only once you approve the site's request. Under an
  arming, the site's call to make a passkey waits in the teammate's
  browser; a card on the teammate's tape says which site asks, from which
  origin and for which account; Approve lets the browser make it and the
  room stores and ticks it as before, Deny ends the arming, and a request
  that goes away with its page expires the card. A paired phone is told,
  and may answer the card too. Needs Computer 0.9.0; a 0.8.x computer still
  makes the passkey under the arming without asking.
- Your own skills, without importing them. Settings → Skills lists what is
  in `~/.agents/skills`, the standard folder other agents read too, or a
  folder you point it at; a switch on a row offers that skill to teammates,
  which are then granted it in their panes like a gateway skill and read it
  fresh from your folder at every start. Nothing is copied into Hotline, and
  an entry that is not a skill says why. The gateway stays for a folder from
  anywhere else.

### Changed

- Adding a passkey moved from Settings → Secrets to the teammate's pane,
  under its computer's Browser fold, where the arming belongs; Settings →
  Secrets lists what is stored.
- A teammate's computer section is three folds: Desktop (its state, Stop,
  Remove and Update, then image, memory, processes and folders), Browser
  (the cookies brought over and the passkeys made for it) and Secrets (the
  ticks).
- New computers are created on Hotline Computer 0.9.0.

## [0.16.1] - 2026-09-21

### Added

- A teammate's pane lists what **Bring over browser cookies** brought over: each browser and profile, when, and the sites with their counts. Every site has a remove, and every browser a **Remove all**; the computer's browser drops those cookies at once, whether it is running or is started to do it, and the list follows.

### Changed

- The secrets on a teammate's computer are a plain list now, titled **Secrets**: what is stored, with a tick on what this computer may use. The paragraph above it is gone; an info icon says where secrets are added.
- Bringing over cookies leaves expired ones behind. The browser would drop them on its next look and a site would refuse them, so they are neither counted in the picker nor handed to the computer. Firefox keeps such rows until its own sweep, so a profile not opened in a while showed far more sites than it was signed in to.
- New computers are created on Hotline Computer 0.8.1 or newer, the first release that takes cookies back. An existing computer keeps the release it runs until it is updated or removed; on an older one, removing says so and points at the teammate's Update.

### Fixed

- A passkey made for a teammate was stored only if Settings → Secrets happened to be open at that moment. It never is: the passkey is added from the teammate's screen, or by the teammate, so the credential ended up in the site and the teammate's browser but in no list on the desk, and the next arming threw it out of the browser. The room now watches the arming itself, stores the passkey the moment it is made, ticks it for the teammate, and says so on the teammate's tape; Settings → Secrets, opened later, is told once. The ticks on a teammate also re-read the stored list when a tick lands from elsewhere, so a fresh passkey does not show as "not stored".
- Bringing over cookies from any Chrome profile but the first, or from Firefox, failed with "The computer could not load the cookies" and a note about the name: the computer's saved login was named after the profile's directory, which is `Profile 1` on Chrome and `k3j2x9.default-release` on Firefox, and the computer takes letters, digits and dashes only in a login's name. The name is made of those now.

## [0.16.0] - 2026-09-20

### Added

- Settings → Secrets now keeps three kinds of secret. **Store a login** takes the sites it is for, a username, a password and, when the site asks for six digits, the code seed; a teammate's computer types it into a sign-in form only on a page of those sites, by name (`NAME.username`, `NAME.password`, `NAME.code`), and refuses anywhere else. **Add a passkey for a teammate** names a site and a teammate and arms that teammate's computer for ten minutes: open its screen, sign in to the site as the teammate should be, and add a passkey in the site's security settings, or ask the teammate to; the computer's browser makes the passkey, the desk stores it the moment it is made and ticks it for that teammate, and from then on its browser signs in with it by itself. Nothing is made outside that arming, and a teammate cannot give itself one. Any of three places takes a passkey back: untick it on the teammate, remove it under Secrets, or delete it in the site's security settings. Variables are as before. Every value is still written once, never shown again, and redacted from what the computer's tools answer.
- The stored list and the ticks on a teammate say what each secret is for: a variable, a login for which sites, a passkey for which site. The teammate is told the same by name, and told how a login is typed for it.

### Changed

- New computers are created on Hotline Computer 0.8.0 or newer, the first release that types a login and makes a passkey. An existing computer keeps the release it runs until it is updated or removed; on an older one, storing a login or arming a passkey says so and points at the teammate's Update.

### Fixed

- Remote turns on again in a room moved over from Toad. That edition kept the
  listener's certificate in its own credential store, which this app cannot
  read, and the switch answered "stored by an earlier edition of the app".
  The certificate is now made afresh, as it is when there is none, and the
  phones that pinned the old one pair again; a locked keychain is still
  reported rather than replaced.

## [0.15.0] - 2026-09-20

### Added

- Settings → Secrets keeps keys and tokens in this machine's keychain, each under the name that becomes an environment variable, and a teammate's computer uses them without ever seeing one. A value is written once and never shown again, here or to a teammate. On the teammate's pane, under its computer, the stored names are one tick each, nothing ticked until you tick it; a ticked secret is in the environment of every job that computer runs, the teammate is told the names, and the computer replaces every value with `[redacted NAME]` in what its tools answer. That keeps a value out of the model's context when a command prints it; it is not a wall against a command written to get one out, and the security notes say so. A stored value that is replaced or removed reaches a running computer at once. Needs Hotline Computer 0.7.0: on an older release the teammate's tape says its secrets are not in its shell and to update the computer from its pane.
- Under a teammate's computer, **Bring over browser cookies** picks a browser on this machine, a profile, and the exact sites, and hands those cookies to the computer so its browser starts signed in to them. The browser decrypts its own jar, so nothing is reimplemented on the desk; the window only ever sees site names and counts, and the agent has no way to start any of this.

### Changed

- New computers are created on Hotline Computer 0.7.0 or newer, the first release that takes secrets and reads the desk's bearer as a header. An existing computer keeps the release it runs until it is updated or removed.

## [0.14.2] - 2026-09-19

### Fixed

- A room moved over from Toad has its teammates on the built-in agent again. 0.14.0 renamed the stored agent id at open, but the pass looked for the name before Toad's rather than Toad's own, so on a moved room it changed nothing and recorded itself as done; every teammate then stood on an agent this machine did not know. The pass now covers both earlier names, runs once more on a room the first one passed over, and rewrites the chapter headers in the transcripts as well as the roster.

## [0.14.1] - 2026-09-18

### Fixed

- A credential record written by an earlier edition is refused rather than read as though it were the secret itself. 0.14.0 treated a reference it did not recognise as plaintext to be migrated, so it stored the pointer under the new name and overwrote the file that said where the real chunks were, while the desk went on listing the provider as signed in. Such a record now says it cannot be read here and leaves itself intact; signing in again replaces it.
- The conversation band no longer carries the reason the previous chapter cannot be reopened. That is a standing fact about a chapter rather than something that just happened, and it is already on the greyed menu item; on the band it was a sentence that never went away, which after the rename is what every chapter recorded under the old agent name produced.

## [0.14.0] - 2026-09-17

### Changed

- Toad is now Hotline. The crates are `hotline-core` and `hotline-app`, the app is `Hotline`, its bundle identifier `dev.hotline.app`, its data directory `Hotline` (`~/.local/share/hotline` on Linux), its keychain service `dev.hotline.credentials` and its environment `HOTLINE_*`. The agent-facing names move with it: the built-in agent is `hotline`, the tools are `hotline_*`, the skills `hotline-room` and `hotline-computer`, the marker `.managed-by-hotline`, the shell `hotline-shell`. Computers, their volumes and the image are `hotline-computer`, `hotline-home-*`, `hotline-src-*`, `hotline-nix-glibc` and `ghcr.io/1broseidon/hotline-computer`. Nothing carries over from a Toad install: the room, the keys and a paired phone are all addressed by names that changed, so 0.14.0 starts clean. A 0.13.x room is the same layout under a different directory name, so moving it is a rename — `~/.local/share/toad` to `~/.local/share/hotline` — with the provider keys entered again, because the keychain service moved too.
- A 0.13.x install is still offered this release: the updater's old address redirects to this repository's new name. It arrives as Hotline with an empty room, because the data directory and the keychain service are the ones above. Quit and delete Toad once the room is moved; the old `toad-computer-*` containers and the `toad-home-*`, `toad-src-*` and `toad-nix-glibc` volumes are not used again and can go when nothing in them is wanted.
- The manual-pairing domain string is `hotline-manual-pair-v1` and its vectors are repinned, so a phone still speaking the Toad string cannot pair until it is updated.
- New computers are created on Hotline Computer 0.6.0 or newer: the floor moved with the name, because a desk that passes `HOTLINE_COMPUTER_TOKEN` cannot drive a computer that reads the Toad one. An existing computer keeps the release it runs until it is removed.

### Fixed

- The window's generated contract is whole again. It was written by a filtered test run in 0.13.1 and kept only the pairing types, which left every other type the window imports undeclared.

## [0.13.1] - 2026-09-17

### Added
- A paired phone can reach a teammate's computer through the desk: one
  door on the Remote listener carries the viewer's frames and input
  between the phone and the container, with the desk presenting the
  bearer it holds. The phone never learns the port or the token, and
  revoking the device drops the connection.

## [0.13.0] - 2026-09-16

### Added

- A welcome pane in place of the empty room: connect a provider or pick a harness on this machine, add the first teammate with a suggested goal, then say hello. Each step is read from what the room already knows — its credentials, the harnesses it can start, its roster — so the pane is there exactly while there is no teammate and never needs dismissing. The provider forms are the ones Settings renders.
- A teammate's first conversation opens with a few things to try, fitted to whether their folder is a project or one Toad made for them, and one sentence on chapters. A prompt fills the composer and does not send. The card is gone once anything has been said.
- Settings → Computer offers every published toad-computer release from the desk's floor up as the room's image, Newest by default with its version on the line, and a Check now button that asks the releases list at once instead of on the six-hour clock. Custom image stays for other registries.
- The new-teammate form asks the access choices most people decide at the start: Whole machine, Background work and, where a container runtime is ready, Computer, in the same words as the teammate's pane. They can always be changed later on the pane, which keeps the MCP and skill grants.

### Fixed

- A fresh Toad Agent teammate runs at high effort when its model offers levels, and the strip says so before the first session instead of showing an empty picker. An effort you chose always wins; a switch to a model that does not list it falls back to that model's high.
- A Linux desk launched from the desktop session now recovers the login shell's PATH, as the Mac one did, so a tool source or harness named by a bare command (`ketch mcp serve`, anything from Linuxbrew or a language's own bin) starts instead of failing with "could not be started". The Tools list also says when a stdio source's arguments are stored securely rather than showing the bare command as if the rest had been dropped.

### Changed

- Apple's container runtime is listed under Settings → Computer only in a macOS build. A Linux or Windows desk no longer shows it as unsupported.
- A teammate's own skills are listed on its pane one per row, with the description it gave each.
- Claude Code and Codex teammates start on current adapter packages. The pinned ones were a month old and refused the newer models those accounts now default to.

## [0.12.1] - 2026-09-16

### Added

- A teammate's computer hands over the guide of the release it is actually running, and Toad writes it into the workspace as the `toad-computer` skill. The catalog lists it as the computer's, with that release, so what the agent reads is never a bundled copy that could drift from the container it drives.
- A computer running an older release than the newest says so on the teammate's pane, with an Update button and a note on what recreating the container keeps and what it does not.

### Changed

- A new computer is created on the newest published toad-computer release rather than the one this desk was built against, which is now the floor and the offline fallback. Toad checks for releases when the room opens and every six hours after. A pinned image, the teammate's or the room's, is used as written and never offered an update.
- Teammates work quietly. What an agent says between its tool calls is shown as thinking, not as chat, so an exchange is an acknowledgement, the work, and the result: two or three messages unless the answer genuinely needs more. The house style asks for the same.

## [0.12.0] - 2026-09-15

### Added
- Skills. A skill is a procedure a teammate reads when the task calls for
  it, in the Agent Skills format: a folder holding `SKILL.md` with a name
  and a description, under `.agents/skills/` in the teammate's working
  directory. Settings → Skills is the gateway: add a skill by picking its
  folder, open one to read what it is for, remove it at the foot; a folder
  that is not a skill stays in the list with the reason. Each teammate is
  granted none, selected, or all of the gateway's skills from its pane,
  the way MCP servers are, and the grant is copied into its workspace at
  every start so a Toad Agent and an ACP teammate read the same files.
  Skills the teammate writes for itself are listed under the grant.
- The first built-in skill, `toad-room`, is in every workspace: when to
  close a chapter and what to write in its note, how to shape a schedule,
  when to ask a colleague or the person, and the habit of saving a task it
  will be asked for again as a skill. The teammate's preamble names its
  skills and where each is; the body is read when the task calls for it.
- A teammate's computer keeps its home on a named volume,
  `toad-home-<persona id>`, so the environments it prepared, its jobs and
  their output, its shell history and its browser profile survive the
  container the hibernate cycle removes.

### Changed
- New computers run Computer 0.5.0: a desktop bar with menus, an observer
  that names each job, a terminal for the person, a viewer that shows the
  teammate's pointer and pastes from the person's own computer, and
  generic Nix environments prepared from package names or a flake.
- A computer's clock shows the host's time zone.

## [0.11.1] - 2026-09-14

### Changed
- A desk introduces itself to a phone by the machine's name instead of
  "Toad desktop", so two desks on one phone can be told apart.

## [0.11.0] - 2026-09-14

### Added
- On macOS, a teammate on workspace reach now has a confined shell too.
  The shell runs under a default-deny Seatbelt policy with a private home,
  scratch and caches, no host environment, and the installed toolchains
  read-only; it is only offered once a probe has shown the policy is
  really enforced. Network stays on, as on Linux.
- A failed turn shows a short card saying what went wrong, with the
  provider's own details a click away instead of a wall of JSON.
- `docs/security.md` is the standing method for any change to what a
  teammate can reach, and the index of the tests that prove each boundary.

### Changed
- A model request that fails for a passing reason (a dropped connection,
  throttling, a provider outage) is retried with backoff, and Stop still
  works while it waits. What the turn had already done is kept: completed
  tool calls and their results stay, and a message you sent while it was
  failing is not lost. A request the provider refuses, or a switch of
  model or provider mid-conversation, starts a fresh continuation from
  the facts instead of replaying history the new model cannot read.
- A chapter closes before the model's context limit, including between
  tool rounds, so a long turn no longer dies on context length.
- A teammate on an external harness whose child died or forgot its
  session gets a fresh one on your next message, after the old child is
  shut down, with a fresh briefing.
- Photos attached to a message are checked and resized off the runtime
  thread to at most 2000 px and 1 MiB each, within one budget for the
  whole request. A photo that cannot be read, including HEIC, goes to the
  model as a path with a note saying why.

### Fixed
- On Linux, a Rust toolchain installed through rustup works in the
  confined shell again: its metadata is written to the private home
  instead of the read-only host installation.
- A background runner that vanishes is reported as an unknown outcome,
  not as still running, and its result is written down once.

## [0.10.2] - 2026-09-14

### Changed
- A message appears the moment you send it. The core writes the line only
  once a session is up, and starting one is a second or two in which the
  composer has already emptied and nothing has appeared. The window draws
  the line itself until the core's own replaces it.

### Fixed
- A refused message no longer disappears. Its words and files go back to
  the composer, the reply it answered is restored, and the band says why.

## [0.10.1] - 2026-09-14

### Fixed
- A phone can choose a model and effort for a teammate whose session is
  resting. A resting session reports neither, so the phone now reads what
  this desk can reach the way the window does.

## [0.10.0] - 2026-09-14

### Added
- A phone can answer what a teammate is waiting on. Both kinds of card —
  a permission request and a `request_human` — are answered from the
  phone, with the options the desk worded and a place to type whatever
  goes back to the teammate. Which model answers and how hard it thinks
  can be set from the phone too, and the choice is kept on the teammate's
  record as it is at the desk.
- The agent can react to your last message with one emoji instead of
  replying, when a reaction says everything a reply would.

### Unchanged on purpose
- What a teammate is allowed to do is still decided at the desk: how far
  it reaches, which tools and servers it has, whether it keeps a
  computer, and a harness mode, which for some harnesses is that standing
  posture under another name.

### Fixed
- A reply that is only a reaction no longer ends with "Turn failed: The
  model stream ended without a complete response." The model's empty
  completion after a tool round is the turn finishing. When that round's
  step failed and the agent said nothing, one quiet line says so.

## [0.9.0] - 2026-09-12

### Added
- Notifications on the phone: the phone registers where to notify it when
  it connects, and the desk sends a glance when a reply lands or a card
  needs you, through Expo's push service. A tap opens that conversation.
  The phone stays quiet for the conversation it is already showing.
- Bubbles land to a beat, on the desk and the phone: a reply being written
  shows each bubble once it is whole, one per reading beat, and the mark
  above the composer stays up until the last has landed. What was written
  before you were looking lands at once.
- Your messages carry a receipt on the desk and the phone: one tick once
  a message is on the tape, two once the agent has produced anything with
  it in context. A message queued behind a turn, or cancelled, stays at
  one tick. Steering a running turn earns the second tick the moment the
  agent picks it up.
- The agent can react to your last message with one emoji, in place of a
  reply, when a reaction says everything a reply would.
- The rule that cuts a reply into bubbles, and the beat they land to, live
  in one file the phone copies with its contract.

### Removed
- The "Your update is now in the agent's context" notice after a steer;
  the second tick says it.

## [0.8.1] - 2026-09-12

### Fixed
- A Windows desk can update again. Checking for updates refused every
  release with "This release does not include a matching update package"
  because the desk verified the Windows package against the Mac package
  name; each installer now verifies the name its own release ships.

## [0.8.0] - 2026-09-12

### Added
- Remote access for the mobile app: Settings → Remote runs an opt-in TLS
  listener, separate from the desk's loopback door, and a two-minute QR
  invitation pairs a phone. The phone reads the roster and a bounded recent
  window of a conversation, sends messages and attachments, replies to a
  message with a quote, and cancels a response.
- Manual pairing for a phone that cannot scan: the desktop's address and a
  six-digit code, used as the password of a PAKE whose confirmation is bound
  to the certificate the phone actually connected to. A fresh install
  listens on port 8788.
- A phone sees a teammate's computer: frames arrive as small JPEGs, and the
  phone can ask the computer's status and stop it. Removing a computer stays
  a desktop action.
- Attached images reach the model as pixels beside the file path, on every
  provider; large photos are shrunk to a 2000-pixel JPEG first.

### Changed
- The built-in Toad Agent's stored backend id is `toad`; it was `pi`.
  Existing data directories are rewritten once when the desk opens, and
  imports from the previous Toad still translate.

### Fixed
- A reply item whose id the provider refuses on replay no longer breaks
  every later request of a session.

## [0.7.0] - 2026-09-10

### Added
- Mid-turn steering for Toad Agent: send corrections, change direction or ask
  a question while work is running in the same conversation. The conversation
  shows when the agent receives the update. Steering works through Toad's Rig
  loop across providers.
- Managed shell jobs that keep the conversation responsive during long
  commands. The agent can inspect progress, wait for results or cancel work
  when the operator changes direction. Stop also terminates owned shell
  processes and their descendants.

### Fixed
- macOS launches recover the user's shell PATH so ACP harnesses and Docker
  helpers can be found when Toad opens from Finder or the Dock.

## [0.6.0] - 2026-09-09

### Added
- Ollama local and cloud connections, OpenRouter sign-in, Z.ai API keys and
  coding-plan connections, and Grok subscription sign-in. Model requests
  continue to use Rig's provider clients.
- Named OpenAI-compatible connections with a custom URL, optional key,
  Responses or Chat Completions, model discovery and manual model IDs.
- Provider model refresh and manual additions. Provider discovery supplies
  available models; the bundled models.dev catalogue supplies metadata.
  Refresh preserves manual entries and the user's model selections.
- An updater in Settings that checks GitHub every six hours, shows release
  notes, and installs a signed package for the current OS and architecture.
  Installation waits for an idle room and preserves local data.
- A Windows x86_64 installer and updater support. Windows publisher signing
  is deferred, so Windows may still show an installation reputation warning.

### Security
- Toad-owned API keys, OpenRouter and Grok sign-ins, and MCP credentials use
  macOS Keychain, Windows Credential Manager or Linux Secret Service. Existing
  credentials migrate with verified writes and no plaintext fallback on failure.
  ChatGPT and Copilot OAuth tokens remain in permission-restricted files
  managed by Rig.
- MCP command arguments and environment values move out of saved room settings
  into native credential storage. Settings responses hide unmigrated values;
  successful migration removes their superseded room history. Legacy HTTP
  URLs with credentials, queries or fragments must be re-entered with secrets
  in the authentication fields.
- Windows vault files receive private ACLs, and shell, ACP and MCP processes
  run in owned jobs so stopping a session also terminates their descendants.

To upgrade from 0.5.0, download and install this release manually; the in-app
updater is new in 0.6.0. Linux credential storage needs an unlocked Secret
Service session. Credential references do not transfer secrets to another
machine: reconnect providers and tool sources after moving the data directory.

### Changed
- The window's top strip is the same on every platform: the mark, the
  title, the open teammate's model and effort, and the search. The rail's
  Team band goes, New Teammate joins Settings at the rail's foot, and the
  mode picker leaves the conversation's band for the inspector, which
  already had it.
- On a Mac the chord key is Cmd, not Ctrl: Cmd+, opens Settings, Cmd+N a
  new teammate, Cmd+F the search, Cmd+1–9 a seat. Help and the menu bar
  say so.
- The Mac menu bar has what every Mac app has: Hide, Hide Others, Show All
  and Services under Toad; New Teammate and Close under File; Minimize,
  Zoom and Bring All to Front under Window; a search field under Help.
- The traffic lights sit on the top strip's centre line, and their gutter
  goes in fullscreen, where they do.
- The dock badge counts the rail's unread teammates, and a teammate that
  blocks while the window is not in focus bounces the dock once.
- The window is shown once the page has loaded, so a dark theme no longer
  opens on a white frame.
- A click into an inactive Toad window lands on what it hit.
- The Mac bundle asks for macOS 13, which the window's CSS needs.
- Mac toasts come from the notification center Apple keeps, not the one it
  retired: they thread by teammate, and a click raises the window and opens
  that teammate. A `make dev` run, being no bundle, posts none.
- Settings say less. A runtime that cannot host a computer is "Not
  installed" or "Not running", with what it said and what to do behind an
  info key; a refusal anywhere is one sentence with its details folded
  away; the hints that repeated their titles are gone, and the section list
  is titles alone. The image field shows the pinned image it stands for.

### Fixed
- Apple container reads as ready when it is: the probe asks it `ls`, since
  its CLI has no `version` and called the missing one a missing plugin.
- The strip's model, effort and search stay at the right edge of a narrow
  window instead of sliding into the title's empty column.
- An agent that closes its pipe at the handshake is refused with what it
  said on stderr, not only "transport closed".

## [0.5.0] - 2026-09-08

The first release of the Rust desk, replacing the Electrobun edition on
this repository. The previous Toad shipped up to desktop-v0.4.1 and is
archived privately; the version line continues from it, so an installed
desk always sees the Rust one as newer.

### Added
- A room: a named roster of teammates, each with its own project directory,
  conversation, and tape, kept in a local data directory the desk owns.
- The built-in agent on a model key the person holds, and any harness
  over the Agent Client Protocol (Claude Code, cursor-agent, opencode) in
  its own lane.
- MCP servers from settings, granted per teammate; OAuth and pasted tokens
  live in the vault and ride one proxy.
- Workspace tools that obey a teammate's reach; revoked capabilities stay
  revoked.
- A computer per teammate: the toad.computer image, with the viewer served
  on the machine's one port and memory, process, and mount limits of the
  teammate's own.
- Chapters, a search index over every tape, permission and human-action
  cards, and teammate-to-teammate requests behind the person's consent.
- The Tauri 2 shell: tray, notifications, window state, and a signed and
  notarized macOS build from GitHub Actions.
