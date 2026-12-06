# Backups

A backup is one file of a desk's teammates, conversations, settings and
files, made from Settings › Backup on this computer's desk or with
`hotline backup` on a server, and put back with Settings › Backup › Restore
or `hotline restore`. The code is `crates/hotline-core/src/backup.rs` and its
`archive`, `snapshot` and `restore` modules; the app's half (the save dialog
and the restart) is `crates/hotline-app/src/backup.rs`; the server's is
`crates/hotline-cli/src/backup.rs`.

It replaces the importer of the previous edition's data directory, which is
gone with its Settings page, wire command and binary.

**A backup is not encrypted.** It holds no key Hotline keeps for the person.
It does hold their conversations and teammates' files as they are, with
anything written in them: a key pasted into a conversation, or saved in a
workspace's `.env`, is in the backup.

## The file

`Hotline-backup-<desk>-<date>-<time>.hotlinebackup`, a gzipped tar of:

1. `hotline-backup.json`, the header: `format` (`"hotline-backup"`),
   `formatVersion` (1), `appVersion`, `createdAt` (ms), `deskName` (the
   computer's name), `dataDir` (the data directory it was made from, spelled
   from the root without `.` or `..`) and `size` (what its files come to,
   unpacked).
2. `data/<path>` for every file, `<path>` relative to the data directory
   with `/` between its parts, each a plain file of mode 0600, or 0700 when it
   was executable.
3. `manifest.json`: `entries` (`path`, `size`, `sha256`, `exec`) and
   `leftOut` (what was in the room but not carried, and why).

The manifest comes last because each file is read once, hashed as it is
written. The archive is written beside its destination and renamed into
place once it is whole and synced, then read back whole before the backup
is reported made. The digest a desk records as its own is the SHA-256 of the
bytes it wrote, hashed as they went out; a file that reads back as anything
else fails the backup, so a file put in its place meanwhile is never taken
for one this desk made. `backup.create` replaces a file already at the path; the
CLI refuses one. The file is 0600.

## What is in it

