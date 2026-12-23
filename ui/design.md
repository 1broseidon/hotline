# Design — the Hotline window

A locked design system for the window in `ui/`. Every screen reads this
file before it is drawn; a screen that drifts from it is a bug, and the
cure is to amend this file, never to override it locally. The values it
names live in `src/tokens.css`, with the reasons beside them. The
architecture record for the tree is `docs/design.md`; this file is only
how the window looks and moves.

## Genre

Modern-minimal instrument. A desk you sit at all day, not a page you
visit. Nothing decorates; everything on screen is a thing you can read or
press.

## Macrostructure

One family, **Workbench**, for every screen:

- The window's top strip, on every platform, is the well itself: 32px,
  the key that shows and hides the rail in the left corner, the mark
  alone in the centre, and the search at the right. It is the window's,
  not a teammate's: who is open, and their model and effort, are in the
  pane's band, and only the task bar, which has no band, names them. On
  Linux and Windows the shell draws no frame, and minimize, maximize and
  close sit flush to the right corner beyond them as marks on the chrome,
  not keys. A hairline a
  shade lighter and bluer than the well outlines the whole window there,
  so it has an edge against a dark desktop. On Linux the window is
  see-through and the page rounds its own corners to the pane radius, so
  the window is one more pane on the desk; maximised, it is square. No
  frame means no frame's resize cursors either, so the page wears them
  along the band at its edge where a press resizes the window. macOS
  keeps its traffic lights in the left corner, on the strip's centre
  line, and the strip leaves room for them.
- The **mark** is one shape in one colour, `ui/src/ui/HotlineMark.tsx`:
  the toad with a telephone receiver resting across its eyes, where a
  desk phone's handset sits in the cradle, cut from them by a gap. At
  24px and under, and on the mark that moves, it draws the brow: a slim,
  straight handset whose wider cut survives as a pixel
  (`ui/src/ui/receiver.ts` holds both). The handset is what the mark
  does, at work; the logo is at rest. So the toad alone is the logo and
  the app icon: the titlebar, the tray, the welcome, About, and the app
  tile, the toad in the accent on a dark rounded square
  (`assets/hotline-tile.svg`). In chrome it is ink-3, the colour of a
  reading, never the accent: the accent is for what is happening, and the
  mark is furniture. On a call the desk is that toad with a mouth, cut
  through like the pupils (`ui/src/components/CallToad.tsx`, the phone's
  call toad): the reply's own playing audio opens it and lifts the toad,
  thinking looks up and bobs, hold droops the eyes, and it blinks. A
  teammate on a call is their face instead. Round either, as on the
  phone (`ui/src/components/CallStage.tsx`): the disc swells with your
  voice, never the toad; bars in the accent follow the reply's audio;
  and an arc in the accent runs round while the teammate works off the
  call. Reduced motion holds it all still, the mouth half open and the
  bars short while the desk speaks.
- The **well** is the window's ground. The rail stands directly in it.
- A **pane** is a rounded canvas set 8px into the well with one hairline
  at its edge and a 1px light along its top: the conversation, the
  conversation's menu, settings, a thread. Panes sit 8px apart. A pane never has a
  border-line under its band; what scrolls fades out beneath the band and
  above the composer.
- The **composer** floats over the conversation on the one shadow in the
  window, and it is a pill: one 40px row that grows a line at a time,
  the way a message to a person is typed, with attach at the left end and
  send at the right. Send arrives with the first character and is the
  stop key while the teammate works; nothing in the pill waits greyed
  out, and there is no hint line under it. Focus is the caret: the pill
  brightens its edge, never rings. It is always open: a teammate is
  always there, and whether a session is up behind them is plumbing the
  window never reports. There is no start key and no "not running"; a
  message to a resting teammate starts the session on its way. While
  they work the mark sits in the composer's bottom row — not in a bubble,
  because it is not a message — moving by what the teammate says it is on
  (thinking, reading, searching, making, talking), with the teammate's own
  few words beside it and nothing of the desk's: no "Working", no step
  count. With nothing said the mark moves alone. Waiting on you, the reply
  on its way and the hang-up stay the desk's own. It wakes up
  from behind the composer when the work starts, and when the turn is over
  it settles on the cradle and sinks back behind it to sleep. Nothing
  streams. A reply lands whole, the way a text does; while it is on its
  way the receiver lifts off into a wave running above the toad, which
  stays and watches it — on the line — and when it lands the line reels
  back into the handset, which hangs up and winks before the mark goes. A
  press on the mark opens the turn's path as a page of the conversation's
  menu. The band floats over the conversation in the phone's shape, the
  same on every platform (owner, 2026-11-29): a pill centred over the
  column with the teammate's face and name, and under the name only what
  must not be missed (the wire not up, a teammate starting or failed),
  and at its right the round-ended key that opens the conversation's menu,
  where the model, the computer, the plan and everything else about a
  teammate — its mode included — live. The pill opens the menu too. In a
  thread the pill is the thread's title over its kind and standing, a
  round back key stands at the left, and the pill opens the teammate's
  Settings page. Both are the raised surface, opaque, with a hairline and
  the light along the top; the conversation runs under them to the
  window's top, solid under the window's own controls and thinning across
  the keys' row.
- What a teammate has running is counted on the band's **menu key** ("3 ≡",
  with an amber mark while a thread waits on the person), and the menu
  lists each thread going now, its helpers (a subagent is a **helper**
  wherever the person reads it) and the commands it left running among
  them, and opens each in the conversation's place. The composer has no
  chip of its own for them. A helper and a command have no
  row in the conversation, running or finished: while they run they are
  in the count, and once the turn is over they are in its path. A turn
  whose reply is said and that is open only for its helpers reads as done
  everywhere but the
  mark: no Interrupt, Escape interrupts nothing, the band and the rail do
  not beat, a line sent goes into the open turn, and the reply is in the
  conversation. The mark stays in the composer at rest, on the cradle,
  with the words the teammate last said it is on beside it, or alone when
  it said none, and goes to sleep only when the turn ends.
- Menus and the search panel are pop-plane surfaces that borrow the
  composer's shadow while they are open, and nothing else.

