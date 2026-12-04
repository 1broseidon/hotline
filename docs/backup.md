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

## The file

`Hotline-backup-<desk>-<date>-<time>.hotlinebackup`, a gzipped tar of:

1. `hotline-backup.json`, the header: `format` (`"hotline-backup"`),
   `formatVersion` (1), `appVersion`, `createdAt` (ms), `deskName` (the
   computer's name) and `dataDir` (the data directory it was made from).
2. `data/<path>` for every file, `<path>` relative to the data directory
   with `/` between its parts, each a plain file of mode 0600, or 0700 when it
   was executable.
3. `manifest.json`: `entries` (`path`, `size`, `sha256`, `exec`) and
   `leftOut` (what was in the room but not carried, and why).

The manifest comes last because each file is read once, hashed as it is
written. The archive is written beside its destination and renamed into
place once it is whole and synced, then read back whole before the backup
is reported made. The file is 0600.

## What is in it

| Carried | Where |
| --- | --- |
| The room stream: teammates, settings, schedules, inbound sources, tool sources, standing grants between teammates | `room.jsonl`, as its fold (each record's latest line, no tombstones) |
| Conversations and threads: tapes, pairs, side threads, runs, calls, jobs | `transcripts/`, `threads/`, `sides/`, `runs/`, `calls/`, `jobs/` |
| Asides, the inbox, open loops | `asides/`, `inbox/`, `loops/` |
| Files teammates sent, received or hold for each other | `files/`, `received/`, `files-between/` |
| Faces, the skills gateway, default workspaces | `avatars/`, `skills/`, `workspaces/` |
| Which log migrations have run | `.migrations` |

The streams are copied inside `Log::hold_still`, which holds the log's one
writer lock, into a private folder beside them, and packed from there: a
turn running meanwhile lands wholly before the copy or wholly after it, so
no stream is torn and none is ahead of another. Every other file is read
where it is, once; a workspace file a teammate is writing as it is read is
carried as it was at that moment, and one that shrinks while it is read
fails the backup ("changed while it was being backed up").

## What is never in it

It is an allowlist: a part of the data directory not in the table above is
not carried, so a file a later build adds stays out until it is added here
on purpose.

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
- From the room stream: `credential` (which keys the vault holds),
  `desk_link` (linked desks and their keys), `cookie_lend`,
  `cookie_sources` and `browser_local_allowed` (this computer's browsers).
- From each stdio tool source, its `args` and `env`: they belong in the
  vault, and are in the room only while a migration waits. A vault reference
  (`credentialRef`) is kept, and works again only on the desk whose vault
  holds it.
- A link, a device or a socket under a carried folder, and a name another
  system cannot hold, are left out and listed in `leftOut`.

Not filtered: what a person or a teammate wrote. A key pasted into a
conversation, or saved in a workspace file, is in the backup as it is in
the conversation or the file.

## Restore

A restore replaces the carried parts of this desk with the backup's, after
the person has seen what the file holds and said yes, and leaves this desk's
secrets, pairings, links and identity as they are. In order:

1. **Read and check, writing nothing the desk uses.** The file is unpacked
   into `.restore/incoming` in the data directory (the same disk, so what
   follows is renames), and refused, with that folder removed, on any of:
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
   - more than two million entries, a header over 64 KiB, a manifest over
     256 MiB or a room stream over 512 MiB;
   - an archive that unpacks to more than 200 times the bytes read of it,
     past its first 64 MiB;
   - a file cut short, a manifest missing or listing a name twice, a file
     not listed, a listed file missing, or any size or SHA-256 that differs;
   - anything after the manifest, or after the end of the gzip stream.

   Files are made with `create_new` under folders this restore made, so
   nothing is written through a link or over a file that was there. The
   SHA-256 of the whole file is the digest the person was shown; Settings
   and `hotline restore` pass it back, and a file that changed after it
   was read is refused.
2. **Prepare the room stream.** The archive's `room.jsonl` is folded and
   filtered as a backup's is, again, because an archive is anybody's file:
   a forged `desk_link` or `credential` is dropped, and launch values are
   dropped. A teammate whose folder was inside the data directory the
   backup was made from is moved to the same place in this one.
3. **Back this desk up.** A backup of the desk as it is now is written to
   `backups/Hotline-before-restore-<date>-<time>.hotlinebackup` in the data
   directory and read back whole. If that fails, nothing is restored. It is
   the way back: restore it as any backup.
4. **Wait for the next opening.** `.restore/plan.json` is written last. In
   the app the restore runs only while no teammate is working, holding new
   work off (the update restart's lease) until Hotline restarts; on a server
   `hotline restore` needs the desk stopped and holds the room's lock.
5. **Swap, with nothing open on the room.** At the boot, before anything
   opens the room (`boot::boot`), or straight away in `hotline restore`:
   this desk's own records (above) are added after the archive's in the
   incoming room stream, so on any id they share this desk's wins; each
   carried part of the room, the search index and `pending.json` are moved
   to `.restore/outgoing`; the incoming parts are moved in; the outcome is
   noted in `backups/state.json`; and `.restore` is removed. Each step is a
   rename that can be repeated, and the plan stays until the last one, so a
   desk killed halfway finishes at its next start. The search index is
   rebuilt from the restored conversations as the room opens.

After a restore onto the same desk, teammates work as before: their keys,
sign-ins and secrets are still in its vault. Onto another desk, a teammate
keeps its agent and model, and one whose provider that desk has not
connected waits, as a teammate on an unconnected provider always does,
until the provider is connected in Settings › Providers. Shared secrets,
tool-source tokens and launch values are entered again; phones are paired
again and desks linked again only on a desk that had none. A teammate
whose folder was outside the data directory keeps its path, which is the
project's and is not in the backup.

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
  conversations and files, which is what it is for, but no credential,
  pairing, link key or identity: `a_backup_carries_no_secret_pairing_or_identity`
  plants a value in every secret-bearing place a desk keeps one and
  searches the archive's bytes for it. The file is not encrypted.
- **A backup in a cloud folder is changed by someone else.** Integrity is
  checked against the archive's own manifest, which proves the file is
  whole, not who made it. A changed file can bring teammates, tool sources
  that start programs, skills and workspace files. The restore names the
  programs its tool sources start before the person says yes, and refuses
  links and credentials it brings (`a_forged_archive_cannot_bring_links_or_credentials`).
  Restore only a backup you made.
- **A hostile file writes outside the room or over it.** Every case in the
  list above is refused before the room is touched, and the room is
  compared byte for byte before and after
  (`a_hostile_archive_is_refused_and_changes_nothing`).
- **A torn or inconsistent backup.** `a_backup_made_while_turns_write_is_one_moment`
  writes to two tapes and the room in a fixed order while backups are made,
  and checks every backup holds a moment that order allows.
- **A restore that dies halfway.** `a_restore_cut_short_finishes_at_the_next_start`.
- **A restore that cannot be undone.** The safety backup is written and read
  back before anything is replaced; `a_restore_over_another_room_keeps_its_secrets_links_and_identity_and_backs_it_up_first`
  restores it again and gets the room back.
- **Another seat triggers either.** `wire/tests/backups.rs`.

## Not built

- **Secrets in a backup.** Carrying the vault would need the archive
  encrypted under a passphrase the person sets (an AEAD over the whole file,
  a memory-hard KDF, the passphrase never stored), the vault's references
  re-made on the restoring desk's store, and a security review of what a
  stolen file and a forgotten passphrase each cost. Until then a backup
  holds none.
- **Signed backups.** A key of the person's own, so a restore can tell its
  own backups from a changed file.
- **Backups of a desk on another computer through the window.** That needs
  the file streamed over the wire to an owner's device, and a restore that
  restarts a server; on a server the two commands do it.