| Carried | Where |
| --- | --- |
| The room stream: teammates, settings, schedules, inbound sources, tool sources, standing grants between teammates | `room.jsonl`, as its fold (each record's latest line, no tombstones), always present, empty for a desk that never wrote one |
| Conversations and threads: tapes, pairs, side threads, runs, calls, jobs | `transcripts/`, `threads/`, `sides/`, `runs/`, `calls/`, `jobs/` |
| Asides, the inbox, open loops | `asides/`, `inbox/`, `loops/` |
| Files teammates sent, received or hold for each other | `files/`, `received/`, `files-between/` |
| Faces, the skills gateway, default workspaces | `avatars/`, `skills/`, `workspaces/` |
| Which log migrations have run | `.migrations` |

The streams are copied inside `Log::hold_still`, which holds the log's one
writer lock, into a private folder beside them (`.backup-*`, cleared at the
next start if a backup is killed), and packed from there: a turn running
meanwhile lands wholly before the copy or wholly after it, so no stream is
torn and none is ahead of another. Every other file is listed with its size
and read once, opened one name at a time from the folder it is read
beneath (`openat` with `O_NOFOLLOW` at every step on Unix), and carried only
if it is still a plain file, so a file or any folder above it that a
teammate swaps for a link while the backup runs is left out, not followed.
On Windows the file is opened as itself if it is a link and carried only
when it still resolves beneath that folder. At most its listed size is carried; one that shrinks while it is
read fails the backup ("changed while it was being backed up").

## What is never in it

The folders are an allowlist: a part of the data directory not in the table
above is not carried, so a folder a later build adds stays out until it is
added here on purpose. **The room stream is not an allowlist**: every kind
of record is carried but the ones below, a kind a later build adds
included, so a new kind that names something of one desk's own belongs in
`DESK_KINDS`.

- The vault and the file store (`vault/`, `secrets/`): provider keys,
  sign-ins, MCP tokens and launch values, shared secrets, saved logins and
  passkeys.
- Remote (`remote.json`, `remote-identity.json`,
  `remote-noise-identity.json`, `relays.json`, `desks.json`): paired
  devices, the desk's TLS and Noise identity, relays.
- The desk browser's storage (`desk-browser/`): cookies and site data.
- `store.json`, `serve.json`, `door.json`, `desk.lock`, `logs/`, `cache/`,
  `acp-agents/`, `speech-models/`, `tool-output/`, uploads, spending and
  voice ledgers, `brakes.jsonl`, `pending.json`, the search index, and
  `backups/` itself.
- From the room stream (`DESK_KINDS`): `credential` (which keys the vault
  holds), `desk_link` (linked desks and their keys), `cookie_lend`,
  `cookie_sources`, `cookie-imports` and `browser_local_allowed` (this
  computer's browsers).
- From each stdio tool source, its `args` and `env`: they belong in the
  vault, and are in the room only while a migration waits. A vault reference
  (`credentialRef`) is kept, and works again only on the desk whose vault
  holds it. From each http tool source's URL, its user, password, query and
  fragment, where a source from before keys were kept out of URLs had one.
- A link, a device or a socket under a carried folder, and a name another
  system cannot hold, are left out and listed in `leftOut`.
- What is there but cannot be read: a folder that cannot be listed (one a
  container made, owned by another user or `chmod 000`), an entry or its
  details that cannot be read. Unlike something absent it is never passed
  over in silence: it is named first in `leftOut` as `<path> (cannot be
  read: <error>)`, and in `lostHere` before a restore. A backup the person
  asks for is still made, since a backup of the rest is better than none and
  they are told what it misses; the backup a restore makes first is refused
  instead (step 3 of the restore). A file listed but then refused when it is
  opened fails the whole backup, as before.

## Which files a desk made

`backups/made-here.json` holds the SHA-256 of the last 50 backups this desk
wrote, its own and the ones a restore made before replacing it. `backups/`
is in no backup and no restore replaces it, so restoring this desk's own
data never changes which files it knows it made. `backup.inspect` answers
`madeHere` from it, and `stage` decides again from it, whatever the caller
says. It is only as strong as the data folder: anything that can write
there can add a digest, and a teammate with whole-machine reach, or any
teammate on an ACP harness (which runs outside Hotline's wall), can already
rewrite `room.jsonl` and grant itself anything. What must hold is that no
file and no confined teammate can write it, and neither can.

## A file this desk did not make

Its integrity is checked against its own manifest, which proves it whole
and not who made it, and the teammate records in it are what say who may
use this desk's vault, folders, programs and browsers. So it is restored as
data, not authority (`backup/foreign.rs`), and each record is rebuilt from
the fields its kind keeps, so a field or a kind a later build adds stays
out until someone decides:

- a teammate keeps its `id`, `name`, `goal`, `avatar`, `team`, `bubble`,
  `voice` and times, and comes back on Hotline Agent (`backendId`
  `hotline`, the one agent whose wall Hotline holds: an ACP harness runs as
  a plain process with its own permission rules, and would read the
  configuration the file wrote into its folder), with `reach` workspace,
  its own default workspace as its folder whatever the file said, `mcpPolicy`
  none, background work off and no saved sessions; no secret, secret grant,
  granted folder, skill grant, mode, model, harness choice, computer or
  `cwdIdentity`;
- a schedule keeps its words and times and comes back ended (`endedAt` set
  whatever the file says), never the person's own (`operatorCreated` false);
- an inbound source comes back muted, with no secret named and no files;
- a quiet-turn pause is kept (it holds, it never starts);
- of settings, only how the desk looks and what it defaults to:
  `personName`, `accent`, `theme`, `teamOrder`, `teamLead`,
  `pinnedTeammates`, `chapterIdleHours`, `inboxKeepDays`, `voice`,
  `defaultBackendId`, and `mcpServers` with only its http sources (id,
  name, URL, how they sign in); where web searches go, spending limits, how
  often teammates work unasked, and which models and image models run on
  this desk's keys (`enabledModels`, `defaultModelId`, `lastModelId`,
  `images`; the chapter note's model is picked from these) fall to their
  defaults; and what the desk fetches by itself (`linkPreviews`,
  `modelsDev`) stays as this desk had it, whatever the file says
  (`restore::merge_desk_records`);
- an inbox item whose id could not name a folder of its own (letters,
  digits, `-` and `_` only), or whose `files` are not each one plain name,
  is left out: the desk holds an item's files under its id;
- every other kind (standing Always, queued exchanges, anything unknown) is
  left out.

Then **every teammate gets a fresh id**: its old one with a random tail,
which keeps ids as this edition mints them (UUIDs) in the same order against
any other, so a thread's key (its two ids sorted, which also says which side
is which) reads the same way. The fresh ids go in *before* the records are
rebuilt, so the rebuild has the last word and an id that spells a field or a
value (`endedAt`, `muted`, `held`, `workspaces`) takes back nothing it set.
They are written only where an id is written: a string that is an id, or a
side of a thread's key (`a~b`), and the folders and files named by one;
never an object's key, a path, a record's `kind`, or what someone wrote (a
name, a message), so a teammate called `persona` or `schedule` empties
nothing. Every stream line is read exactly as the log reads it (trimmed, so
a line with a no-break space or a form feed around it is still read), a
line the log would not read is dropped rather than kept unread, and a file
is read as lines by its extension compared without case (`s1.JSONL` is the
stream `s1.jsonl` on a Mac's disk). So nothing this desk keeps by a teammate's id is found by a
teammate the file brings: not its computer's container or home volume, not
its desk browser's storage and sign-ins (keyed by id outside the data
folder, where a restore cannot reach), not this desk's cookie shares or
imports (which a restore of a file not made here also leaves out). A cookie
card the file says was answered Use reads as expired, so it counts as no
share of the person's browser, and a sign-in card loses its `keptUntil`,
which would name one of this desk's saved logins for the sweep to delete
(`cookie_asks::forget_unsaved_logins`). A line the person wrote loses its
attachments: each is a whole path the file chose, which Retry on a failed
turn would hand the agent to open with this desk's reach. None is kept,
not even one that points inside the room. A desk's own older backup keeps its ids, and
with them what this desk keeps for them, by design.

**The desk opens held.** `backups/held.json` (beside `made-here.json`, so no
file can write or replace it, and it outlives restarts) is written before
anything of the file is moved in. While it is there nothing the file brought
starts a turn by itself: the start-up recovery that wakes a teammate for an
inbox item no turn was offered, hands on deliveries nobody read and drives
queued exchanges, what came back to jobs, the schedule clock, an expired
card's answer, the idle sweep's model call for a stale chapter's note, and
the sweep that deletes a saved login when a sign-in card's hour is up all
wait, and so do a teammate's quiet turn for what it set aside after a turn
of the person's and everything that crosses a linked desk: the outbox sent,
receipts, items fetching in, the roster (none is shown), and what a linked
desk sends (an item is answered `later` and stays on that desk, which sends
it again; a receipt, an answer to a request or a piece of a file is
refused, and that desk takes it as any refusal) (`session/restored.rs`). Link previews and site icons show
nothing, so reading the file's conversations calls no address it chose. A message the
person sends a teammate runs that turn as ever, and it may wake the others:
an item that turn writes to another restored teammate is new, not held, and
between two confined Hotline Agent teammates no card is asked, so one message
can set the whole restored team working, each in its own wall, on the
person's provider key, with spending limits at their defaults. Settings › Backup shows "Restored teammates are held"
with **Release** (`backup.release`), and a server takes
`hotline restore --release`; letting go runs at once what was held, once.

The restore screen and `hotline restore` say all this before the yes, in
place of the programs a file made here would start, and after it Settings ›
Backup says what to turn back on. A restored teammate's folder is the
file's too: whatever is turned back on for that teammate, the files in its
folder get, a `Makefile`, `package.json` scripts, `node_modules/.bin`, a
repository's hooks and `.hotline-home/.local/bin` alike. On a new computer
this costs a few minutes: secrets are entered again and folder identities fail there
regardless; the agent of each teammate is picked again in its pane.

## Restore

A restore replaces the carried parts of this desk with the backup's, after
the person has seen what the file holds and said yes, and leaves this desk's
secrets, pairings, links and identity as they are. In order:

1. **Read and check, writing nothing the desk uses.** The header is read
   first; a restore that the disk under the data directory cannot hold twice
   (`size` unpacked, plus the backup made before restoring, plus 64 MiB) is
   refused before anything is unpacked. The file is then unpacked into
   `.restore/incoming` in the data directory (the same disk, so what follows
   is renames), and refused, with that folder removed, on any of:
   - a first entry that is not the header, a `format` other than
     `hotline-backup`, a `formatVersion` above 1, or an `appVersion` newer
     than this build (update Hotline first);
   - an entry that is not a plain file (a link, a hard link, a device, a
     fifo, a sparse or continued file, a global header);
   - a name that is not text, is outside `data/`, is absolute, has an empty,
     `.` or `..` part, a part over 255 bytes or a name over 1,024, a control
     character or one of `\ : < > " | ? *`, a part ending in a dot or a
     space, or a Windows device name (`CON`, `NUL`, `COM1`…);
   - a name outside the carried parts of a room (`data/vault/…` is refused,
     not skipped);
   - the same name twice, compared without case;
   - more than a million entries, a header over 64 KiB, a manifest over
     256 MiB (parsed as it is read and checked off against the files as it
     goes; 300,000 deep `node_modules` entries come to about 30 MiB) or a
     room stream over 64 MiB (read in memory to count what the file holds);
   - files that come to more than the header's `size`, or an archive that
     unpacks to more than 200 times the bytes read of it, past its first
     64 MiB;
   - a file cut short, a manifest missing or listing a name twice, a file
     not listed, a listed file missing, any size or SHA-256 that differs, or
     no room stream;
   - anything after the manifest, anything but zeros after the tar's end, or
     anything after the end of the gzip stream.

   Files are made with `create_new` under folders this restore made, so
   nothing is written through a link or over a file that was there. The
   SHA-256 of the whole file is the digest the person was shown; Settings
   and `hotline restore` pass it back, and a file that changed after it
   was read is refused.
2. **Prepare the room stream.** The archive's `room.jsonl` is folded and
   filtered as a backup's is, again, because an archive is anybody's file:
   a forged `desk_link` or `credential` is dropped, and launch values are
   dropped. A teammate whose folder was inside the data directory the
   backup was made from is moved to the same place in this one, and loses
   its `cwdIdentity`: the folder is made anew, and its first start binds it
   again, which the rule for folders in the data directory allows. A file
   not made here is rebuilt and given fresh ids as above.
3. **Back this desk up.** A backup of the desk as it is now is written to
   `backups/Hotline-before-restore-<date>-<time>.hotlinebackup` and read
   back whole; if that fails, nothing is restored. Only the newest three are
   kept. What it cannot hold (a link in a workspace, such as
   `node_modules/.bin`, or a name with `:`) is named before the yes
   (`lostHere`), since the restore removes it. What it cannot read (above)
   is named there too, and then the restore is refused, with what could not
   be read and where, before anything is replaced: this backup is the only
   way back, the restore removes every carried part it replaces, and a
   folder the backup could not read would go with nothing holding it. A
   link or an odd name is a known, named kind of thing the person can judge
   from the list; a folder that could not be read is unknown, may be most of
   a teammate's work, and usually comes from a permission the person can fix
   (or a folder they can move out of the data directory) before trying
   again.
4. **Wait for the next opening.** `.restore/plan.json` is written last. In
   the app the restore runs only while no teammate is working, holding new
   work off (the update restart's lease) until Hotline restarts; on a server
   `hotline restore` needs the desk stopped and holds the room's lock.
5. **Swap, with nothing open on the room** (`apply`), at the boot before
   anything opens the room (`boot::boot`), or straight away in
   `hotline restore`. It does not trust what it finds in `.restore`: a plan
   it cannot read, one with no `incoming/room.jsonl`, or one whose backup of
   the desk is not a file under `backups/`, is thrown away before anything
   moves. Then this desk's own kinds of record are dropped from the incoming
   room stream again and this desk's own are added after the rest, so on any
   id they share this desk's wins; each carried part of the room, the search
   index and `pending.json` are moved to `.restore/outgoing`, and
   `.restore/moved-out` is written; the incoming parts are moved in; the
   outcome is noted in `backups/state.json`; and `.restore` is removed, its
   plan first, so a start that finds no plan only clears what is left. Each
   step is a rename that can be repeated, the plan stays until the last one,
   no rename lands on a name already taken (Windows refuses that anyway;
   elsewhere it would replace a file without a word), so until `moved-out`
   every part in the room is its own and from `moved-out` on every one came
   in, and a desk killed halfway finishes at its next start without taking a
   restored part for an old one.

   **Putting the room back.** A rename that fails, or a plan thrown away
   after a run cut short had moved something out, puts the room back, and
   that is a swap of its own, repeatable from any step:
   - `.restore/undoing` is written first, with why. From then on every start
     finishes putting the room back and none goes forward, whatever else it
     finds there.
   - Only after `moved-out` and before `.restore/taken-back`, when every part
     of the room's own is in `outgoing`, are the parts in the room moved back
     to `incoming/`; then `taken-back` is written.
   - Then, and from then on, each part in `outgoing` is moved back to a name
     the room does not have.

   So no part of the room's own is ever taken for one that came in: the
   parts a backup does not have (`pending.json`, the search index, a stream
   folder the file has none of) come back with the rest. The folder is
   removed only once nothing of the room is left in it; something left in
   `outgoing` then had a namesake in the room and came from outside the
   restore, and the whole folder is moved aside to `.restore-kept-<time>`
   beside the room, never removed, and the note says where. When putting
   back fails, nothing is removed, the start says where it is, and the next
   start goes on putting it back. A desk killed after the first rename failed
   but before `undoing` was written finishes the restore instead, which is
   just as whole. The tests stop and fail a restore at every one of its
   steps, and again at every step of putting it back
   (`a_swap_that_fails_at_any_step_keeps_every_part_of_the_room`,
   `a_restore_killed_at_any_step_finishes_at_the_next_start`,
   `putting_the_room_back_cut_short_at_any_step_finishes_whole`).

   Neither a plan thrown away nor a swap put back stops the desk from
   starting: it opens as it was, and Settings › Backup says what happened
   (`restoreProblem`); a hold this run set for a file not made here is taken
   back with it, while one an earlier restore set stays. `undoing` records
   which, so a start that finishes putting the room back after a kill takes
   it back too; one whose `undoing` was cut short as it was written leaves
   the desk held, the safe side. A plan that cannot be read once the move-out began no
   longer stops the start: the renames need no plan, so the swap is finished
   and the desk opens held, as for a file not made here. Only a swap that
   fails and cannot be put back stops the start, with where its parts are.
   The search index is rebuilt from the restored conversations as the room
   opens.

After a restore of this desk's own file, teammates work as before: their
keys, sign-ins and secrets are still in its vault. From a file made
elsewhere, they come back as above, on Hotline Agent; a teammate whose
provider this desk has not connected waits, as a teammate on an
unconnected provider always does, until it is connected in Settings ›
Providers. Shared secrets,
tool-source tokens and launch values are entered again; phones are paired
again and desks linked again only on a desk that had none. A teammate
whose folder was outside the data directory keeps its path only from a file
made here; that folder is the project's and is not in the backup. A record
whose id could not name a folder of its own (empty, `.`, `..`, or with a
character other than letters, digits, `-` and `_`) is left out of any file.

## What starts a turn or sends anything off the desk

Every path that can start a turn, or send something off the desk, without
the person typing, and what keeps a restored file from driving it. "Held"
is `backup::held`: a return while `backups/held.json` is there. Found by
following each turn starter (`Room::prompt`, `deliver_identified`,
`pick_up`, `quiet_turn`, `fire`, `wake_exchange`, `wake_side`/`wake_work`,
`wake_job_for_inbox`, `wake_to_hear`, `hand_over_answer`) and each timer the
core starts (`tokio::time::sleep`/`interval` outside tests) back to what
calls it.

| Path | What sets it off | Fed by a restored file? | Kept from it by |
| --- | --- | --- | --- |
| Start-up recovery (`recover_exchanges`): inbox wakes, unread tape deliveries, queued exchanges, then `inbox_at_start` (expiry, job waits, set-aside offers) | 5 s after the room opens | Yes | Held (`peers/sessions.rs`) |
| The inbox clock (`inbox_due`): expiry, wake retries, job waits, set-aside offers, linked desks | Every look, once started | Yes | Started only by `inbox_at_start`, so never while held |
| What came back to jobs (`resume_job_deliveries`) | Start | Yes | Held (`job_thread.rs`) |
| Schedules (`schedule::due`) | The clock | Yes | Held (`schedule.rs`), and a foreign file's schedules come back ended |
| An expired card's answer (`expire_stale_asks`) | The sweep, every 60 s | Yes | Held (`asking.rs`) |
| A stale chapter's closing note (`sweep` → `sweep_chapters`) | The sweep | Yes (a model call, no tools) | Held (`lifecycle.rs`); its model is picked from the model settings, which a foreign file leaves at their defaults |
| A path on a restored line of the person's, opened at the person's Retry (`prompt::retry`, the driver reads an image with this desk's reach) | The person pressing Retry on a restored failed turn | Yes: `attachments[].path` | A foreign file's lines of the person's come back with no attachments (`foreign::inert_card`) |
| A saved login let go when a sign-in card's hour is up (`forget_unsaved_logins`) | The sweep | Yes: a card's `keptUntil`, `storedAs`, `origin` | Held (`cookie_asks.rs`), and a foreign file's cards lose `keptUntil` |
| A quiet turn for what was set aside (`arm_pick_up` → `pick_up`) | The end of any DM turn, the person's included | Yes | Held (`inbox/pick_up.rs`) |
| What follows a turn besides the pick-up: the gather at its end, a nudge aside left unheard (`rewake`), a driver's own wakes (a background process ending) | A turn the person started | Yes, once that turn runs | Follows the person's turn: none runs without one |
| A linked desk (`forward_pass`): the outbox sent, receipts, items fetching in and released | A link's channel opening, the clock | Yes | Held (`inbox/across.rs`); `fetch_pass` and `send_receipts` run only inside it |
| A linked desk asking for a piece of a file (`serve_chunk`) | The other desk | Yes: the restored outbox item's id and file names | The id and name are checked: the folder is the id made one plain name, and only a plain file name is read (`files_between::held_dir`, `held_file`); held, refused (`links.rs`) |
| Queued exchanges and standing Always | Recovery, a live item | Only through recovery | Held there; `exchange_pair` and `collaboration_informed` are left out of a foreign file |
| Schedules, inbound sources, cookie shares the file names | Clock, transport, the cookie watch | Not for a foreign file | Ended, muted, left out; cookie cards expired; fresh ids |
| `pending.json` (`resume_pending`) | Start | No | Cleared by every restore |
| `settle`, `sweep_threads`, `sweep_loops`, `sweep_computers` | Start, the sweep | Restored threads | Start no turn; a foreign teammate has no computer |
| Secret-use asks (`secret_uses::watch`), credential capture | A live browser or computer asking | No: in memory, from the running browser | A foreign teammate has no computer, no secret |
| An inbound source's aside (`inbound_aside`) | A transport | — | None is built; a foreign file's sources come back muted |
| A turn the person started writing to another teammate (send, aside, exchange) | The person's message | Live, not restored | Not held, by design: a message may wake the others (said in the CLI and above) |
| An item, answer or receipt from a linked desk (`federation.deliver`) | The other desk | Live, but an answer (`reply_to`) to a restored outbox item is let in with no card, and a receipt closes a restored item and tells its sender: either wakes a restored teammate | Held: an item is answered `later` and kept by the desk that sent it, which sends it again (it expires there after three days unsent); a receipt, a request's answer or a fetch is refused, and the other desk takes it as any refusal: a receipt counts as told, so the restored item here closes by its own clock, and a fetch fails there and its item is dropped (`links.rs`, `inbox/across.rs`) |
| A link ended (`unlinked`): restored items for it closed and their senders told | The person or the other desk ending a link | Yes | Not held: someone has to end a link |
| The person answering a restored card, archiving a restored side thread, a fresh chapter, writing after a long quiet | The person | Yes | The person's act; the note is a model call with no tools |
| The roster sent to linked desks (`remote/link.rs`, every `ROSTER_EVERY`) | A timer, while linked | Restored teammates' names, goals and whether they work | Held: none is shown (`federation_roster_entries`); the next tick after Release shows them |
| Link previews and site icons (`link_preview`) | The window or a phone showing a restored conversation | Its URLs | Held: none is fetched or shown; after Release, https only and never a local address, and off in General if this desk had them off (`linkPreviews` is this desk's, never the file's) |
| Pushes to paired phones (`push.rs`) | A teammate posting | Only after a turn | Follows the turn |
| models.dev, the ACP registry, plan readings, harness and app updates, relays | Timers | No: the desk's own providers, logins and settings | `modelsDev` is this desk's, never the file's: a desk that had it off keeps it off |

## Who may

`backup.create`, `backup.inspect` and `backup.status` answer only the desk's
own seat: the window on this computer and the loopback Door `hotline`
commands use. An owner's device, a companion phone and a linked desk are
refused before the handler (`Seat::permits`), because each names a file on
the desk's disk. There is no restore command on the wire: the app's window
asks its shell (`restore_backup`, main window only), and a server is
restored with `hotline restore`. A window on a desk on another computer
shows the two commands to run there instead of buttons.

## Threats considered

- **A backup in a cloud folder is read by someone else.** It holds the
  conversations and files, which is what it is for, unencrypted, but no
  credential, pairing, link key or identity:
  `a_backup_carries_no_secret_pairing_or_identity` plants a value in every
  secret-bearing place a desk keeps one, an http tool source's URL
  included, and searches the archive's bytes for it.
- **A backup in a cloud folder is changed by someone else.** It is not this
  desk's, so it comes back as data
  (`a_file_not_made_here_comes_back_as_data_not_authority`,
  `a_foreign_teammate_keeps_only_what_its_kind_keeps`,
  `a_foreign_file_sets_no_search_server_or_limits`,
  `a_foreign_schedule_with_a_null_end_comes_back_ended`), in its own
  folders whatever it spells (`a_foreign_teammates_folder_cannot_climb_out_with_dot_dot`,
  `a_foreign_record_gets_no_folder_but_its_own`), under fresh ids
  (`a_foreign_teammate_inherits_nothing_kept_by_its_id`), and nothing of it
  starts until the person lets it
  (`a_foreign_backups_inbox_item_wakes_nobody_until_the_person_lets_go`,
  `a_held_desk_hands_on_no_restored_delivery_until_the_person_lets_go`,
  `a_held_desk_drives_no_restored_exchange_until_let_go`,
  `a_held_desk_fires_no_schedule_until_let_go`,
  `a_held_desk_hands_no_expired_card_to_its_teammate_until_let_go`,
  `a_held_desk_sends_no_restored_chapter_for_its_note_until_let_go`,
  `a_held_desk_forgets_no_login_until_let_go`,
  `a_held_desk_shows_no_teammate_and_takes_nothing_from_a_linked_desk_until_let_go`,
  `a_held_desk_lands_no_fetching_item_until_let_go`,
  `a_held_desk_shows_no_card_or_icon`). What it names is not this desk's
  to change: no secret to forget
  (`a_foreign_sign_in_card_names_no_secret_to_forget`), no path for Retry to
  open (`retry_on_a_restored_turn_hands_the_driver_no_path_the_file_chose`),
  no fetching turned
  on and no model picked (`a_foreign_file_turns_no_fetching_on_and_picks_no_model`),
  no share brought back by an id that spells a card's status or under an
  upper-case extension (`an_id_that_spells_a_card_status_brings_back_no_share`,
  `a_tape_under_an_upper_case_extension_brings_back_no_share`,
  `a_side_thread_under_an_upper_case_extension_is_rewritten`), and no team
  emptied by an id that spells a kind
  (`an_id_that_spells_a_kind_keeps_the_team_and_one_that_spells_a_value_fails_closed`).
- **An id or a file name that is a path.** An inbox item's id names the
  folder its files are held in (`files-between/<id>`), which goes whole when
  the item closes, and its files are read from there and served to a linked
  desk. The id is made one plain name there and only a plain file name is
  held, read or served, whoever wrote the record
  (`no_id_or_name_holds_a_file_outside_the_folder_files_are_held_in`,
  `an_items_id_in_the_desks_own_stream_removes_no_folder_outside_the_room`,
  `no_piece_is_given_of_a_file_named_by_a_path`); a foreign file's item
  with such an id or file is left out
  (`a_foreign_inbox_item_whose_id_or_file_is_a_path_is_left_out`,
  `a_foreign_items_id_removes_no_folder_outside_the_room`,
  `a_foreign_items_id_hands_no_teammate_files_from_outside_the_room`); and a
  linked desk cannot name either: its ids are checked and kept beside one
  of this desk's, and its file names are made plain on receipt
  (`a_linked_desk_names_no_folder_by_an_items_id_or_its_file_names`).
  The desk's own file keeps its grants and the record of it survives a
  restore (`a_file_made_here_keeps_its_grants_and_the_record_survives_a_restore`,
  `a_backup_restores_onto_its_own_desk_as_it_was`). Links and credentials
  are refused either way (`a_forged_archive_cannot_bring_links_or_credentials`).
  What it can still bring is data: conversations, skills, and workspace
  files, which a teammate reads once the person messages it; on Hotline
  Agent a workspace's hook and MCP files are text. Once the person picks a
  harness for that teammate again, the harness reads them, and a restored
  executable under `.hotline-home/.local/bin` in a workspace comes first on
  the confined shell's `PATH` inside the wall.
- **A hostile file writes outside the room or over it.** Every case in the
  list above is refused before the room is touched, and the room is
  compared byte for byte before and after
  (`a_hostile_archive_is_refused_and_changes_nothing`).
- **Something planted in `.restore/`.** Thrown away, and the desk opens:
  `a_planted_plan_alone_is_thrown_away_and_the_desk_opens`,
  `a_planted_plan_and_an_empty_folder_empty_nothing`,
  `a_planted_plan_without_its_backup_of_the_desk_is_thrown_away`,
  `a_planted_incoming_room_brings_no_link_or_credential`.
- **A torn or inconsistent backup.** `a_backup_made_while_turns_write_is_one_moment`;
  a file, or a folder above it, swapped for a link meanwhile:
  `a_file_swapped_for_a_link_after_the_walk_is_not_followed`,
  `a_folder_swapped_for_a_link_after_the_walk_is_not_followed`.
- **A restore that dies halfway, or fails, or dies while it is put back.**
  `a_restore_cut_short_finishes_at_the_next_start`,
  `a_resumed_restore_keeps_a_part_the_room_did_not_have`,
  `a_swap_that_fails_puts_the_room_back_and_opens_it`,
  `a_restore_thrown_away_midway_puts_back_what_it_moved_out`, and at every
  step: `a_swap_that_fails_at_any_step_keeps_every_part_of_the_room`,
  `a_restore_killed_at_any_step_finishes_at_the_next_start`,
  `putting_the_room_back_cut_short_at_any_step_finishes_whole`.
- **A restore that cannot be undone.** The safety backup is written and read
  back before anything is replaced, and what it cannot hold is named first;
  `a_restore_over_another_room_keeps_its_secrets_links_and_identity_and_backs_it_up_first`
  restores it again and gets the room back; `what_a_restore_would_lose_is_named_before_it`.
  A part it could not read refuses the restore
  (`a_restore_over_a_folder_that_cannot_be_read_is_refused`), and a backup
  the person makes names it (`a_folder_that_cannot_be_read_is_named_in_what_a_backup_left_out`,
  `an_entry_whose_details_cannot_be_read_is_named`).
- **A restore that fills the disk.** Refused up front when the disk cannot
  hold it twice (`statvfs` on Linux and macOS, `GetDiskFreeSpaceExW` on
  Windows; `the_room_a_restore_needs_is_read_on_this_system`), and never
  unpacked past the header's size. A desk with
  hundreds of thousands of files still fits one list
  (`a_manifest_of_three_hundred_thousand_files_is_read`).
- **Another seat triggers either.** `wire/tests/backups.rs`.

## Not built

- **Secrets in a backup.** Carrying the vault would need the archive
  encrypted under a passphrase the person sets (an AEAD over the whole file,
  a memory-hard KDF, the passphrase never stored), the vault's references
  re-made on the restoring desk's store, and a security review of what a
  stolen file and a forgotten passphrase each cost. Until then a backup
  holds none.
- **Signed backups.** A key of the person's own, so a desk could trust its
  person's backups made elsewhere, as it trusts its own today.
- **Backups of a desk on another computer through the window.** That needs
  the file streamed over the wire to an owner's device, and a restore that
  restarts a server; on a server the two commands do it.