In a wide window the rail is yours to size: its edge is the gutter
beside it, dragged between 180 and 420px. Dragged past its narrowest it
does not squeeze its rows; it drops to faces, 52px, each name and line
waiting on a hover card on the menus' surface; dragged past the faces
it closes. The key in the left corner of the titlebar and Ctrl/⌘+B close
and open it; closed, its edge stays in the window's left gutter so it
can be pulled back out, and it returns at the width it had. Settings' sections stand in the same
place at the same width.

Archived teammates fold away at the rail's foot: one row, "Archived · N",
its chevron in the faces' gutter and its word on the names' edge, in the
third ink, there only while a teammate is archived and closed until pressed.
It is the Space's, as the team over it is: every desk's archived teammates in
one list, the last archived first, a row saying its computer where a
teammate's row would. Open, each is a row with its face dimmed, its name and
"Archived 3 weeks ago", and no unread mark, vital or shortcut. A press opens its conversation
to read, with one bar in the message box's shape and place: what was kept,
and Restore, the pane's one filled key. Nothing else in the window names an
archived teammate. In the faces-only rail the fold is the archive mark and
each name waits on the hover card.

Closed, the fold is a row of its own under the list: teammates scroll above
it and it covers none, however many there are. Open, it is the list's last
part, so teammates and archived rows are one list with one scroller and the
fold's row scrolls with them; opened by a press, it comes to the middle of
the rail. The settings and search pill stays where it is in both. An
archived row's menu is Restore, a separator, Delete…: Restore puts it back
without opening it, and Delete… asks as removing a teammate asks.

In an archived conversation a card that was still waiting has no key, no
note and no amber: it is the settled card's one line, saying "Not answered".

A window narrower than 720px keeps the pane and shows the rail as faces
only beside it, opened and closed from the same titlebar key; it is
never dragged there, and there is no view of the rail alone and no back
key. Settings' sections stand at the rail's narrowest beside their pane.
Under 900px the conversation's menu lies over the conversation at its own
width, against the window's right edge, with its key in its corner to close
it, rather than beside it; there a pick puts it away so what was picked is
seen, and its being open is not remembered.

Providers and Tools are one shape, because they do one job: a list of
things the room has. An add row heads the list in accent — the one accent
in a pane, because adding is what an empty list is for — and opens the
form in place, or for Providers the rows of what is not yet connected,
in place too: nothing on these pages pops over them. Each
row is the thing's name over one detail line (a key or a login, a command
or a URL) and opens the thing's own page, with its fields and the way out
(Remove, Sign out) at the foot. Nothing is edited on the row.

Settings' rail asks one question of every page: is it about the Space, or
about this desk? The first group goes by the Space's own name and holds
Space and General; the desk box holds Agents, Providers, Voice, Tools,
Computers, Skills, Secrets and Inbound, for whichever desk it has chosen;
this computer's own are Appearance, Updates, Backup and About. A thing has
one place: every desk and phone is on Space, a phone once however it got
there; who is paired with this desk is there too, and how they reach it is
Connection, under it.
Agents is the desk's agents, one row each, with the one thing each needs
next at its right (Sign in, Update, Set up, or nothing), in the order the
agent strip has them; then what a new teammate starts with. Updates is
only this app's.
"Computer" means only a teammate's isolated computer; a teammate working
in a folder on this Mac is Project folders, under Tools. No page or label
says Room or Remote.

The computer is two places. Settings › Computers is about machines and
names no teammate: this desk's own part first, one switch ("Run
teammates' computers here") over the
runtimes this machine could have as radio rows, the missing ones greyed
with the sentence that names what is missing, and the image the desk
wakes by default; then "In {Space}", each other desk as a row that is
read, not set, its state a quiet value at the right ("Runs computers · 1
running", "Not offered", "Offline"). The one control in that list is the
same switch for a server this window owns, which has no window of its
own. The teammate's pane is that teammate's word: the switch,
"Runs on" when another desk in the Space could run its computer (a
picker of Automatic, then the desks by name, its own first; a desk that
cannot be chosen now is listed greyed with its reason only when it keeps
this computer's files), one quiet line under it saying where the
computer is now, its own image, and one status row that reads the container every few
seconds while the pane is open — Open desktop and Stop while it runs,
Remove once it has stopped. Choosing a different desk by hand asks first
in the system's own dialog, like every destructive question here. A
capture on the tape is a thumbnail card that grows when pressed; it is evidence beside the words, not a message.

Settings, New teammate, Keyboard shortcuts and About are panes in the
conversation's place. Settings also takes the rail: its sections stand
where the team stood, one row each, and the band carries the way back
where the team's plus was — it is a place you go, and the room steps
aside until you return.

The **right-hand pane** is the conversation's menu (owner's answers,
2026-11-29; the phone's menu): a flush, full-height pane in the teammate's
light, opened and closed by the count key. On a wide window it stays open
beside the conversation until it is closed, and the window remembers. Its
head is the teammate; under THREADS the conversation, with its chapter's
title, and the threads going now hang from it as a quiet tree, a line and a
dot each and no icon: one working, one waiting on the person in amber, a job
mid-run, the thread on screen, then the commands left running; parked and
ended ones are behind All threads. Under a hairline: Computer, while the
teammate has one; Model, which says once what runs the teammate; Settings;
and the plan's bar at the foot. A row opens a page in the menu's place, at
its width, with a screen's header and Back: Model (the model and its effort,
a slider, together; More models and Change agent are levels of the page),
Settings (the teammate's own page, below, with its Inbox, New chapter and
Remove), a turn's path, the inbox, and All threads. A thread picked
anywhere — the tree, its line in the conversation, a link, All threads, a
helper's line in a path — takes the conversation's place in one press, with
Back to the conversation; the conversation comes back the same way, from
Back, the menu's Conversation row or Escape. While the menu is open a
thread's verbs (Loop in…, End thread, Stop) stand under its tree; closed,
they stay in the thread's band.

**All threads** lists the open teammate's threads: a work thread (a side
thread or a handoff), a conversation with
another teammate, a helper's run, a command, a call, a job, and the notes
(asides) the teammate was left (docs/design/threads-list.html, idea A). Its
header is Back and All threads; under it a search field (Search
threads and notes) reads every row, the folded ones too, by its title, its
line, what was said in it or came of it, and a note's words; Escape in it
clears it. Under the search, chips narrow the list:
Active, All, Needs you, Live, Threads (work threads, handoffs and commands),
Helpers, Jobs, Calls, Conversations and Notes, the chip pressed on the pressed
plane, Needs you in amber while something waits, and only Needs you and Live
counted. A kind's chip shows all of that kind, live and ended, with an All ·
Live · Ended switch under the chips. The chip last pressed is kept for each
teammate, across the pane closing and the app restarting. The rows stand in groups, each heading in the instrument
face on a hairline with its count at the rule's end: Needs you, Live, Recent (the last 24 hours) and Earlier, and only Needs you and Live are
counted. The list opens on Active, where what is older than a day, what is
routine (a finished command, a job run that posted nothing) and a note already
read fold into one row, "Earlier and routine · N", that opens in place. Every row is one shape: the kind's mark in the gutter in the instrument face
(≡ work thread, ⇄ handoff, ◆ helper, $ command, ◎ conversation with a teammate, ☏ call, ↻ job, ✎
note; accent while it runs, amber while it waits on the person), the title
on the text edge over one line (its state, its latest step, or what came of it), and the time on the right edge,
the clock today and the day or date before, with the beat beside it while it
runs. A live row's line is its latest step in the instrument face. A handoff's
line opens with "from Mack". A note's row is its words, two lines at most,
over "from" who and which thread, and opens that thread; the thread's own row
carries a ✎ count of the notes it left. A row in Needs you takes the waiting
card's question for its line and the card's own answers as keys under it (Yes
and No, Done and Decline, an option of a permission, Approve and Deny), at one
weight with no primary, answering exactly as the card in the thread does and
waiting with it; a card whose answer is more than a key, a sign-in, a
credential or a handoff's written answer, has Open there instead. Nothing is folded away by kind. A row, or Open on a thread's line in the
conversation (a work thread's, a pair's, a call's or a job's: a helper and a
command have none), or a helper's line in a turn's path, opens the thread in
the conversation's place under a band of its own with Back to the
conversation. Every kind is drawn on the pane's one skeleton (below), and only what it holds and what can be done in it differs: a work thread has the composer,
Archive in the band and Continue in its place once closed, and a parked one says
it is parked and that saying something wakes it; a pair reads whole from the one press that opened it: an ask and its answer each a line in a quiet well under the speaker's name, their small face in the gutter, a handoff as its request with a small Handoff chip by the name, the work thread's steps and words as they happen under it, and its result as that teammate's line with the same chip, with one plain line only if it failed or was stopped, and an aside between the two as a line with an Aside chip; a pair, a run and a call are
read-only, with no composer. Like the rail, the menu's edge is the gutter
beside it, dragged between 300 and 560px, remembered, put back to 300px by a
double-click, and stepped by the arrows. It does not show in Settings. When the
conversation would be left under 396px beside it, or the window is under
900px, it lies over the conversation instead of squeezing it. Escape steps a
page back to the menu, then puts the menu away, then brings the conversation
back in a thread's place. The work card keeps only the current turn's
steps, read-only, and stays a floating card that moves left of the pane.

**The right-hand pane's skeleton** (`components/thread/Spine.tsx`,
`pane-spine.css`). Every page of the pane, a thread of any kind, a turn's
path, the Threads list, the inbox and an item, is drawn from the same parts,
so the eye learns it once:

- **Two columns.** The pane's column is set in 16px; in it a 20px gutter
  holds the marks, and every heading, row, paragraph and field starts on
  one text edge, 36px from the pane's side. Times and counts stand on one
  right edge, 16px from the other side, in the mono with tabular figures. A
  row's hover reaches 8px past both edges. Marks are 7px; spacing is on the
  4px grid.
- **The band** says the kind's word alone, no icon or dot: Helper, Job,
  Call, Command, Conversation (one two teammates had before the inbox, its
  title the other teammate's name), Handoff, Work thread, Inbox, Threads,
  and a turn's state (Working, Done) over its path. Its word starts on the
  text edge; a back arrow, when the page has one, sits in the gutter.
- **The head:** the title, where the page has one (a path's is what the
  person asked, two lines at most; a quiet turn nobody asked for has
  none), then one state line in the instrument face: the state in a word or
  two, a detail after it, and a time at the right edge (when it moved, or
  how long it ran), with no dot. Waiting on the person the word is amber.
  Spacing, not a hairline, closes the head.
- **Facts are rows**, three at most: a mono label in the annotating ink
  (4.5:1 on the pane in both themes) in an 88px column, its value on one
  line. A helper has Sent by, Model, Started; a command In, Started; a call
  With, From, Started; a job Schedule (with what it posts after it, "every
  30 min · posts each run" or "posts only what is worth posting", the one
  value that takes a second line rather than lose its end), Next run, Last
  posted, and while its last run waits on a colleague's reply its state line
  says so ("Waiting on Huck") and Next run is None, and a run with a card
  waiting on the person says "needs you" and stands open on the card; a work thread
  With, Started; a handoff From, To, Answers. The rest is said by the title
  and the state line. An inbox item has none: who and what ("Goldie to Huck
  · wants work done") stands at the end of its Message heading's rule, or
  under the state line when it has no words.
- **Sections** are headed in the instrument face, sentence case, never
  upper case, on a hairline that runs to the right edge with the count at
  its end, 28px above and 8px below.
- **The spine.** Things in order (a path's steps, an item's receipts, a
  job's runs) hang on a thin line down the gutter with a mark each: filled
  for done (dim on a path, whose words carry it), a ring for waiting, mint
  for live now, a cross for failed, a dotted ring for expired. Mint is the
  newest live line only.
- **One status mark** per page, in the gutter beside the heading of the
  section that holds its live work (Steps, Activity, Runs, Output,
  Transcript, Lines, Conversation): mint and breathing while it works, an
  amber ring while it is blocked on the person, a dim dot once stopped or
  ended, a red cross when it failed.
- **Words someone wrote** (an item's message and its replies, a helper's
  task, a handoff's request, a result) read at the conversation's reading
  size with a 2px rule down the gutter, real bullets with a hanging indent,
  six lines at most with Show all and Show less opening them in place. A
  pair's lines each sit in a quiet well, clamped the same way. A call's
  transcript is plain lines, the speaker's name over what was said, whole.
  A work thread's conversation keeps its bubbles and cards, set on the text
  edge, each time on that edge over what it dates.
- **Lists.** Threads has its search field straight under the band and no
  state line; the inbox keeps its count line above its tabs. A row that
  belongs to the row above it (a send's teammate, a picked-up item's
  "Work thread") is one line on the text edge with no mark of its own,
  tucked under its row; the row above wears the mark, in the accent while
  the thread under it runs. A row that opens nothing (an item a newer
  Hotline saved) keeps the row's shape with a plain dot in the gutter and
  lets its line wrap.
- **A link at a rule's end.** Where the words under a heading came from
  somewhere the page can open (a work thread's Message, the item it was
  picked up from), "Open ›" stands at the end of that heading's rule, after
  who wrote them, in the rule's own face.
- **A long path** shows its latest eight lines and one "N earlier steps"
  row, a dotted ring in the gutter, that opens in place.
- **The foot:** a helper and a command keep their one action, Stop, at the
  foot beside a line of fact, under a hairline.

## Theme

Dark is the designed mode; light re-values the same names. The surfaces
and inks sit in one hue lane, the theme, picked on each computer in
Settings › Appearance from four curated ones, each with a dark and a light
palette: Slate, the designed default, cool slate at 250 with a trace of
chroma, so green reads as a signal on the material rather than a part of
it; Sand, warm paper and warm charcoal at 75 to 90; Midnight, deep navy at
265; and Plum, at 335. A theme changes hue and chroma only, on Slate's
lightness ladder (Midnight's dark planes stand one step deeper), so every
contrast below holds in all four (`tests/palette-contrast.test.ts`). The
accent, amber, red, code's colours, faces, bubbles and the teammate's
light are the mode's, whatever the theme. Mode is System, Light or Dark.

Depth is lightness, five steps: well 12 · canvas 16 · raised 20 · pop 24 ·
pressed 28. A raised or pop surface carries the top-light. Shadows are not
structure: the composer rests on one, an open menu borrows it, nothing
else casts one.

Ink is four voices: ink says it, ink-2 explains, ink-3 annotates, ink-4 is
furniture. Fills and lines are alpha so one rule reads right on every
plane. A hairline is one device pixel and is a plane's edge, never a
divider between things already on different planes.

The accent is wet leaf, `oklch(76% 0.17 142)`, on a budget under 5% of any
screen, meaning exactly: an agent at work, the send key, the primary
action, the card waiting on you. It is never a background or a decoration.
Your own words are mint (`--said-me`), the phone's colour for them, not the accent. Warn and danger exist
and are text or a soft wash, never a fill. Faces are seven hues at one
lightness and one chroma, kept below the accent's so the working beat is
the loudest colour in the rail; red is absent.

A conversation stands in **the teammate's light**: a faint light of that
teammate's own colour falling from the top centre of the pane, so the room
reads as this teammate's and the desk and the phone are one app. It is the
bubble's hue at `oklch(62% 0.11 <hue>)` (`--glow-<name>`), gold for a gold
face, and none for a teammate set to the grey bubble. It is fainter than
the phone's: 14% at the top centre, 6% part way, gone by 220px down and by
the pane's side edges, so the small grey times hold 4.5:1 anywhere in it.
It lies over the transcript and its scroll fade and under the band's keys
and words. Dark mode only: light draws none. It is the one tint a surface
takes; every other surface stays grey.

## Typography

- Body and display: IBM Plex Sans 400 / 500 / 600, always roman.
- Instrument: IBM Plex Mono 400 / 500, at 11px with +0.04em, for anything
  measured or typed: a time, a path, a tool's name, a count, a state, a
  card's kind. Sentence case; nothing is shouted in caps.
- Six sizes with fixed leading: 11/14 · 12/16 · 13/18 · 14/22 (speech) ·
  15/20 · 20/26. Tabular figures everywhere.
- Emphasis is weight or the accent, never italic in a heading.

## Spacing and shape

A 4px grid, expressed as Tailwind's spacing. Radii are concentric from the
OS window inward: pane 10 · card 8 · control 6 · chip 4; a circle for a
face or a mark; the one bubble is 12 because it is a shape, not a
container. Nothing is rounder than what holds it, except a group in a pane
column (a settings list, a fold of choices, a wizard card): it is a surface
of its own set well in from the pane's edge, and gets 14.

Controls are 26px high; a field is 28px and is sunk into its surface (the
well's colour, a hairline round it), while a key is raised (the pop plane,
the top-light). You press a key and type into a well.

Drawn so a 1x screen agrees with a 2x one (owner, 2026-12-11; guarded by
`tests/ring-borders.test.ts`):

- A ring is a border, never an inset shadow: its width comes back out of
  the padding, a state changes only its colour, and no ring is a fraction
  of a pixel at 1x.
- A centred column stands on a whole pixel:
  `margin-left: round(down, calc((100% - min(100%, <max>)) / 2), 1px)`.
- Controls in a row share a height, so their rings share a top and a bottom.

## Motion

One curve, `cubic-bezier(0.16, 1, 0.3, 1)`, three durations: 90ms answers
a press, 130ms opens something small, 220ms moves something across a pane.
No overshoot, no hover scale, no transition-all. A working teammate's dot
breathes at 1800ms, and the mark above the composer moves only because of
something, and each kind of work differs from every other on at least two
of the receiver, the eyes and the body: thinking holds the receiver at
the ear and looks up, a read parks it low and squints down the page, a
search snaps the head about with the receiver swinging against it, an
edit tucks it at the shoulder and takes each keystroke, a command hops,
talking lifts the brow into a headset with a mic and speaks in bursts,
then listens with its head cocked and nods, and a permission request puts
it back on the cradle, rings twice, and stares at you. A blink marks each change into a new kind of work. Every
pose is a function of the phase and the time in it; the idle blink is
the one motion that is not caused. Reduced motion removes every
transition and animation, and holds the mark still.

### The five transitions (owner, 2026-12-20)

Beyond a hover fill, a control moves in exactly these five ways, on the
desk and the phone alike, and in no others. Each one shows what the
control is doing, so none of them is decoration. Adding a sixth means
changing this spec first. The approved mock, which runs in any browser,
is `docs/design/transitions.html`.

1. **The keys merge and split.** The composer's keys right of the field
   are one material, and the one at the right edge never moves. With an
   empty field there are two: Dictate, and Call at the edge. Typing pulls
   them together into one key, Send. A send turns that key into Stop,
   which stands alone while the run goes, with no Dictate or Call beside
   it. Typing during a run buds Send out at the edge, with Stop beside it.
   When the run ends, Stop splits back into Dictate and Call. The inner
   key travels into the outer one and back (220ms), the two join like
   liquid as they meet, the colours and icons cross (130ms), and the field
   gives up or takes back that width in the same move. All of it happens
   at once, on the frame Send is pressed, without waiting for the desk.
   Stop shows no progress of its own, no ring and no spinner, because the
   teammate's mark shows the work. The mock is
   `docs/design/composer-keys.html` (version A, Liquid). (Owner,
   2026-12-20: a ring beside the mark is noise, keys that lag take the
   change's polish away, and audio keys earn no place during a run.)
2. **Hold to confirm.** A red way out (Leave Space, Remove a phone or a
   desk, Clear all data, and any bare red verb at a page's foot) is held,
   not confirmed in a dialog. Pressing it fills the row with danger at
   24% from its leading edge, evenly over 1200ms, and the label crosses to
   "Keep holding" in 130ms. Letting go early drains the fill back in 220ms
   and nothing happens. When it fills, it acts at once, the phone gives
   one light haptic, and the label says what happened ("Left Space"). The
   label has no ellipsis, since nothing follows it. A screen reader, or
   Enter or Space on the keyboard, gets the system dialog instead,
   because holding is hard there. Reduced motion keeps the fill, since
   the fill is how you see the time, and drains it at once.
3. **The pill glides.** A segmented control's chosen segment is one pill.
   On a press it slides to the new choice and takes that choice's width
   in 220ms, and the words cross from ink-3 to ink in 130ms. On first
   paint, a resize or a font load it is placed without moving.
4. **Menus grow from their key.** A menu or popover opens from the corner
   nearest the key that opened it. Below its key it grows from its top
   edge on the key's side, and above its key from its bottom edge. It
   goes from 94% scale and nothing to full in 130ms, and closes back the
   same way in 90ms, so it leaves faster than it came. A full sheet keeps
   its own slide, and the phone's native menus already do this.
5. **The switch squashes.** Pressing a switch stretches its knob along
   the track by about a third, toward the middle, in 90ms. Letting go
   slides it across in 220ms and it goes back to round in 90ms. It never
   bounces. The phone's system switch already does this; keep it.

Five were left out on purpose: a magnetic button (it shows off, and a
phone has no pointer to pull it), velocity tilt (motion nobody asked
for), a liquid heart (Hotline has nothing to like), a skeleton hand-off
(local data arrives too fast, so it only flashes) and an expanding search
(no search key to open from).

## Microinteractions stance

- Silent success. The tape is the confirmation; there are no toasts inside
  the window. A desktop notification fires only while the window is not
  focused.
- Nothing rings. A pointer never leaves focus on a key, so no key wears a
  ring after being pressed; keyboard focus shows as the control's hover
  fill, and a field or the composer brightens its own hairline. The
  accent is not spent on focus.
- Every state is a glyph and a colour, never colour alone.
- Hover appears on the row, never on the whole card, and fills are alpha.

## Component voice

- Primary: accent fill, on-accent ink, 26px, radius 6. One per screen.
- Key: pop plane, top-light, one hairline. Hover goes to pressed. On a
  request card the keys beside the accent one are soft fills with no edge
  (`--fill-active`, `--fill-press` under the pointer).
- Split key: one key, its usual answer and at its right end a caret, a
  1px seam between them. The caret's menu stands on the whole key, edge
  to edge, and opens upward; below only where there is no room above.
- Quiet: text, hover fill only. Icon buttons are 26px squares.
- Destructive: danger ink, no fill, and held to confirm before anything
  goes (Motion, the five transitions). The system dialog is only for a
  screen reader and the keyboard.
- Speech: bubbles on two sides, the way a messages app draws a 1:1.
  Theirs on the left in the raised plane, yours on the right in the slate
  wash — told apart by side and weight, never hue, and never a tail. A run
  from one speaker tightens the corners that face each other. A reply
  arrives paced, as a few bubbles in one run. Length is the agent's to
  keep down, not the window's to fold: a long reply is a long bubble,
  and the fix is the prompt, not a card; only text written to be copied
  out is an object, a draft, on a sheet. Under a reply is one quiet line
  of what the turn left behind, in the teammate's words — sent, made,
  changed, still open, yours to do, a failure first in red — then the
  sites of the web pages it opened, then how long it took; a turn that
  left nothing and opened nothing says only its time. The sites are a
  stack of their icons, the first three overlapping by 2px at 16px, and
  "+N" for the other sites, in the order first opened. A page is a source
  when a fetch, a command or the teammate's browser opened it, or a
  search whose tool hands the model the pages' content read it (Claude
  Code's does); what a search only listed is not (the search's line keeps
  it, Hotline's `web_search` among them), nor is a page on
  this machine or the local network, a local file or a search's query.
  They carry no outcome mark, since nothing was left behind; they are
  there because for an answer of fact they are its evidence. An icon is
  not a name, so the stack has the sites in words: a tooltip of the first
  and the count ("cbsnews.com and 5 more") and the full sentence for a
  screen reader ("Sources: cbsnews.com, apnews.com, bbc.com and 3 more").
  A site with no icon draws none and is counted in "+N"; with none at all
  (or link previews off), the first site is named in words. A helper or a
  command the turn started that failed is on that line too, first, in red
  ("Helper failed: Profile group B", "3 helpers failed", "Command failed:
  npm test"), since the conversation has no row for it. Pressed, the line
  opens the path in the pane (in place, in a thread): the pages opened
  first, under Sources, counted in its heading, each a card of its site,
  its title and a press to the page in the browser, then the inbox items
  it sorted and sent, under Inbox, each a row that opens its item (a quiet
  turn that posted has them there and no inbox line in the chat), then
  every step,
  under the teammate's words for what it was on, and the helpers and
  commands the turn started where it started them. Helpers started together are one line, "Started 4
  helpers", with how many still run, else how many failed, else how many
  are done at its right; pressed, it unfolds to each helper's title with
  how it ended and how long it took ("Done in 1 min 6 s", "Failed after 4
  s"), and each opens that helper's own activity in the pane, with Back to
  the path. One helper alone is "Started a helper: <title>" and opens at
  once; a command is "Started a command: <title>", a line of its own. The
  step that started a helper or a command is not said again beside its
  line; whatever the agent calls its own tool for it, the desk says such a
  start as "Started a helper" or "Started a command", so one that failed,
  which started nothing and has no line, stays in those words. While the turn
  waits only on its helpers, the resting mark opens the same path, headed
  Waiting. That press is the trust boundary; a transcript that hides the
  path would lie, one that shows it in the conversation is a log.
- Said aloud: a reply to a call is the version written to be read, an
  ordinary bubble. What the teammate said for it on the call sits above
  that bubble as one transcript line in ink-3 at 12/16, the speaker glyph
  at its left and the words cut to one line, at most the bubble's width;
  a press opens the whole of it and another folds it. It is a quiet key,
  so hover and keyboard focus are the hover fill and nothing rings, and a
  screen reader hears it as "Said on the call" before the words. It is a
  transcript, not speech: no bubble, no plane, no accent.
- Message objects: a table, a block of code, a diagram, a draft and a
  card sit on one sheet sunk into the bubble (`--sheet`), never a card in a card: a head
  naming it in the instrument face, its keys joining the bubble's one
  toolbar, the object under it. Table rows are plain, divided by
  hairlines, with no fill. A quote has a neutral edge; only a warning or
  caution alert takes the amber. A diagram is drawn in the tokens and
  lights a node in the accent only where its source marks one. What fits
  the bubble sits whole in it; a table or code too wide or too long is
  cut, as on the phone: what fits, faded at the edge it goes on past (a
  table's head row never fades), and a line naming it ("Table · 7 rows ·
  8 columns"), and a click opens it. A diagram opens from its drawing.
  Until a diagram has been drawn its source stands in its place; once
  its size is known, an empty box of exactly that size does while its
  picture is made again (another palette, a picture let go), so nothing
  around it moves when the picture arrives. A draft (```` ```draft ````)
  is text the person copies out: the head says Draft, its kind and its
  words, with Copy standing on it with its word; its fields (To, Subject)
  over a hairline, a name column in the instrument face and each value a
  press that copies it; the body at reading size on a 72ch measure that
  never stretches. It is never split or paced: the sentence that hands it
  over shares its bubble, and past about sixteen lines it folds as a long
  table is cut, faded at its foot over Show all and its length, and
  opens whole. Copy always takes the whole body as plain text. A card
  (```` ```card ````) is an object read at a glance, from blocks the
  teammate fills and the window draws: a title, a badge (the warn wash,
  at the body's top right), a figure or two to four in a row on
  hairlines (20/26 tabular, a change line in the instrument face, accent
  ink up, warn ink for a warning), a sentence, a share as a 6px bar,
  rows, and up to three columns in rings, the pick by its accent edge and
  the word Pick. Every string is drawn as text, and a card the window
  cannot draw is its source, as code. Its figures, rows and columns go to
  the bubble's Copy as tab-separated lines; no block acts yet.
- The open view (docs/design/open-view.html): an object opens as a pane
  in the conversation's place, the rail beside it, never a float over it.
  It wears the 40px band with no line under it: ← back (Esc too, focus
  back on the sheet), the teammate's face and name and "· 4 min ago",
  and at its right the object as a fact in the instrument face ("Table ·
  7 rows × 8 columns", "Rust · src/lease.rs · 48 lines", "Flowchart"), a
  diagram's Source, and Copy with its word; no title and no Close. The
  sentence that introduced the object is its caption, in ink-2 at 13/18,
  after the teammate's name. The object is drawn at its own width from
  the 24px inset, never stretched: a table's head row stays as it
  scrolls and the row under the pointer lights; code reads at the
  bubble's size, numbered here and nowhere else, never wrapped; a
  diagram is 1× and centred, fitted down only, zoomed by pinch or
  ⌘-scroll and panned by a drag, with −/percentage/+/Fit on hover. It
  grows from the bubble's sheet (220ms on the house curve) while the
  conversation fades under it (130ms), and goes back the same way.
- Needs you: the one card that is a request of the person, live until
  answered. It says what is wanted and offers the answers — Done and
  Decline — and nothing else by default; a note is a quiet affordance
  that opens a field, not a field waiting to be ignored. While the
  teammate's desktop is running the card leads with Open the screen and
  says the screen is the person's until Done, so the way to do the thing
  is the first thing on the card. The desktop opens in a window of its
  own, one per teammate; the band carries Screen while it runs.
- Machinery between messages is folded into instrument rows on a 2px rule.
- The teammate's Settings page is the menu's width, so it shows state and
  folds detail. Its header is Back and Settings. It opens on who they are, the way a contact card
  does: the face, the name at the heading's size and the goal under it
  like a bio, each plain text until pointed at, when it shows the field
  it is. The working directory is a row of its own, the folder's name
  (Main workspace when it is the teammate's) and three quiet keys (the
  full path, choose, reveal), never a path field. Every grant is one row
  in one of three lists, ordered authority, equipment, outcome:
  Permissions (reach, background work and collaboration, each with an
  info key for its risk), Computer, and Tools (MCP servers, skills, then
  what attached at the last start). A row is a title, a value after a
  dot if there is one, and a switch, a chevron or quiet keys at the right
  edge and nothing else. A row's second line is a value or nothing —
  what a grant means is the docs' job, not a sentence under every row. A
  chevron opens in place, set in from its row; what attached at the last
  start is the Tools list's last row, with the failures always out. Schedules and threads take the same shape. Nothing sits
  beside a text field, and the destructive key is the footer, held to
  confirm.

## What every screen MUST share

The well and the pane shape; the planes and the accent's meaning; Plex in
both faces; the control heights and radii; the band at 40px with no line
under it; the scroll fade.

## Words

A title says what a thing is and its control shows what it is set to; a
hint is one sentence, and only where the title cannot carry it. A refusal
is one sentence of ours. Someone else's words — a daemon's, a provider's, a
process's — go behind a disclosure, selectable, with a page to read when
there is one, and never in the row.

## Per-surface allowances

- The conversation alone has the floating composer.
- The rail alone has no pane round it.
- Settings may carry raised grouped lists; the tape may carry raised cards.
  Settings, New teammate and the welcome speak one language: a group is a
  14px card of 48px rows; a choice with a good default is a fold row
  (title · what it is now · Change), opened only to change it; two to four
  options are chips, not a menu; a form is rows of a label and its field
  with its buttons in the card's foot; adding is the accent row at a
  list's head. A pane carries no paragraph: a hint is one line, and the
  rest lives in the docs.
- Nothing may carry an illustration, a gradient other than a scroll fade
  and a teammate's light at the top of its conversation (dark theme only),
  or a shadow other than the float.

## Log

- 2026-12-23 Four themes (feat/themes), as the owner asked for curated
  themes: the surfaces and inks sit in one of four lanes, Slate (the
  designed default, unchanged), Sand, Midnight and Plum, each with a dark
  and a light palette. Settings › Appearance picks one from four cards
  across the page's column (two by two where it is narrow), each a small
  drawing of the window, its rail, a pane, a word from each side and the
  composer, split on the rising diagonal with the theme's dark palette
  above and its light one below, the name under it; the old Theme
  control is now Mode (System, Light, Dark), in its own group under the
  cards. A theme re-values
  only the planes, the inks and what is made of them; tokens.css writes
  each theme's blocks so a card's halves draw their own theme whatever
  the window's, and a theme picked is drawn at once, with no colour
  fading in after the rest.

- 2026-12-20 The five transitions (feat/transitions): Motion now names
  the only five ways a control moves (the keys merge and split, hold to confirm,
  the pill glides, menus grow from their key, the switch squashes), the
  same on the desk and the phone. The Stop key carries no ring: the
  teammate's mark already shows the work. A red way out is held, not confirmed in
  a dialog, so its bare red verb loses the ellipsis the 2026-12-19
  polish gave it ("Remove", "Sign out"). The approved mock, which runs
  in any browser, is `docs/design/transitions.html`.

- 2026-12-19 Settings, every page (feat/space-settings-minimal, later the
  same day): the polish above carried to General, Providers, Voice, Tools,
  Computers, Skills, Secrets, Inbound, Updates, Backup, About and every
  page under them. The rail opens on one key for whose settings these
  are: the Space's initial tile and name over the desk with its state dot
  and kind ("Mac Studio · This Mac"), one up-down chevron, on the icons'
  left edge. It opens one menu: Spaces (a check on the current one), then
  that Space's desks with dot and kind; a desk picked is the desk the
  per-desk pages edit. No eyebrow labels in the rail; its parts stand
  apart by 16px of air. A group never counts its rows; a fact about them
  ("1 ready", "1 on") is the label's quiet aside. Adding is the group's
  one key on its label's line ("Add provider", "Add server", "Add a
  secret", "Add folder"), never a + row. A group's closing note stands
  under the panel on the text edge, not in it, and a form's Cancel and
  primary key stand there too, on the rows' right edge. Numbers, dates,
  versions and keycaps are the sans with tabular figures; mono is kept
  for identifiers a person would type (a secret's name, a command, a
  URL). Every way out is the page's last group: a row titled for what it
  does ("Remove the Exa key", "Sign out of Anthropic") over what follows,
  and the bare red verb with an ellipsis ("Remove…", "Sign out…"). A
  choice of one is radio rows in the gutter, the Agent page included. A
  page with no way back keeps the back line's place, so titles stand at
  one height. Shots: settings-polish/after-all and switcher.

- 2026-12-19 Settings polish (feat/space-settings-minimal): it amends
  Settings v2 below. Every page is a 680px column, centred, in one sans
  voice with tabular numerals; the mono state line, mono labels and rules
  are gone. A group is a sentence-case label in ink-3 at 12/16 over one
  inset panel (raised, hairline, the 14px radius), rows at least 56 tall,
  dividers inset to the text edge. One right edge: chevrons, values,
  switches, keys and the removal's verb all end 16px inside the panel.
  A group's one key ("Add desk", "Add phone") is a small secondary key at
  that edge, and groups carry no count. A device row leads with its kind
  (computer, server, phone) in a 28px tile with the state dot on its
  corner, and says one thing under its name. A phone has no dot and no
  line: whether its app is open this minute is nothing to act on, so only
  one that must be linked again says so. A page that names something
  you can rename takes the name as its title, renamed in place (a quiet
  pencil after it at rest); the Space page has no Name group. A detail
  page's head is the back link, the title, one quiet status line and Open
  desk as its only action. Taking something away is the page's own last
  group with one red text verb on the right edge; a phone's removal moved
  to the phone's own page. Who can work on a desk is three radio rows
  (the segmented control was tried beside it, settings-polish/after/03c).
  The rail's Space card, This desk picker and section icons share one
  left edge; the "4 · 1" count is gone. 32 between groups, 8 from a label
  to its panel. Tokens: settings.css, made only of tokens.css.

- 2026-12-17 Drafts and cards (feat/cards, from the mock-up George approved
  that day, mocks/cards/cards.html): two fence languages drawn on the
  message's sheet, `draft` and `card`, read in `messageObjects.ts`. The
  draft amends the speech rule above: text written to be copied out is an
  object, not a long bubble, and joins the sentence that hands it over
  (pacing). The mock-up's 24 and 28px figures are 20/26, the largest
  size there is. Rules added in `inline-objects.css` (draft, card, keys
  that stand on a head with their words), made of tokens.

- 2026-12-14 Archived (feat/archive-teammate): the fold at the rail's foot,
  the read-only conversation with its Restore bar, Archive ahead of Remove
  in a teammate's verbs and the rail's menu, and "Archive a teammate after"
  in Settings › This desk › General › Conversations. Same day, after review:
  the closed fold under the list and the open one in it, the archived row's
  menu, and a waiting card at rest as "Not answered".

- 2026-12-14 Where a teammate works on another desk (feat/space-remote-commands,
  later the same day): the desk ask card's head stacks its headline over
  one quiet line, text-sm in ink-3 (the reason line's), tight to it with
  the head's 8px kept below: "In its own folder" with the teammate's
  Whole machine off, "Anywhere on this Mac" with it on (the desk's name
  in a window on another computer). A walled call's folder is its
  `.ask-in` line. A Recent activity row's tag adds the same fact after
  the desk, "Powerhouse · its own folder" or "Powerhouse · anywhere". A
  teammate on another agent gets "Whole machine on other desks" on its
  Agent page under Permissions, the same `SwitchRow` as Hotline Agent's
  Whole machine, while its Space has another desk. One rule added
  (`.ask-reach` and the desk ask's head in column), made of tokens.

- 2026-12-14 Working on another desk (feat/space-remote-commands): the
  form under Tools is gone. Devices has a group named for this computer
  with two rows and nothing else: "Teammates on other desks can work
  here" with the select control ("Archive a teammate after" has the
  same one) holding Always allow, Ask every time and Never allow, and
  Recent activity. There is no list of teammates and no list of folders.
  One new rule: a row's detail is one line, except a detail that says
  what a choice risks, which is read whole and takes a second line where
  it would be cut (`whole` on `Row`, `.set-row-detail[data-whole]`). The
  Always allow sentence is the one use.
  The card is the linked desk's ask card (`data-kind="desk-ask"` shares
  its rules): the headline with both names bold, the command well, and
  its keys, equal in height: Allow for 15m, the accent key and a split
  one (`.split-key`), whose caret opens the times (Once, 15 minutes,
  1 hour, 8 hours, 1 day; picking one answers), then Always and Deny as
  soft fills. A teammate allowed for a time is a row under
  the desk's picker in Settings, "Laszlo on Studio", its reach, end and
  who gave it on the detail line, with End. The Needs you line also
  carries the cards of every other conversation on every computer: the
  teammate and its computer with Open conversation over the card
  (`.ask-elsewhere`), and only what it asks where the answer is typed or
  given on a screen. The count of what else waits stands 6px under the well. It waits in the Needs
  you line like every other card. The well takes rows
  (`.ask-command[data-rows]`, `.ask-row`), a command's lines after one
  prompt; a file tool's one line with a plain verb where the prompt
  stands ("Read", "List", "Write", "Edit", and "Search for" or "Find"
  with the pattern, then a quiet "in" and the path; the home folder is
  `~`); a write's or an edit's lines after − and +, what goes a step
  quieter; at
  most eight, then "12 more lines" and Show all in the Needs you line's
  own Next key style. A command's directory is one muted mono line over
  the well (`.ask-in`). An owner can choose Always allow when the desk
  supplies its scope. The card and picker ask for confirmation inline,
  naming the desk, Space and account. Cancel has focus. A Recent activity row is the teammate with its
  desk in the tag, what ran in mono on the detail line, the outcome and
  time as its value, and Show, which opens the card's well under the row
  (`.set-ran`).

- 2026-12-14 Where a computer runs (feat/space-computer-auto): Settings ›
  Computers lost its per-teammate pickers and keeps only what a desk
  provides; "Runs on" is a row on the teammate's Computer page. One
  addition to a component: a `Choice` in a menu can be `disabled`, drawn
  as the menu's existing disabled entry. No new CSS.

- 2026-12-14 Settings around the Space (feat/space-settings): the rail's
  groups are the Space by its name, This desk, and App. Desks and Remote's
  device lists are one page, Devices, with one list of phones; Computer and
  the Space's computers are Computers; Computer access is Project folders
  under Tools; the rest of Remote is Connection, with Network's rows on the
  page itself. No new component and no new CSS.

- 2026-12-04 Settings v2 (feat/settings-v2): every Settings page is one
  anatomy in the right pane's vocabulary, replacing the cards and fold rows
  above for Settings (the teammate's page, New teammate and the welcome keep
  theirs). A head with a "← Parent" back line, the title at 20/26, a mono
  state line under it, and the page's scope and Docs on the title's
  baseline, the scope said once per page and a group's only where it
  differs; groups as a mono label on a rule; rows of a 14/20 medium title
  over one 13/18 line in ink-3 that never wraps, 44 or 56 tall, hairlines
  between; state glyphs hung in a 24px gutter; mono for every number.
  Two right edges: words end 22px short of the column, boxed controls on
  it. One control at rest per row, plus › when the row opens a page;
  nothing shows only under the pointer; an action key has a quiet surface
  at rest; a form's label is a row title with its control on the right
  edges; glyphs mean one thing (accent on or ready, ring off, amber needs
  you for now, red × broken or for good); adding and editing open a sub-page; a taking-away is asked in place
  on the one inset surface, which also frames an update ready. Tokens:
  settings.css, made only of tokens.css.

- 2026-11-27 The teammate's light comes to the desk's conversation from the
  phone, by George's word: dark theme only, fainter than the phone's. It
  amends the "no gradient other than a scroll fade" rule above and
  decision-42's "no surface tint, surfaces stay grey".

- 2026-11-16 The right-hand pane on one skeleton (feat/right-pane, from the
  mock George approved): two columns, the band's word alone, a state line,
  three facts at most, sections on a rule, things in order on a spine, one
  status mark, written words at reading size; Taken reads Picked up.

- 2026-11-03 Message objects take one sheet (0.48, docs/design/inline-premium.html
  rows 1-5, signed off by The Dude).

- 2026-10-26 Hill climb against Grok Bot, judged by Codex: a card waiting
  on you says Needs you in the accent; a goal rests in a well; states read in
  the instrument face; a pane's title stays at the head of its band (over the
  column was tried and rejected); what you send rides over your bubble.

- 2026-10-09 A reply to a call carries what was said aloud as a transcript
  line above its bubble (0.36).

- 2026-10-09 Settings take the wizard's language (0.35.1): 14px groups,
  fold rows, chips, form cards, one-line hints.

- 2026-09-02 LOCKED. Hue lane 250, accent kept green, Plex bundled, dark
  first with light re-valued. Ancestor: the previous edition's `tokens.css`.
