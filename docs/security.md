# Security — the standing method

This is the checklist an agent follows when it changes what a teammate can
reach, and the record of what the shipped code enforces. It was written
2026-09-14, after the five steps of the "Whole machine" plan landed
(revocation, collaboration grants, private room data and background work,
ACP trust boundaries, macOS sandbox parity). It describes measured
behaviour; where something is planned rather than shipped, it says so. The
mechanics of each boundary are in [sessions.md](sessions.md); the reasons
are in [design.md](design.md). This document is the method, and the index
of proofs.

## The threat model

A teammate does ordinary assistant work on content it did not write: a
cloned repository, a web page, an email, a tool result, a colleague's
message. Any of that content can carry instructions. Hotline's position is
that the model will sometimes follow them, so nothing the model says or
decides is an enforcement point. The person's standing choices are enforced
in the core, outside the model, at every entry a request can arrive
through — Hotline Agent's own tool closures, the in-process MCP server an ACP
child calls, the file callbacks Hotline performs for that child, the scheduler,
and the wire.

Three things are deliberately not defended against. The person: whoever holds
the desk token may do anything the desk may do, and the phone seat is a
smaller fixed set, not a policy engine. The workspace: a teammate can
read and change everything in its working directory, including any secret
the person left there. And a teammate with whole-machine reach, or a harness
with its own shell: it is trusted as the person is, since it can change the
desk's own records (Accepted risks, below).

## Standing consent

The person decides once, in settings, and the agent is never asked to ask
again. Each capability below is a field on the teammate's record in the
`room` stream, folded on load; each has a default that grants nothing
beyond the workspace, and an explicit migration for records that predate
it.

| Capability | Field | Default | What it authorizes |
| --- | --- | --- | --- |
| Reach | `reach` | `workspace` | Hotline Agent's workspace tools and shell. `workspace`: the working directory is a wall; the shell runs confined (bubblewrap on Linux, Seatbelt on macOS, not offered on Windows) with selected host toolchains read-only, a private `HOME` and scratch, no host environment, and the host network. `machine`: the same tools with no wall. |
| MCP gateway | `mcpPolicy` | `none` | Each selected server's own capabilities, wherever it reaches. Hotline connects it as the client; it is not inside the shell sandbox. `all` includes servers added later. An imported or invalid policy grants nothing. |
| Collaboration | the `collaboration_informed` record for the direction, with its footings, and both teammates' reach | none | Asking another teammate to use its workspace and tools. Between equals in reach, or down, nothing is asked. A `workspace` caller asking a `machine` recipient needs the person's card: Allow for that request, or Always, a standing grant recorded by the sender's stable id for the footing the recipient stands on (its agent, and for Hotline Agent whether Whole machine is on). So does any caller without the whole machine asking a recipient on another agent (an ACP harness), whose access Hotline cannot see. A recipient that moves to another footing has the Always suspended until it moves back, and the next request there asks once; access grown on the same footing keeps it, and the person making the change is told who hands the teammate work unasked. Only Revoke (`collaboration.revoke`), deleting either teammate or unlinking the sender's desk takes it away. Discovery gives any caller a colleague's public profile, never its paths, policies or servers' addresses ([What a colleague sees](#what-a-colleague-sees)). A teammate on a linked desk is never implicit, whatever its reach there: it is granted by its qualified id or decided on the recipient's desk ([Linked desks](#linked-desks-bro-177-adr-0003)). |
| Background work | `backgroundWork` | `false`, including on older records | Creating its own schedules and loops. Jobs the person creates over the desk wire carry `operatorCreated` and run without it; an agent tool cannot set that flag. |
| Computer | `computer.enabled` | off | A containerized desktop, `--cap-drop=ALL`, `no-new-privileges`, with the workspace and the teammate's declared mounts bound in. It is a per-teammate capability, not a gateway server, and does not widen reach. Its threads share it through an exclusive lease, below. |
| Secrets | `secrets` | none | Named values from the operator's store (see below), granted to the teammate and used by whichever shell and browser it has: in the environment of every job its computer runs, and, for a grant that names its desk shell, of its desk shell's commands, a protected key there as a stand-in its key proxy swaps for the value on the way to the key's service. The computer redacts each value from what its tools answer and nothing returns one. A record from before secrets were the teammate's own keeps the names its computer was granted, read as the teammate's; a name nobody ticked grants nothing. |
| Extra folders | `folders` | none, including on older records | Folders besides the workspace, each read-only unless `writable`. Under `workspace` reach Hotline Agent's file tools open each through its own cap-std handle and the confined shell binds or allows it (read-only or read-write) at its own path; nothing else outside the wall opens. `machine` reach makes them moot. Hotline's ACP file callbacks honour them the same way; a harness that advertises `additionalDirectories` is handed them, and its own reach stays its own. A computer mounts each at `/home/agent/folders/<name>`, `:ro` unless writable. Set only through `persona.create`/`persona.update`, which refuse `/`, the home directory or anything holding it, Hotline's data directory (other than a teammate's workspace inside it), the teammate's own workspace, overlapping folders and more than 16. Hotline adds one folder of its own to what a teammate's sessions are given, never to the record: its received folder, read-only ([Received files](#received-files-task-467)). |
| ACP harness | `backendId` other than `hotline` | Hotline Agent | Trust in that harness: its process, tools, configuration and permission policy are its own, outside Hotline's sandbox. Hotline's file callbacks for it stay in the workspace and its granted folders whatever its saved `reach` or advertised mode says. Its runtime mode is shown as *Externally managed*. |

Reach, gateway, collaboration, background work, extra folders and the
computer are independent axes. Changing one never changes another; in particular
`machine` reach grants no gateway server, and neither ACP mode nor a
computer counts as `machine` reach for collaboration.

## What a started program is given

A program the desk starts (an agent, a teammate's command at either reach, a
tool server, a sign-in, a browser) is given its standard streams and nothing
else the desk has open. The desk's listeners matter most: a program holding
the door's could take a connection the window or the phone meant for the desk,
and the token it opens with. macOS makes a socket and marks it close-on-exec
in two calls, so before this a program started between them kept it for life.

- **Default:** nothing above standard error. No setting widens it, and no
  grant is involved.
- **Enforcement:** `hotline_support::process`, which makes every command: the
  first thing the forked child does is mark each descriptor above 2
  close-on-exec (`close_range` on Linux; on macOS those the kernel lists for
  the process; by number, to at most 65,536, where neither answers).
  `clippy.toml` refuses any other way to make a command. A sign-in runs on a
  terminal `portable-pty` starts, which closes its own.
- **Handed over on purpose**, by a `pre_exec` that runs after the marking: the
  browser helper's pipe at 3, a cookie read's two pipes at 3 and 4, and the
  file bubblewrap reads a confined command's secrets from.
- **Tests**, each with a listener open in the desk and not close-on-exec:
  `hotline-support/src/process.rs`
  `a_program_is_given_no_open_connection`,
  `a_descriptor_handed_over_on_purpose_is_kept_and_no_other`,
  `each_way_of_marking_works_alone`;
  `hotline-tools/src/shell/tests.rs`
  `a_command_with_the_whole_machine_is_given_no_open_connection`,
  `a_confined_command_is_given_no_open_connection`;
  `hotline-mcp/src/lib.rs` `a_tool_server_is_given_no_open_connection`;
  `tests/acp_startup.rs`
  `a_stalled_agent_start_fails_visibly_and_holds_up_nobody_else`;
  `driver/auth.rs` `a_login_is_given_no_open_connection`;
  `browser/helper/tests.rs`
  `the_helper_is_given_its_pipe_and_no_other_connection`;
  `computer/cookies/devtools.rs`
  `the_browser_is_given_its_two_pipes_and_no_other_connection`.
- **Residual risk:** libraries that start programs themselves are outside it:
  the app opening a file or a link through the system's opener, and the app
  starting itself again after an update or a restored backup. Each runs a
  program of the system's or Hotline's own, never a teammate's. Windows is unchanged: a socket there is
  made not inheritable in the call that opens it.

## Extra folders

- **Default and old records:** `folders` absent is none, and every record
  from before the field has none. No older reach, mount or path is turned
  into a folder grant.
- **Grant source:** the person, through `persona.create` and
  `persona.update` at the desk or an owner seat. No agent tool sets it, and
  the phone's narrow commands cannot name it. `wire/commands.rs`
  `checked_folders` checks each path and stores the directory it resolves
  to, before anything is revoked or written.
- **Enforcement:** `tools::Workspace` opens each granted folder as its own
  cap-std `Dir` and resolves an absolute path in it inside that handle, so
  `..` and symlinks cannot leave it; a write, edit, create or ACP write in a
  read-only one is refused before anything (even a parent directory) is
  made. A folder whose name no longer resolves to the stored directory is
  not opened. The confined shell gets the same list: Seatbelt `subpath`
  rules with or without `file-write*`, and bubblewrap `--ro-bind`/`--bind`
  before the workspace. Every handle carries the session's lease. The ACP
  callback workspace (`driver/acp/session.rs` `callback_workspace`) is built with the
  same folders. Windows offers no shell under workspace reach, as before;
  its file tools are held to the folders.
- **Revocation:** `folders` is a reattaching key, so a change invalidates
  the teammate's lease before the new record is written: every handle built
  with the old set refuses its next call, and the restarted session opens
  the new set. A computer records the folders it was made with
  (`HOTLINE_FOLDERS`) and is removed and made again at the next start when
  they differ, so a folder taken away is no longer mounted. A folder taken
  away or made read-only while the computer stays on also stops its
  running container before the change is answered, whether the teammate is
  running or not, so no process left in there keeps the old mount (see
  Policy change below).
- **What Hotline does not enforce:** whole-machine reach already opens
  everything, so its folders are advice in the preamble. An ACP harness is
  handed the folders as `additionalDirectories` when it advertises them, and
  what its own tools then reach is its own; ACP has no way to say a folder
  is read-only, so only Hotline's callbacks hold it to that.
- **Residual risk:** a writable folder is the agent's to change as much as
  its workspace is, including any secret in it; a read-only one can still
  be read whole and what is read can leave over the network. A workspace
  Hotline made, in its data directory, cannot be granted, so its
  `.hotline-home` stays its teammate's; a folder the person chose as two
  teammates' workspace is theirs to share. Remaking a computer when its folders change keeps
  its named volumes (home, store, scratch) on Docker and Podman, but Apple
  container keeps nothing but the rw layer, so its desktop starts over.
  A file already written before the change stays written.

## Accepted risks and known limits

These are the choices, so a change that "fixes" one of them is a product
decision for George, not a bug fix.

- **Network is on under every reach**, including localhost. Agents install
  things. The shell boundary is filesystem isolation, not network
  isolation: a local service can expose files or privileged actions of its
  own, and data the agent can legitimately read can leave.
- **A grant authorizes the grantee's own permissions.** A granted stdio MCP
  server, a computer, and an ACP harness each run with whatever the host
  gives them. Hotline states this in the ledger and the Reach card and does
  not pretend otherwise.
- **The workspace is the agent's**, along with `.hotline-home/` inside it and
  the private caches there. Teammates sharing a working directory share
  those. The folder itself stays the one the person chose (H-64), because
  every tool and the desk's own writers open it again by its path:
  - **Recorded identity.** When the person sets `cwd` or grants a folder,
    the desk records which directory it is (`cwdIdentity`, and `identity`
    on each grant), read from the open handle as `<volume>:<inode>`
    (`hotline-tools/src/identity.rs`). The volume part outlives a restart
    where the system keeps a name for the volume: macOS `uuid:` and the
    volume UUID from `fgetattrlist` (`snapshot:` for a volume mounted from
    a snapshot, which answers its source's UUID), or for a volume with
    none (devfs, a FAT disk whose serial is 0, some network shares)
    `mount:` and the file system and what it was mounted from (`fstatfs`);
    Linux `fsid:` and `f_fsid` on ext4, which folds its UUID into it,
    otherwise `dev:` and `st_dev` (btrfs mixes the device number into its
    `f_fsid`, and xfs derives it from that); Windows the volume serial
    number and file index from `GetFileInformationByHandle`. A client
    never sets either. Choosing the same folder again reads it anew.
  - **Across a restart.** `st_dev` is not kept across one: macOS numbers
    volumes as it mounts them, and Linux does for loop and device-mapper
    minors and every btrfs subvolume's anonymous device. The 0.50 betas
    recorded `dev:ino`, so a restart made every holder refuse the
    person's folder.
    A record in a form that does not outlive a restart (`dev:ino`, `dev:`,
    `mount:`) is rebound by a session start, and written as a new choice
    is, only when the directory there has the recorded inode and a
    confined teammate cannot have put it there: no confined teammate could
    replace it or a folder leading to it (the rule an unbound record is
    first bound by), or else it is on the volume of the nearest folder
    above it none could replace, so no link a teammate made led to another
    volume, and that volume never reuses an inode number (APFS) or the
    record's device still matches. Until then every other holder compares
    such a record as before, by the handle's device and inode, and a
    computer start on one whose inode still matches says to start the
    teammate first rather than to choose the folder again. A record
    that outlives a restart is never rebound. The confined shell's own
    check compares `dev:ino` from `stat` with the handle opened in the
    same boot, not the record. What this does not tell apart: two
    volumes with the same UUID or `f_fsid` mounted at once (a cloned
    disk), and two volumes without a UUID mounted from the same device
    node at different times; neither can be set up by a confined teammate,
    which can mount nothing. A volume that gives a removed directory's
    inode number to a new one (ext4, FAT; never APFS) leaves the weakness
    `dev:ino` always had there, and a rebind on one adds nothing to it.
  - **Checked on the handle.** Under workspace reach each holder compares
    the directory it actually opened, read from its own handle, with the
    record, and refuses another before it acts: the file tools
    and `send_file`, generated images and faces (`tools::Workspace`), the
    skills writer (`skills.rs` `open_skills`), the desk's skill listing
    and the preamble's index (`skills.rs` `read_workspace`,
    `computer_entry`), ACP callbacks and `AGENTS.md`. A granted folder that
    opens as another directory is left out of the tools. The confined
    shell checks, inside its sandbox and before it writes anything, that
    the root and each folder at the paths it was granted are still the
    directories its workspace handle opened, with the system `stat`, and
    runs nothing otherwise; under bubblewrap that is after the mounts are
    made, so it binds them. A session start refuses a changed workspace,
    or a granted folder that is now a link or another directory, before
    anything is written (`session/workspace_root.rs`).
  - **The computer.** Its runtime binds the workspace and folders by path,
    so its start compares each path's directory just before (a workspace
    not bound yet is not mounted until the teammate has started once), and
    a computer is not made or started at all while a confined teammate
    could replace the workspace, a granted folder, or a folder leading to
    one: the teammate's own writable folder holding its workspace, or
    another workspace-reach teammate's workspace or writable folder
    (`overlapping_roots`). Folders are compared by directory identity, not
    by spelling, so another spelling of the same folder (a case-insensitive
    volume, a link) is caught, and a folder whose identity cannot be read
    counts as replaceable. A teammate refused one starts without it and is
    told why.
  - **Links.** A working directory that is itself a link is refused under
    workspace reach (`tools::linked_root`), by ACP callbacks and
    `AGENTS.md` too; one the person chooses is kept as the folder it leads
    to. Folders above it may be links, as the person laid them out. Only
    a teammate given the whole machine keeps following a linked root.
  - **Binding at a start.** A bound workspace that is missing, unreadable
    or another directory stops the start before anything is made, and the
    person chooses it again; it is never made again in its place. A
    workspace or grant without an identity (a record from before the
    field, or a new teammate whose folder is not made yet) is bound at its
    first start only when no confined teammate could replace it or any
    folder leading to it: no directory holding a step of its path, as
    spelled or as resolved, is or lies inside a workspace-reach teammate's
    workspace or writable grant, compared by identity. That is decided
    conservatively, without crediting the Seatbelt and bubblewrap
    protections, so a folder inside such a folder is always chosen again.
    Only then is a missing workspace made. An older grant that is now a
    link refuses the start until the person grants it again. The binding
    runs under the policy lock, reads the latest record there, and writes
    the identity to the record before the session goes on; a newer choice
    of the same path made meanwhile is what the session uses, and a
    session that would reach further than the record now allows (a folder
    taken away or made read-only, whole-machine reach narrowed while it
    waited) does not start, while a thread's own narrower access stays as
    it is. Ancestry that cannot be read (a folder there but unreadable, an
    area whose identity cannot be read) counts as replaceable, never as
    safe; only a step that is not there at all holds nothing. This keeps
    every existing teammate whose folders no confined teammate can reach
    starting on upgrade; requiring every older record to be chosen again
    instead is George's call.
  - **The platform layer.** On macOS the Seatbelt profile denies removing,
    renaming or replacing the workspace, a writable folder, or any folder
    above one (`file-write-unlink` and `file-write-create` on each literal
    path), and Seatbelt checks the path a name resolves to, so a link put
    above a granted path by another teammate opens nothing. bubblewrap
    binds the workspace as a mount point on a read-only root; a folder
    above it inside a writable granted folder can still be renamed there,
    which the identity checks then refuse.
  - **Residual risk.** A workspace deleted and made again at its path by
    the person or a tool (a fresh clone) is another directory, so the
    teammate is refused until the folder is chosen again (the desk's
    folder picker saves the same folder chosen again for this). On macOS a
    real directory another teammate moves into place above a granted path
    after the shell's check is reached by that shell; it holds only what
    that teammate could already write.
- **Dispatched side effects survive revocation.** Revocation refuses the
  next call; it cannot recall a remote tool call already in flight or undo
  a file already written.
- **Platform differences.** Linux has mount, PID and IPC namespaces but
  shares the host's network namespace, so the shell has the network and,
  with it, the host's abstract Unix sockets, which have no file to leave
  unmounted: an X11 display (`@/tmp/.X11-unix/X0`, open without a cookie
  where the server trusts its own user, as GNOME's Xwayland does), a D-Bus
  bus `dbus-launch` started on one, and through that the Secret Service.
  From Linux 6.12 (Landlock ABI 6) the launcher puts bubblewrap in a
  Landlock domain scoped against abstract sockets bound outside it, so a
  connection to one is refused (`EPERM`) while TCP and the sockets the
  command binds itself work; the shell's description says which applies.
  On an older kernel (Ubuntu 22.04's 5.15 and 24.04's 6.8 without the HWE
  kernel) nothing closes them: seccomp cannot read the address `connect`
  is given, refusing every `AF_UNIX` socket would break the command's own,
  and a private network namespace would need pasta or slirp4netns, which a
  desk cannot count on. Path sockets stay unreachable on every kernel:
  `/run`, `XDG_RUNTIME_DIR` and the host's `/tmp` (with `.X11-unix`) are
  not mounted, and the session's addresses (`DISPLAY`, `WAYLAND_DISPLAY`,
  `XAUTHORITY`, `DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR`) are cleared
  with the rest of the environment. The host's loopback TCP services stay
  reachable on Linux and macOS alike. macOS
  has default-deny Seatbelt with an enforcement probe (run until it first passes in a process and then reused; each command still runs under the sandbox and fails closed), private `TMPDIR`,
  and denied AppleEvents, LaunchServices, launchd and Unix control sockets,
  but no namespaces: root directory names and ancestor metadata can remain
  visible, and programs that hardcode `/tmp` fail. Seatbelt's CLI is
  deprecated and its policy language undocumented; the probe fails closed
  if enforcement stops, which is protection against silent breakage, not a
  compatibility guarantee. Windows has no confinement Hotline can ship, so the
  confined shell is not offered there. No platform has resource limits or
  syscall filtering on the shell.
- **A served desk's secrets are files.** `hotline serve --store file`
  keeps provider keys, stored secrets and the Remote identity as 0600 files
  under `<data>/secrets/` (0700), because a server has no session bus and no
  unlocked Secret Service. It is chosen by the operator on the command line
  and recorded in the room (`store.json`); nothing falls back to it from the
  native store, and a desk started on the other store refuses the room
  instead of starting empty. There is no encryption layer of its own: a key
  handed in by systemd (`LoadCredentialEncrypted=`) would protect only these
  files. ChatGPT and Copilot login tokens use this same selected backend
  (see [ChatGPT and Copilot sign-ins](#chatgpt-and-copilot-sign-ins)). What
  protects them is the service account and the disk. Root on the machine, or a copy
  of its disk, snapshots or backups, reads every one: encrypt the volume and
  its backups (`docs/serve.md`).
- **The person is asked nothing at call time.** There are no approval cards
  for Hotline Agent's tools and no per-path ACLs. A capability is standing or
  it is absent.
- **A whole-machine teammate is trusted as the person is.** Grants bind only
  teammates whose tools stay behind Hotline's wall: workspace reach on
  Hotline Agent. A teammate with whole-machine reach, or any harness that
  runs its own shell (an ACP harness, whatever its saved reach), can read and
  write the desk's own files under the data directory, so nothing Hotline
  records there binds it: it can read another teammate's inbox and threads on
  disk, write itself an Always for a colleague, add or widen an inbound
  source, and on a served desk read the local door's token. The collaboration,
  inbound and folder grants, the first-contact card and the brake hold for
  what it asks through Hotline's tools, not for what it does to the files.
  Give that reach only to a teammate you would trust with the desk itself.
- **A colleague's item acts with the receiver's reach.** An item is data,
  fenced and labelled as its sender's words, but a receiver that takes it
  into work does that work with everything the receiver can reach: a
  workspace teammate that read a hostile page can ask a whole-machine
  teammate to act, and the card such a request up in access raises, each
  time unless the person chose Always, is the only gate, as it is for a
  request to a teammate on another agent, whose reach Hotline cannot see
  and so always asks about unless the sender has the whole machine; between
  equals there is none, and a teammate signed in to a site or given a secret but
  not the whole machine counts as its peers' equal. Only the
  person's own lines carry the person's authority, and teammates are told
  so; that is guidance to the model, not enforcement.
- **A quiet turn does real work unseen.** A turn the inbox starts, or one
  work coming back starts or carries on after the reply
  ([sessions.md](sessions.md#a-quiet-return)), keeps
  every tool the teammate has, and Hotline Agent has no per-action cards, so
  shell, files, browser and network run without the person's attention. Its
  trail is kept on the tape and in the work pane (for a turn that posted,
  the Inbox section of the path its post's time opens), but a turn that
  posted nothing draws nothing in the chat, so nothing points the person
  at it. What it puts in front of the person (a post, a file, a card,
  a job) says which colleague's message prompted it, in one line, when one
  item alone woke the turn; a turn several woke
  names none, and the browser's own cards never do (`docs/design/agent-inbox.md`, What a
  colleague's message prompted).
- **Cost has no desk-wide ceiling.** The brake is twelve items and replies
  per pair, counted afresh when the person says Keep going, or writes to
  either teammate, in any of its threads, while the two are not paused.
  Each teammate's main conversation may begin the person's
  `quietTurnsPerHour` quiet turns an hour (20 by default) before it is
  paused with a card, but nothing limits a teammate's work threads, its
  jobs or the desk as a whole, the count starts afresh when the desk
  restarts, and the Chat budget meters only turns on a model billed per
  token; a harness on its own account is not counted.
- **A received file is read-only only behind Hotline's wall.** A file a
  colleague or an inbound source sends lands outside the receiver's working
  directory, in its received folder on the desk, granted it read-only
  ([Received files](#received-files-task-467)). That holds for Hotline
  Agent under workspace reach and for Hotline's ACP file callbacks. It does
  not protect a receiver with whole-machine reach or a harness's own tools,
  which can change or move the file, or copy it into the project, as they
  can anything; nor against something outside Hotline, or such a teammate,
  writing into the received folder or the inbox's files on disk. A
  whole-machine sender can still send anything it can read, and a receiver
  that copies a file into its project brings whatever it holds there.
  George's caveat on decision-47, kept for a later pass.

## Voice calls

Desk and direct teammate calls use the existing owner/local desk seat; a
companion cannot start, upload audio or device text to, or subscribe to either
kind of call.
The core validates a target against the living roster before replacing a
call, and rejects a changed target on a reused call ID. Direct messages use
`Room.start`/`Room.prompt`, so the existing harness, chapter, workspace,
capability lease and revocation checks remain the enforcement points.
Direct-call readiness depends on speech and budget, independently of the desk
dispatcher; advertising it does not widen the owner/local desk seat.

Voice origin is assigned by the core, carried in opaque user event IDs, and
restored when queued input runs or the driver accepts steering. Ordinary
wire prompt parameters cannot claim it. Only committed agent messages from
the chosen persona and current call turn can enter a direct call; tool
narration remains thoughts. Holding, interrupting and disconnecting cancel
speech and unfinished input, while accepted teammate work retains the
ordinary session lifecycle. No action runs on a partial transcript.

Negotiated `inputMode: "text"` accepts one finalized `voice.text` transcript
instead of remote STT. It uses the same owner-seat handler, connection-bound
call, increasing utterance sequence, unfinished-turn gate, cancellation tokens,
internal origin and existing session grants as audio. The core rejects blank
text, more than 8,000 characters/32,000 UTF-8 bytes, duplicate commits and input
from the wrong mode before dispatch. Text carries no caller-supplied origin,
new agent tools or authority. It requires output configuration only, reserves
no remote STT spend, and retains the Chat and Voice budget gates for a desk
call's billed call assistant and paid speech. A direct call's text is a turn
of the teammate's session with the session's own grants; the contract added
after the words is text, not authority.

Live PCM is negotiated, ordered and capped at 20 seconds/640,000 bytes,
with 32 KiB frames, bounded queues and deadlines. Provider keys stay on the
desk. Paid xAI speech requires an API key; the separate explicit Grok
subscription choice requires its stored login and never uses a paid speech
fallback. Both output paths check fallback credential revocation before use.

A voice front (ADR 0004) fronts calls by default when the vault holds a
login or key that can run one: Grok Voice on a Grok login or xAI key, or GPT
Realtime on an OpenAI API key, or GPT-Live on the ChatGPT sign-in, when the
owner picks one in Settings (the call's audio then goes to OpenAI; for
GPT-Live the login's bearer goes to `chatgpt.com` to create the call and to
`api.openai.com` for its sideband, as the Codex app sends it, and the call's
media is a WebRTC peer the desk opens with host candidates only). Turn by
turn turns it off, and a client asks for it per call. The Grok login is
only ever sent to xAI's voice origin, and GPT Realtime refuses it. GPT-Live
uses client delegation; each delegated request goes through the same handler
and the same gates as the other fronts' tool calls. `HOTLINE_VOICE_DUMP` is a
debug-build-only aid that saves a GPT-Live call's speech from the teammate to
WAV files in the directory it names (a directory it creates is 0700, each
file 0600 on unix); it is compiled out of release builds, which never read the
variable.

A live call is a layer on the teammate's main conversation (ADR 0008). The
front holds read-only lookups and four work tools: `tell_teammate` (the
person's words into the main conversation, through the door a typed line
uses), `start_helper` (a helper work thread of the teammate's own, with the
reach any work thread of that teammate has: its tools, grants, MCP servers
and harness sandbox, nothing more), `stop` and `check_work`. The front has no
direct posting or raw MCP tools. What bounds a front that has been talked
into something by text it read:

- **Fresh words.** `tell_teammate` and `start_helper` start work, and `stop`
  stops it, only on the person's fresh words. This is one rule for every
  front, written once in `hotline-voice`'s `front.rs` (`Words`). Words are
  fresh when they are:
  - *of the person's latest turn*: a turn with no words (noise, a failed
    transcript, or on Gemini Live a turn whose words did not come within
    1.5 s) asked for nothing, so the words before it start nothing, unless a
    dictation is still open; work held for that turn's transcript is
    refused when the turn ends without one;
  - *recent*: heard at most 120 s ago (`FRESH_FOR`);
  - *not used up*: a card that took them as its answer uses them up, and
    so does any line given to the voice to say (a result, a card, the
    desk's fixed lines such as "We're back on the same call." and a
    notice).

  A line given while the reply to the person's words is under way (they
  were heard and no reply has ended since) uses them up when that reply
  ends, so that reply can still hand over what the person asked. A line
  given at any other time uses them up at once. Either way the line stays
  owed across words heard after it: the next reply to end uses those up
  too, since that reply or the next one says the line. This covers Gemini
  Live, which holds a line until the person has finished talking. Words
  never outlast an owed line by more than 15 s (`REPLY_WINDOW`) past the
  later of the line and the words. A reply that ended before the words were
  heard (a late transcript) was not the reply to them, so a line given then
  uses them up at once. A lost connection ends the reply under way.
  A refusal writes nothing and leaves the exchange brakes as they were; only
  admitted work counts as the person having spoken. One utterance may start
  several pieces of work. Residuals: a lookup's result, or a line given
  during the reply to the person's words, reaches that reply with the words
  still fresh, for at most 15 s; the fenced, clipped reading bounds what it
  can add. On GPT-Live, whether a reply under way can act on a quiet context
  append is not known.
- **Quoted brief.** The brief quotes the person's words. The front's own
  reading of them follows, scrubbed, clipped to 600 characters and fenced as
  `hotline_call_reading`, under a rule (in the call instruction and every
  helper's note) that it may say what was pointed at but cannot add an
  action, recipient or destination without asking the person.
- **Stop gate.** `stop` acts only when the person's fresh words ask to stop
  (stop, cancel, never mind and the like), on every front. It reaches the
  main conversation's turn and the helpers a call started, by whole id or an
  unambiguous piece of at least 8 characters; never a thread opened at the
  desk or one a colleague handed over.
- **Said or pushed.** A result posted while the call can say it is posted
  quiet and queued for the call. If the voice is reconnecting when it is
  posted, or the call ends or holds before the whole result is said, the post
  is made loud and pushed as any other post. A result never goes unseen.
  On a front, "said" means handed whole to the call's voice, not heard: the
  desk counts the result said once the provider has the whole line, before
  it has spoken it, and Gemini Live may still be holding it for a quiet
  moment. A hang-up in those seconds leaves the post quiet in the main chat,
  with no push. No provider reports which reply spoke which line, so the
  desk cannot wait for that reply's end instead.
- **Gemini Live's connection.** The key goes in a header over `wss` only;
  a plain `ws` address is taken only by the tests' own server. A tool call
  is delivered to the desk once per call id, across a resumed connection
  too, and a resumed connection keeps the calls still waiting for their
  result. A fresh session is told which calls the old one left waiting, so
  it does not make them again.

Reads are bound to the call thread and the teammate's current capability
lease. `validate_call_thread` checks ownership and lifecycle before work or
cancellation; work refuses a held or non-live call, and hold, hang-up and
Stop withdraw work not yet admitted. Hanging up closes the voice socket but
leaves accepted work running; a work thread whose helpers still run is held
past its last turn for at most the normal side idle (3 hours), then parked
with a notice naming what that ended, in the thread and, for a helper a call
started, in one quiet line in the main chat. The front's starting prompt is
a scrubbed, budgeted slice of the DM and identity, never credentials. Mid-call
instruction updates add bounded scrubbed speech, interruption notices,
running work and confirmed posts from the same call. Speech-to-speech audio
cannot be filtered before it is heard: the identity prompt, tool framing and
opt-in live scripted-front regression deck enforce phrasing, rather than a
runtime audio filter. Budget exhaustion or a revoked login ends the front
visibly. Residual risk: text the front reads inside the person's own turn
can still shape what it hands over within those bounds, and the front can
misinterpret a request; its recorded words and tool calls permit review. ACP
harness tools retain their existing sandbox boundary. Draft-versus-send
intent is a model instruction; it does not grant new capability.

Proofs: `wire::tests::voice_is_owner_only_through_the_real_handler`, the
headless `tests/voice/direct.rs::device_text_uses_the_call_thread_and_preserves_its_spoken_reply`,
`tests/voice/front.rs::a_front_call_works_in_the_main_conversation_and_says_its_spoken_line`,
the call-layer gates in `tests/call_threads/helpers.rs`
(`work_starts_only_on_words_the_person_said_since_the_last_line_given_to_say`,
`one_request_starts_two_helpers`,
`a_stop_on_a_call_needs_the_persons_stop_words_and_reaches_only_the_calls_work`),
`session::sides::tests::a_stop_from_a_call_reaches_only_the_helpers_a_call_started`,
`voice::room::tests::front_turns::a_result_waiting_behind_the_fronts_sentence_is_pushed_when_the_call_ends_or_holds`,
direct-call and dispatcher-unavailable readiness tests, and the finalized-text
replay, pending, mode, bounds, budget, STT-accounting, direct origin, live commit,
cancellation and streaming failure tests in `voice::room::tests` and
`session::tests`. Provider adapter tests use local HTTP/WebSocket fixtures;
live provider and iPhone compatibility still require device verification.

## The desk's own speech models

The desk can hear with a speech model on its own machine (`voice.md`, Hearing
on the desk). It is an operator action on the desk, not a capability of any
teammate: no tool, prompt or driver path reaches it, and it hears only audio
the owner's own clients send to calls and to `voice.transcribe`.

- **Default.** Nothing is installed, offered or loaded. A room from before
  the models has none.
- **Grant source.** The owner's `voice.model_install`, over the local desk or
  an owner seat. `voice.models`, `voice.model_install`, `voice.model_cancel`,
  `voice.model_remove` and `voice.transcribe` are absent from the companion
  allowlist in `wire::Seat::permits`, so a phone companion is refused all of
  them; no agent tool names them.
- **Enforcement.** The core downloads only the archives in its catalogue,
  each pinned by size and SHA-256 in `hotline-voice`'s `speech/local/install.rs`; an archive is hashed
  as it arrives and deleted unread unless it matches. Only the four file
  names a model is made of are taken from it, into a directory of Hotline's
  choosing, so no path, link or extra entry in an archive chooses where a
  byte lands. A model appears by renaming a complete directory into place.
  Before a model's first load in a run each file is hashed against what was
  recorded when it was unpacked, because the engine's C++ exceptions cannot
  be caught and a damaged file would stop the desk; audio under a tenth of a
  second, which also throws, never reaches it.
- **What it changes for spending.** Its price is zero and `voice.transcribe`
  asks no budget, so a zero limit never stops it and it never spends.
- **Residual risk.** The pin trusts what NVIDIA trained and sherpa-onnx
  converted on the day it was pinned; a model is data that onnxruntime
  parses, so a hostile one could attack the parser, which is why only pinned
  archives are fetched. The engine's static library comes from that
  project's GitHub release for the exact crate version in `Cargo.lock`:
  `scripts/fetch-speech-engine` keeps the archive only if it matches its
  SHA-256 in `scripts/speech-engine.sha256`, and the build links only what
  that script left in `.speech-engine`, never downloading one itself. The
  build script comes from an upstream commit (the `[patch.crates-io]` in
  `Cargo.toml`) until a sherpa-onnx release builds with ZIP 9. Anyone who can write the data directory can replace a
  model's files and its record together, as they can every other file there.
  Audio sent to `voice.transcribe` is decoded in the desk's process, AAC by
  symphonia, which is pure Rust.

Proofs: `wire::tests::the_desks_speech_models_are_the_owners_through_the_real_handler`;
the headless `tests/local_speech.rs::a_model_is_downloaded_verified_unpacked_offered_and_removed_only_when_the_owner_asks`;
`hotline-voice`'s `speech::local::tests` for what counts as installed, a damaged model
refused before loading and a click heard as nothing; `hotline-room`'s `voice::ledger::tests::the_desks_own_hearing_costs_nothing_batch_or_live`.
`a_real_model_installs_and_hears_what_was_said` runs a real model with
`--ignored` when `HOTLINE_TEST_SPEECH_MODEL` names one.

## Generated images (BRO-174)

`generate_image` is available to teammate sessions on Hotline Agent and ACP,
not to their subagent runs. It uses only providers already connected by the
owner; no key or provider response body appears in the result or a failure.
`settings.images`, `settings.spending`, `images.status` and `capabilities.options` require the local
desk or owner seat. Companion status requests are refused before dispatch.

Reference files use the same cap-std workspace handle and current capability
lease as the file tools. Workspace reach refuses traversal and escaping
symlinks; machine reach can read elsewhere. Output always lands inside the
teammate's workspace, even with machine reach, using create-only publication
so an existing file or symlink is never overwritten. The kept conversation
copy uses `send_file`'s posting and readback path, and the `post_to_chat`
gate it shares on a job's turn; generated
PNG, JPEG, WebP and SVG bypass photo-to-JPEG normalization, preserve alpha
and are limited to 2048 pixels on their longer edge. Decoding and reference
reads have byte and allocation ceilings.

Each dollar-billed provider attempt reserves its estimate durably before the request,
including the single fallback. A successful result settles its reported
cost, or the estimate if absent. Provider 400–499 refusals settle at zero;
timeouts, server failures, malformed responses and cancelled requests retain
their estimates, because they cannot prove the provider did no paid work.
The minimal ledger lives at `<data>/spending.json`, under the room's one
writer, with UTC day/month caps and atomic replacement. Corrupt saved caps
or a corrupt, missing-after-use, unreadable or unwritable ledger block
spending rather than restore an empty budget. Reads and saves retry on the
next call after storage recovers; a bad ledger keeps refusing until repaired.
Failed settlements are retained and retried before admitting more spending;
once replacement succeeds they are not applied twice if directory sync fails.
A backward clock keeps the future ledger period and its higher totals instead
of resetting usage. The image ledger is held to the Images budget of
`settings.spending`; either of its limits at zero disables it, and no limit
is no limit. Reservation and settlement
IO, including fsync, run on blocking workers, not async runtime threads.
No room or ledger mutex stays held across generation. The capability lease
is checked again before fallback, output writing and conversation posting.

`session::generate::tests` drives the real Rig and MCP entry points against
a fake `ImageGen`, and the resolver/HTTP adapter against a connected mock
provider. It proves workspace/chat copies, accounting, denied budgets and
references, fallback reservation, disabled spending, excluded subagents and
revocation. `sent::generated::tests` proves format/alpha retention and size
limits; `spending::tests` proves durable, concurrent, fail-closed accounting.
The wire tests prove owner/desk status and companion refusals.

Subscription images (a Hotline ChatGPT sign-in, or a Grok sign-in) are the
resolver's first automatic choice, ahead of paid keys. A subscription falls
back only to another subscription, never to a paid API; a paid selection may
fall back to a subscription, which costs no dollars. The draw loop enforces
the same boundary: after a subscription attempt it stops at the first paid
generator. ChatGPT reuses Hotline's saved login and noninteractive Rig
refresh, never Codex CLI's credential directory; the image destination is
fixed to the ChatGPT Codex backend. Grok reuses Hotline's saved xAI device
login and its shared refresh lock, sending the bearer only to
`https://api.x.ai/v1`. HTTP redirects are disabled for both. Subscription
requests bypass dollar reservations without modifying the ledger and report
unknown monetary cost (`costUsd: null`, `billing: "subscription"`). Dollar
caps do not constrain subscription quota. The tool still validates settings,
checks reach and capability leases, and posts through the same file path.
The adapter rechecks the caller's lease after authentication refresh and
immediately before dispatch, so stopping the teammate during refresh sends
neither prompt nor references. Refresh timeouts report a retryable delay,
not an invalid login.
`imagegen::tests` proves the JSON request and the login's token and account
headers against localhost, and safe refusals; resolver tests prove subscriptions first and
no paid fallback. `session::generate::tests` proves subscription output and
unchanged dollar accounting even with disabled or exhausted budgets.
`imagegen::chatgpt::tests` covers revocation during refresh with a local HTTP
server, and the tool-handler tests prove that it leaves no file or chat post.
`wire::tests::chatgpt_images_status_is_automatic_without_checking_entitlement`
proves through the real handler that ChatGPT images are used automatically once
the person is signed in, and that a companion is denied. Status follows the
sign-in, not an entitlement check. Live compatibility is unverified;
the internal upstream endpoint can change or reject an account independently
of a successful sign-in. No automatic retry or paid fallback masks that failure.

Residual risk: dispatched provider work can finish and cost money after
revocation; it cannot be recalled. A reported price above its estimate is
recorded and blocks later work if over the cap, not retroactively prevented.
Unknown failed-request costs are estimates, not invoices. Failed settlements
stay in memory until storage recovers; restarting first retains only the
durably reserved estimate. Generated files
and chat copies share the existing retention policy; no automatic cleanup
is added. Voice will use the same spending interface when its branch is
integrated; it is not charged by this image-only branch yet.

## ChatGPT and Copilot sign-ins

The upgrade harness compiles `provider_fixture` under the core's dev-only
`test-support` feature. It can replace Anthropic's origin for one fixture key
and ChatGPT's model and sign-out origins for one fixture login directory
with a loopback HTTP server. This code is absent from normal builds, has no
wire or settings entry point, and keeps the real signing and vault paths in
the test.

Rig reads and writes a ChatGPT or GitHub Copilot sign-in only through a token
store the host hands it. Hotline's `LoginDirStore` (`providers/rig_login.rs`)
uses the vault's `CredentialFile`: tokens live in the OS credential store,
with a private reference in `vault/logins/<id>/`. A desk explicitly started
with `--store file` uses its file backend for these tokens too.

- **Default.** A person signed in stays signed in. The first read moves
  plaintext `auth.json` (ChatGPT) or `copilot.json` (Copilot) into the selected
  store, verifies every chunk, then atomically replaces the plaintext with a
  reference. Copilot's older `access-token` and `api-key.json` move directly
  into that store, field for field; both old files remain until the write
  succeeds. A keychain failure preserves the plaintext and refuses to use it
  as a fallback. New logins start with an empty directory and write their
  first record through the vault. No token is in the room stream, on the
  wire, in a contract type or a failure card.
- **Grant source.** The person's device sign-in on the desk, as before. A
  teammate is never handed a token: the core signs its model requests as
  they leave (`providers/outgoing.rs`), to the origin Rig addresses for that
  provider, with redirects disabled.
- **Enforcement points.** One authenticator per login directory serves turns,
  voice, image generation, discovery and the failure probe. Clients share a
  refresh and an in-memory token; the store's per-record lock coordinates
  other authenticators, including device sign-in. Only the two known record
  keys are accepted. The vault registers its configured backend by login
  root so every caller uses the same store. Credential reads, writes and
  deletes run under `spawn_blocking`; `CredentialFile` verifies chunks before
  swapping references. Abandoning or deleting a login deletes both records'
  chunks before removing the directory. `AuthError::Store` reaches the
  failure card as “Unlock your keychain”, including through Rig's HTTP error
  wrapper, rather than asking for a new sign-in.
  Revoke, delete and abandoned sign-in evict the shared authenticator;
  ChatGPT also calls Rig's `forget()`. The guarded `CredentialSource` checks
  the directory and room record before and after resolving a token, including
  on a retained Copilot transport's next request. Copilot has no `forget()`
  API: invalidation drops its authenticator from every retained guard.
  Local token reads and writes serialize with revoke/delete, so a refresh
  cannot restore a deleted record or save tokens for a revoked login.
  Deleting a ChatGPT login
  first revokes it locally, then calls Rig's `sign_out` with a ten-second
  bound, then removes it locally even if provider revocation failed. Deletes
  serialize per login; Rig revokes each stored refresh and access token once.
  Copilot has no provider revoke API for this sign-in; Settings offers
  “Revoke at GitHub” to open the person's GitHub applications settings.
- **Tests.** The sign-ins row of the [regression matrix](#the-regression-matrix),
  including `rig_vault_*` tests on an injected `MemoryStore` and a failing
  wrapper, plus `rig_revoke_*` tests for retained transports and deletion
  through the real wire handler against successful and failing revoke endpoints.
- **Residual risk.** An unread legacy login remains plaintext until first
  use; a failed migration deliberately preserves it. The explicit file
  backend remains owner-only plaintext. Native keychain prompts and access
  depend on the OS and application signing; George checks a signed-in macOS
  profile before release. A request already dispatched cannot be recalled.
  Failed or timed-out ChatGPT revocation may leave a provider token usable
  outside Hotline; Copilot access at GitHub lasts until the person revokes it
  there. Sign-out needs readable token storage to revoke at the provider;
  local storage failures still surface to the person. Older
  Hotline versions cannot read the references and require sign-in after a
  downgrade.

## Operator actions are not agent capabilities

Some things the person does from the desk are one-shot transfers, not standing
grants: attaching a file to a prompt, adding a mount, and importing a host
browser's cookies into a teammate's computer. They use the person's own
authority through the authenticated desk wire, are gated to owner or local desk authority, and
add nothing to what the agent may reach on its own. A companion phone attaches
only files it uploaded, named by id in `mobile.prompt` and resolved among that
phone's own uploads; `side.prompt` and `thread.prompt` naming a path on the
desk are refused it before any handler runs (`attaches_by_path` in
`wire/seat.rs`). They are not a call-time
approval prompt, which the standing-consent rule forbids, because the person
initiates them. Cookie asks below are a separate path: a teammate may ask,
and only the person's answer shares; the agent has no tool that selects or
accepts a source.

Sharing cookies with a teammate (`computer.cookies.lend` and its kin, see
[Shared cookies](#shared-cookies-epic-34)) is the sharpest case, so it is spelled
out. The agent has no tool that reads the host's browsers; these commands
require owner or local desk authority, and the phone's allowlist does not name
them, so the model cannot pull cookies whatever it is told. The person chooses
the site; the list they choose from carries site names, never a value. On a
share the site's cookies pass host → desk → the teammate's browser (its desk
browser's own storage, or its computer's saved login over the container's
authenticated loopback port) and never enter the tape, the model's input, the
room stream or a log. What the agent gains is a browser already signed in to a
site the person picked — the same exposure as the person signing in there by
hand, and the accepted risk of giving an agent a logged-in browser at all.
Expired cookies never leave the host. What was shared is recorded — site,
source, time and options, never a value — on the room stream, and listed in
the teammate's pane, where each share is taken back with Remove: the desk
browser drops every cookie on the site, and the computer is named the exact
domains at its bearer-guarded `DELETE /logins/{name}`.

### Image readback is a copy of the person's transfer

The desk and paired phone may read user image attachments through `file.read`,
by living teammate, message id and original attachment index. This adds no agent
tool or grant and does not itself accept a source path. `session.prompt`
is available to owners and the local desk; `mobile.prompt` still resolves only completed device-scoped
uploads. The shared session funnel captures recognized PNG/JPEG/GIF/WebP bytes
at send time, without transcoding, into a per-message, per-index copy. Readback
checks the user event and image kind and only opens that copy, with the same
25 MiB file / 512 KiB decoded chunk bounds as teammate readback. Non-image user
attachments are not readable, regardless of their filename or declared MIME.

Old events have no trusted send-time copy and are refused, not validated against
a guessed mtime or their optional size. Missing or failed copies likewise never
fall back to a source path. Original paths and agent input retain their existing
semantics; this protects phone readback, not the bytes an agent later opens.
As with teammate kept files, the data directory is trusted: an actor able to
rewrite retained files or their parent directories is not confined by this
feature. Source size/mtime checks detect ordinary concurrent edits during
capture, not malicious edits which restore timestamps. There is no total
retained-image budget or cleanup, so repeated messages consume additional disk.

### A computer capture is read as a sent file is

A capture a teammate's computer tool returns is kept byte for byte under
`files/<teammate>/<line id>/capture.<png|jpg|webp>`, beside the files the
teammate sent, and its `computer_frame` line carries a JPEG thumbnail at most
330 px on its longer side and `whole` (type, bytes, pixels) in place of the
capture. The window reads the capture with `file.read`, by the teammate and
the line's id, through the same handler as a sent file: the same seats (the
desk, an owner, the phone; never a linked desk's frame), the teammate a
living or archived one, the id one path component of a UUID's characters,
the copy a regular file and never a link, 25 MiB and 512 KiB parts. No
command, tool or grant is added, and nothing an agent holds can read one.

Who reads a capture is who reads its line. A capture is kept only for a line
on the teammate's own conversation, a work thread, a run or a job's thread,
all of which a phone reads with that teammate's tape; one taken on a call's
thread (no phone reads it) or a pair's (two teammates share it) is written
whole in its line, as before. The id is a fresh v4 UUID, which only the line
names. A capture that is no picture the desk reads, is over the cap, or
cannot be written is also written whole: none is lost for want of a file.
Kept captures share the sent files' retention: deleting a teammate puts them
out of `file.read`'s reach and leaves them on disk; a backup carries them; a
move between desks carries no frame line and no capture.

## Secrets a teammate uses without seeing

The operator keeps three kinds of secret in the vault, each under a name.
A variable — a GitHub PAT, an npm token, a Stripe test key — is a value
that becomes an environment variable: `secrets.set {name, value}`. A
variable may be "Used with" a service: GitHub, OpenAI, Anthropic, or Other
with an `https` host the person names, from
`crates/hotline-core/src/vault/services.json`, which gives the origins, the
header and its schemes, and a short list of paths that mint keys (none for
Other). A key's start suggests one in the window and the person confirms it
by storing; it is metadata in the sidecar, set by `secrets.set {usedWith}`
or `secrets.used_with.set` without the value being read, and a new value
keeps it. A login
is one or more sites, a username, a password and optionally a TOTP seed:
`secrets.login.set`. A passkey is a WebAuthn credential of the teammate's
own, which is never sent in but made (below). Every record is written to
the OS credential store (macOS Keychain, Windows Credential Manager, Linux
Secret Service, the same opaque-reference records as provider keys; no
plaintext fallback), beside a private sidecar that says only what the
record is for — kind, sites, username, whether there is a seed; site and
user name for a passkey — so `secrets.list` answers that without opening
the keychain. No reply, room event or subscription carries a password, seed or private
key: the store is write-only from the window. These management commands
require owner or local desk authority. The bounded
`secrets.capture.answer` flow below also allows the phone seat.

A teammate gets a secret only by the operator ticking its name on that
teammate, a standing choice like a folder, nothing pre-ticked. The grant is
the teammate's, not its computer's: whichever shell and browser it has uses
the one list, and a record from before kept it as `computer.secrets`, which
is read as the teammate's. Each grant in `secretGrants` is readable or
protected, and may name where it goes (`on`: its computer, its desk shell);
`secrets` holds the names in step, for a client from before. A readable
grant is today's grant said plainly: the pane labels it "Readable by this
teammate's programs", and the teammate's programs can read the value. A
variable with no "Used with" can only be granted readable, and the pane asks
before it is; a login or a passkey is never granted readable. The pane says
"Readable by this teammate's programs", and asks before the tick, wherever
the value reaches the teammate's programs whatever the grant says: a key used
with Other, whose replies no reviewed rule checks; a login or passkey for a
site on this machine (`localhost`, `*.localhost`, 127.0.0.0/8, `::1`) and a
cookie share for one, since a program of the teammate's own can serve that
site; and a login or passkey given to a computer that has not shown, at its
last handing over, that it runs its programs apart from what it is handed
(legacy, needing an update, or not yet asked). For that last, the list first
says: "Granting a secret to this computer trusts the teammate and its
programs: they can read and send out granted variables, passwords, sign-in
codes and sessions, and can use a granted passkey to sign in." The pane makes
no other promise about a secret: it says where a key is used, and that a
login is typed only on its sites (`ui/tests/teammate-secrets.test.tsx`,
`secret-use.test.tsx`, `cookie-lends.test.tsx`). At upgrade
every granted variable became readable, so it is handed over where it was
before. A teammate that runs as the person — whole-machine reach, or any ACP
harness — can read the desk's data and reach the container runtime, its own
computer included, so every key it is granted is readable and every grant on
it carries the label; a key granted to it protected (from before it ran so) is
never handed over (`session/grants.rs`). A grant with no `on` is its
computer's: every grant made before the desk shell took secrets stays
there, and none reaches the desk shell until the person names it there
(`SecretGrant::reaches`). With a computer the pane offers Computer and Shell
for a variable; with none, a variable ticked goes to the desk shell, and a
login or passkey to the desk browser.

On the desk shell (`session/desk_shell.rs`), a readable variable is in the
environment of each command the teammate's shell runs, confined or whole
machine, and of an ACP harness when it starts. A key granted protected
reaches only a confined Hotline Agent shell. Each command gets a stand-in
for it, made for that command, and `HTTPS_PROXY` naming a proxy user and
password of its own on the desk's key proxy on `127.0.0.1`
(`crates/hotline-core/src/keyproxy`, the computer's proxy with run users
added); the proxy's CA is added, inside the sandbox, to the bundle the
common clients read (`SSL_CERT_FILE`, `CURL_CA_BUNDLE`, `GIT_SSL_CAINFO`,
`REQUESTS_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS`, `NIX_SSL_CERT_FILE`), and Node
is told to use the proxy. The proxy refuses a connection without a live
run's credential and tunnels, unread, every host it holds no key of that
run's teammate for. For a key's origin it ends TLS with a leaf from a CA
made when it started, whose key never leaves the process, and opens the
upstream itself, which must prove its name against the web roots compiled
into the binary before anything is added. The value goes only in the key's
header, under one of its schemes, in place of that run's own stand-in;
another run's stand-in, another teammate's included, stays a string. It
follows no redirect, writes the stand-in back over the value in replies,
and refuses a request carrying the key to the service's key-minting paths:
the routes that make or list keys, add an SSH, GPG or deploy key, mint an
installation, runner or ephemeral token, or read and write a store of
secrets (`vault/services.json`). That list is read from the service's
definition by its id each time the key is handed on, never from what the
vault kept when it was stored, so a list made longer reaches every key
stored before it; it covers the computer's own shorter built-in list
(`vault/services.rs` `the_desks_lists_cover_the_computers_built_in_one`).
The desk shell's proxy refuses its built-in list whatever the desk sends,
and the desk's list only adds to it (`keyproxy/tests.rs`
`the_desks_refuse_list_adds_to_the_built_in_one`).
A command's stand-ins and proxy user end with it. The grants are read from
the vault when the teammate's session starts and again whenever a grant or
a stored value changes, so a revoked key's stand-ins stop working at once,
in commands still running too; a readable value already in a running
command stays there. A teammate that runs as the person is never handed a
protected key on the desk either (`session/desk_shell/tests.rs`,
`keyproxy/tests.rs`). What remains: a client that ignores the proxy sends
the stand-in and fails; one with its own roots (Go on macOS, `gh` among
them, verifies with the system keychain) fails TLS to the key's origin, and
neither gets the key. No value, stand-in or proxy password is on a command
line another account could list: on macOS they are `env`'s arguments only
until it starts the shell, and on Linux bubblewrap reads them from a private
unlinked file it is handed open (`--args`).

`persona.update` changes the grants from the desk (an older
client's names are settled into grants, a plain variable readable);
answering a credential card also ticks its one key for its bound requester. At every grant — session start, reattach, and whenever a stored
value is replaced or deleted — the desk reads the granted values from the
vault and hands the computer the whole set through `PUT /secrets` on its
authenticated loopback port, bearer in a header. A stopped computer is
handed nothing until its next start, which hands it the current set. The
container keeps the set in memory and puts it in the environment of every
job the agent starts through `shell` or `files run` — above the workspace's
saved environment, under the agent's own explicit `env` — and of no
preparation job, because what preparation captures is written into the
workspace. It redacts every value from every tool result at the one point
all its tools pass through, as `[redacted NAME]`, in the spelling JSON
gives a value too. `/secrets` is PUT-only; there is no route that returns
a value, because the bearer is the container's door key and not a secret:
a job no longer inherits it, but anything running in the container can
still read its service's environment, so holding the bearer must never be
worth a value. The agent is told the names and kinds, in the preamble and
by `state info`, and told it will never see a value.

What a computer is handed depends on what it proves it is. Before every
handing over the desk asks `GET /capabilities` with a fresh nonce. A
computer that says it runs split (0.13 and later, booted with the flags
only that release is made with) and proves it is protected, and takes
every grant: a readable variable as readable, a key granted protected with
its "Used with" and a stand-in's shape, logins and passkeys, a login or
passkey for a site on the computer itself marked `readable` (the person
was told so at the tick, and the computer types or signs with one there
only if it is). The proof is v2, the answer's `protected.v`. A v1 claim of
split (0.13.0-rc.2 and before), an `attest` that is the HMAC the bearer
makes over its boot and the nonce, proves nothing: the desk's own asking
carries the bearer to whatever answers the port, so anything there can make
it. Such a computer is handed nothing and needs an update, however good its
attest (`a_v1_claim_of_split_is_handed_nothing_whatever_it_attests`). A v2
computer (0.13.0-rc.3 on) makes a 32-byte key at each boot and hands it once, to the
first bearer holder who asks at `POST /capabilities/key` (409 after); the
desk asks as soon as the computer it started answers, before any session
is handed it, and keeps the key beside nothing of the container's: in its
own memory, and in the OS store (`SecretStore`, the one every other secret
is in) under `computer-attest/<teammate id>`, as the boot it is for and
the SHA-256 of the bearer it was taken with, never the bearer itself. A
desk restarted beside a running computer reads it back at its first
asking, so the computer stays protected and its door is not asked again;
a record under another bearer's hash (a container made again) or one
this desk did not write is never used, and is deleted when met. The
entry is deleted when the computer is removed, hibernated or made again.
The key is never in the container's settings, an argument, a log, an
error or `Debug`, and in no file except the desk's own secret store when
it is served with `--store file`, where every secret is an owner-only
file under `<data>/secrets`. A store that will not take it
leaves the key in memory for this run, says so in one line that names
the teammate and not the key, and costs only the next restart. The desk
checks an `attest` that is the HMAC under that key of
`hotline-broker-v2|<boot>|<mode>|<version>|<nonce>`, in constant time. A
boot it holds no key for is asked once more, and a key taken then
replaces the one kept; one whose key someone else took first cannot be
checked, and is handed what a legacy computer is, below, while the kept
entry stays as it was: only a take that succeeds or the
computer going changes it, so nothing that merely answers the port can
erase it. A computer whose key an earlier desk took and did not keep is
such a boot until it starts again; one left by a desk that never asked
still hands its key, and is protected at the first asking. After a v2 handing over the desk
asks once more and keeps the names the computer says it holds but cannot
keep from its programs (`protected.readable`: loopback logins and
passkeys, keys used with an "Other" service), which `computer.status`
gives the pane as `readable`, labelled readable beside what the desk
knows to be. Trust in a v2 key is first use: a process that held the
bearer could take it before the desk does. A container made again gets a
new bearer, which no program of the one it replaces ever saw, and the
desk takes the key before handing the computer to any session, so only a
holder of the new bearer on the host (the person's own account, or a
teammate that runs as them) could take it first. What it does with them —
keeping them from its jobs, adding a key only to its service's requests —
is that computer release's claim, documented and tested there; this desk
claims only that it hands a key to no computer that has not proved it
supports that. A release before 0.13, with no such door, or one that says
legacy, is handed exactly what 0.49 handed it: readable variables, logins and
passkeys, everything readable by its programs as described below, and
never a key granted protected, which waits on the desk while
`computer.status` says `needsUpdate`; with nothing waiting it says
`legacy`, and the pane says that once per teammate. A split computer whose
key proxy did not start says legacy under its boot's key, as v2, and that
answer is checked like split before it is handed what a legacy one is. A
computer that says split but whose `attest` fails — made under another key, for another
nonce, or over another boot, mode or release than it names — is handed
nothing at all (`computer/secrets.rs`, `session/tests/computer.rs`). So is
a container made to split that answers anything but v2, split or legacy:
a 404 at `/capabilities`, `legacy` under the bearer's older proof, no
`protected`, or a proof version this desk does not know. Every release
made to split serves `/capabilities` and answers v2 every time, so that is
not the computer the desk made, whether or not a key is held, and nothing
it says steps the desk down to an older proof
(`a_computer_made_to_split_that_says_plain_legacy_with_no_key_is_handed_nothing`,
`a_computer_stepped_down_from_v2_is_not_protected_and_is_handed_nothing`).
A later computer with a v3 proof is, under this desk, one that needs an
update and is handed nothing: the safe side. What is left is narrower: a
container made to split that claims v2 split whose boot's key the desk
cannot get (the key was taken already and the kept entry is lost, or the
OS store does not answer) cannot be checked, and is unprotected: it is
handed logins, passkeys and readable variables, never a key granted
protected, and the pane says to restart it. That is accepted for
0.50.0-beta.2, because the honest case of it is a keychain entry lost. So is
one that says split, v1 or v2, from a container this desk did not make to
split: a release before 0.13, or a tag that is not a release number,
which the runtime's `hotline.release` label says and nothing inside the
container can change. Such a container runs everything as one user, so a
job there can read the bearer, take the port, and answer with any boot,
an attest of its own and a key door that hands its own key; the desk asks
it for no key, takes none, and hands it nothing, before checking any
proof. An honest one says `legacy` or has no door, and is unaffected. Use Cookies follows
the same answer: a protected computer takes a share through `/sessions`
(`{sites, cookies, storage}`, storage by origin) into its signed-in
browser, any other as the saved login it always took.

On a protected computer, Open Browser and a sign-in its broker could not
finish show the person one site of the signed-in browser, its `/sites/ws`
in the computer viewer's protocol, never the whole computer. The window on
this desk reaches it as it reaches the computer's own screen: the
container's loopback port, with the bearer the desk already hands the
window for that screen. A window or phone elsewhere reaches it only through
the remote listener's sealed door `/v2/sites/{persona}/ws`, which an owner
or companion grant opens, binds the site inside the authenticated Noise
payload (`{purpose: "sites", personaId, site}`, a host and nothing else),
opens nothing for a computer that has not proved itself, and carries no
files (`remote/tests/sealed_network.rs`
`sealed_sites_door_opens_one_site_of_a_protected_computer_only`). The
bridge's viewer token for a site opens that one site once. The agent's
gate in front of the computer is unchanged: it forwards the MCP path alone
(`computer/gate.rs`), so no agent opens a site's screen. A sign-in to finish
is listed by its own bearer-only door, `GET /signin/pending`, as `{kind:
"finish", name, origin, account, since}` (a 404 is none); the desk shows it as one card, for any login policy,
that opens the site and takes no answer, and folds it away, telling the
agent, when the computer stops listing it
(`a_sign_in_to_finish_is_one_card_until_the_computer_clears_it`). After a
computer's first split boot, `GET /migration` may say snapshots from before
it are pending; the pane's one upgrade notice asks the person to clean,
delete or keep them and says once that passwords the computer had before
may have been read and should be changed, and nothing is sent to the
computer until they answer (`POST /migration/answer`;
`the_snapshots_from_before_split_mode_wait_for_the_persons_answer`).

On a computer that does not protect them, which is every computer before
0.13, the rest of this section is what holds. A login goes to the computer
as a record with its sites, and is typed only there. The agent asks `browser fill` for `NAME.username`, `NAME.password`
or `NAME.code` — the six TOTP digits of this moment, computed in the
container from the seed — by name, in place of text; the computer types it
into the referenced field only when the page's origin is one of the login's
sites, same scheme and port, same host or a subdomain of one, and a site is
`https://` unless it is localhost. Any other page is refused with a
sentence, and the preamble tells the teammate that refusal is right. The
password and the digits are redacted from every answer as `[redacted
NAME.password]` and `[redacted NAME.totp]`; the username and the sites are
not secrets and are not. What the origin rule buys is that a page the
teammate was steered to — a phishing copy, an `http://` downgrade, a look-
alike host — cannot have the password typed into it; what it does not buy
is anything after a genuine sign-in, which is the same exposure as a
person signing in there by hand inside the computer, the accepted risk of
giving an agent a signed-in browser at all.

A passkey is the teammate's own, because a person's never leaves their
authenticator. The computer keeps every granted passkey in a WebAuthn
virtual authenticator on each browser tab, from the delivered set, so a
site's `navigator.credentials.get()` is answered inside Chromium and the
private key is never typed, never in a tool answer (`[redacted
NAME.privateKey]` if it ever were), and never in the model's input. Making
one is the operator's act, twice over. First the arming:
`secrets.passkey.register`, from the teammate's pane, arms that teammate's
computer for one site for ten minutes (`PUT /passkeys/registration`,
bearer-only, the computer started if it was stopped). Then the approval:
the operator signs in to the site through the teammate's screen and adds a
passkey in the site's security settings — or asks the teammate to — and
the site's `navigator.credentials.create()` is not answered by the browser
on its own. A guard script the computer installs on every document, keyed
by a token the page cannot read, rejects the call outright when nothing is
armed or another site is; under the arming it parks the request with what
the site asked for — the site, the origin, the account name and display
name — and the computer's next look records it and answers it on `GET
/passkeys/registration` as `asked`. The room, which polls that door every
two seconds while an arming stands, writes a `passkey_ask` card on the
teammate's tape and tells the phones, and the person's answer goes back
through `secrets.passkey.answer` and `POST /passkeys/registration/answer`.
Approved, the page is told to go ahead and the browser's authenticator
mints; denied, the site gets a `NotAllowedError` and the arming ends with
the denial, so neither a site nor a teammate can keep asking. One request
is before the person at a time; a request whose page went away, an arming
that ran out or was cancelled, and a computer that stopped each leave the
card expired rather than answerable; and an answer to a request that is
not waiting is refused by the room and by the computer (409), so a stale
card cannot let one through. The card has the standing of a permission
card — one answer to one request the operator armed for at the desk —
which is why the phone may give it, while arming stays at the desk. The
computer's own check on every look removes from the authenticator any
credential that is neither in the delivered set nor minted under an
approved request of the current arming, so a teammate cannot give itself
a passkey, keep one made for another site, or keep one after the ten
minutes. The desk does not take the computer's word for any of it: the
computer's bearer is readable inside the container, so whatever runs there
can answer a request or re-arm the computer itself. The desk keeps a
reported passkey only for the arming it made (the same site and end, not
one the computer was re-armed with since) and only past the card the person
approved here: the request it reports must be the one whose card the
person answered on the tape, with the site and origin the card showed, and
the approval must be the desk's own, counted only once the computer has
taken it. The request that reaches the card may be for the armed site, a
name under it or one it is under, as the computer holds them, but the
credential must be for exactly the site of the request the person approved,
and is stored and granted only within the arming's ten minutes as the desk
counts them: its own deadline, set before the computer is asked to arm, or
the end the computer answers if that is earlier. The computer's end is kept
apart, only to tell its replies about this arming from another's, and a
later one it reports extends nothing.
One answer is in flight at a time, and a look while it is out changes
nothing, so an answer the computer refuses leaves nothing approved here.
Each arming is counted by the desk, and a look that began under one arming
acts on nothing once it has been cancelled or replaced, so it never ends
the arming that took its place. A computer that reports an
approval or a passkey without that, for another site, or for no request at
all has its arming ended and its card expired, nothing is stored or ticked,
and the tape says so (`session/tests/computer.rs`
`a_pane_armed_passkey_without_approval_or_with_another_rp_is_not_stored`).
The look that finds the credential minted stores it in the
vault, ticks the name on `persona.secrets` for that teammate —
the same tick the pane makes for any secret, made for the operator because
they asked for this passkey for this teammate — hands the computer the set
with it, which is what keeps it in the authenticator, `DELETE`s the
arming, and says so on the tape. That answer is the one time a private key
leaves the container: over the bearer-guarded loopback door, in the
direction the cookie import already trusts, into the vault, and into no
tape, room event or log. Revocation is any of three: untick it on the
teammate or remove it under Secrets, both of which hand the computer a set
without it and the authenticator drops it on the next look; or delete the
passkey in the site's own security settings, after which the credential
the computer holds signs nothing. The desk's floor for a new computer is
0.9.0, the first release that asks before it mints; a 0.8.x computer mints
under the arming without asking, so nothing it mints is stored and the tape
points at Update, an older one refuses a login record with 400 and has no
passkey door, and the pane says so and points at Update.

What this enforces: no agent tool reads, sets or grants a secret; a value
passes host keyring → desk memory → container memory → job environment and
is written to no tape, no log, no room event and no model input; and the
computer scrubs the value as it is from what the model reads. What it does
not enforce, stated plainly: a model that deliberately encodes a value —
`base64`, splitting it, printing it on the desktop and taking a screenshot
— can still read it, because the sandbox has to be able to use the value
with arbitrary programs. Redaction is a guard against incidental exposure
(`curl -v`, `env` in a debug dump, a tool printing its configuration), not a
wall against a determined model; the wall is the grant, and the guidance is
to grant a teammate only the secrets its job needs. Jobs already running
keep what they were started with when a secret is revoked, the accepted
"dispatched side effects survive revocation" rule; a running computer that
cannot be told of a change keeps its set until it is stopped, and the
teammate's tape says so. A release from before `/secrets` answers 404: the
teammate starts, the tape names what is not in its shell, and the pane's
Update is the fix. Network-layer injection, where a proxy adds the header
and the value never exists where the agent's programs run, is the stronger
follow-up for HTTP APIs: the desk side of it is the "Used with" above, and
the proxy is the 0.13 computer's, so a key is protected only when the
computer supports it, and only for that key's service.

In the desk browser (below), a login is typed by the core itself. From a
typed password or code to the next page nothing of the page reaches the
agent: `text`, `links`, a picture, a full-page look, `send_file` with
source `browser` and `wait_for` are refused until the agent reloads,
navigates or goes back, or an act takes the page to another address where
no granted value shows (`mcp/server/tests/desk_browser.rs`
`no_observation_between_a_desk_secret_fill_and_the_next_page`). A username
leaves the page readable: it is who signs in, as the pane lists it. Passkey
arming is offered only on the Mac app, the one desk browser with a signer.

## The method for a new capability

Follow this when adding a tool, a tool origin, a driver behaviour, or a
path by which one teammate's work reaches another's. Each step is a
question the change must answer in its PR description.

1. **Inventory the paths.** List every way the new thing executes or
   reads: Hotline Agent tool closures, the in-process MCP server, ACP file
   callbacks, the scheduler's queued turns, the threads a colleague's
   question or handoff is answered in, and the wire. If a path is missed, the boundary has a hole in exactly that
   place; the collaboration and background-work steps each found one in
   the built-in tools because those are always registered rather than
   granted.
2. **Name whose authority a request uses.** The caller's? The recipient's?
   The person's (only through the authenticated desk wire)? A request
   between teammates holds both sides' lasting leases, so revoking either
   ends it, and the turn that answers it runs under the lease of the
   recipient's thread it is answered in. Never let a request borrow the
   authority of the process it happens to run in.
3. **Choose the default and the migration.** The default grants nothing
   beyond the workspace. Decide explicitly what an existing record without
   the field means, and write it down beside the field in `contract`;
   "missing means off" is the house answer, and old implicit access is not
   translated into an explicit grant.
4. **Enforce outside the model, at every entry.** The check is a
   `CapabilityLease::check()` (or the policy read that it guards) in the
   handler, not a sentence in the preamble. Both drivers reach the same
   handler; a check that exists only on one driver's path is a hole on the
   other.
5. **Make revocation reach it.** A new handle is cloned from the session's
   lease or scoped from it; it is never a fresh lease of its own. Confirm
   the change is covered by the lifecycle below, including queued work and
   the requests between teammates.
6. **Tell the truth in three places.** The ledger row, the Reach or Tools
   card, and the preamble say what the code enforces, and distinguish what
   Hotline enforces from what a grantee enforces for itself.
7. **Prove it both ways.** A test that the allowed action works and a test
   that the denied action is refused, through the real handler (see the
   matrix). A denied path that only a model's good manners keeps closed
   does not count.

Do not add an ACL editor, a per-call approval prompt, or a new policy field
to solve a problem the existing axes already express; if a new axis is
genuinely needed, that is a design decision recorded in
[design.md](design.md) first.

## Grant lifecycle

Authority is a `CapabilityLease` (`capability.rs` in `hotline-tools`), a
snapshot of a teammate's `CapabilityEpoch` generation. Every handle a session
hands a driver — tool closures, the workspace directory, cloned MCP tools
(`McpTool`, in `hotline-mcp`, which takes the lease from `hotline-tools`),
ACP callbacks, the OAuth proxy — clones the same lease and calls `check()`
before acting. Their fields are private to that module, so another crate can
capture, scope, tie and revoke a lease but never forge or revive one.

- **Creation.** `Room::start` takes a lease and checks it before and after
  reading the record, so a start racing a policy update cannot capture the
  old policy in a usable lease.
- **Policy change.** `invalidate` advances the generation and closes the
  epoch *before* the new record is appended; `activate` reopens it after
  the append is durable. In between, every lease — existing or newly
  captured — is dead, and a failed append leaves the teammate visibly
  stopped and refusing work until a retry succeeds. The wire holds one
  room-wide `policy_update_lock` across invalidate and append so a second
  socket cannot reactivate a generation between the steps, and lets it go
  before the reattach, which takes each teammate's start gate: the one lock
  order is `start_gate -> policy_update_lock`. `Room::reattach_held` takes
  the policy lock again under the gate for its own invalidate and
  activation, so it waits out an update still being written. The wire
  answers a teammate's change once the invalidate and the append are done,
  and the reattach goes on after the answer (`Room::reattach_soon`), so the
  person is told a change is saved only when every handle Hotline gave out
  on the old record is already revoked (the session's, its threads', its
  helpers' and its peers' grants), and never waits on a computer being made
  to be told.
- **The computer's container.** A change that takes something from a
  computer that was on stops its container before the answer
  (`wire/commands/persona.rs` `computer_taken`,
  `Room::computer_taken_away`): the computer turned off, from the pane or
  the phone (`mobile.persona_computer`); a granted folder or a declared
  mount taken away or made read-only; the workspace moved; a secret granted
  to the computer ungranted, kept off it or made protected after being
  readable; the teammate coming to run as the person (whole-machine reach,
  or a move to a harness), which holds back its protected keys. Such a
  change also restarts a live session, like any narrowing. Turned off, the container is stopped, never removed, so its
  home, rw layer and bearer stay and turning it on again starts the same
  one. A folder change's stop is followed at the next start by the remake
  `HOTLINE_FOLDERS` asks for; the workspace and declared mounts are recorded
  nowhere, so a change to them removes the container instead (named
  volumes stay on Docker and Podman; Apple `container` keeps nothing). A
  deleted teammate's container is removed before `persona.delete` answers.
  Secrets live in the container's memory and its jobs' environment, which a
  stop ends; the next start hands the set granted then, read from the
  record when the handing over begins, not when the start began. The stop
  is queued on the teammate's container lock after the durable append, and
  every start of a computer (a session, a thread, a job, a cookie import, a
  passkey arming) reads the record under that lock
  (`Computer::ensure_current`), so one that read the teammate before the
  change either ran first and is stopped after it, or reads the new record:
  a computer turned off is refused, one changed is made from what it has
  now. The change's restart is placed only once the stop is queued. The
  answer waits for the stop twelve seconds at most, under the phone's
  twenty; on Apple `container` the stop measured 5.2 to 5.4 s, its full
  five-second grace (`session/tests/real_computer/off.rs`), and Docker's
  and Podman's grace is ten. A stop still going at twelve keeps its place
  in the queue, goes on, and the change is answered as saved: an error
  there would have a phone call a saved change not done, and a retried
  delete answer that the teammate does not exist. A stop that fails within
  the wait is the answer's error; a failure at any time is said on the
  teammate's conversation, and the container is marked so the next start,
  and every sweep, stops or removes it again first and refuses it while
  that fails. While it stays marked, any later change that touches the
  teammate's computer, folders or secrets answers the same error, so a
  second "off" that finds nothing new to take does not answer clean. The
  room's sweep counts no teammate whose computer is off as using it, and
  stops such a container within a minute even while its session runs: the
  backstop for a desk that went down between the write and the stop, and
  for containers an older build left running. Cookies lent into a
  computer that was turned off stay at rest in its stopped container,
  which nothing runs in, and are taken out at its next start, before the
  teammate is handed it, if the share has ended or moved by then.
  What is not covered:
  1. A desk that goes down between the write and a remove (a moved
     workspace or a declared mount taken away) leaves the old container
     with the old workspace or mount for good: nothing records either, so
     its next start reuses it as it is. Removing the computer from the pane
     is the way out.
  2. A secret deleted from the vault or replaced there, rather than
     ungranted, is handed to a running computer again without a stop, so a
     job already running keeps the old value in its environment.
  3. A deleted teammate's container that a crash left behind is never
     adopted, because the teammate is no longer on the roster, and stays
     until it is removed by hand. This must not be fixed by sweeping every
     `hotline-computer-*` container: a development build and the installed
     app share the runtime, and such a sweep would stop the other's
     teammates.
  4. A desk that goes down between the write and the stop, with a folder or
     a secret taken and the computer staying on, is bounded: a folder is
     gone at the next start, which makes the container again; a secret is
     replaced at the next handing over, but jobs already running keep it
     until the container next stops: the idle sweep, thirty minutes after
     the teammate last used it, or a restart from its pane.
  5. A value or file a job already copied out (into the workspace, a
     granted folder or the network) stays where it went. A stop queued
     behind a computer still downloading its image waits for the download;
     the change is answered as saved and the container, which does not
     exist yet, is stopped as soon as it is made. And at its next boot,
     before the desk hands it over, a stopped computer runs whatever its
     own image starts.
- **Stop.** Advances the generation and the authority and leaves the epoch
  open: old handles, lasting ones included, are permanently dead, a later
  explicit start uses the current policy. A stop also invalidates a
  replacement session captured before its startup began.
- **Session replacement.** A chapter's swap (`replace_session`, through
  `stop_with_capability`) ends the old session's handles the same way, but
  not the teammate's authority: a lasting lease (`CapabilityEpoch::lasting`)
  follows only stops and policy changes. So does a rebuild for what changes
  the session and not what the teammate may do (`Room::rebuild`): its
  computer joining once downloaded or made again, and a sign-in to an MCP
  server completing, which adds reach the policies already granted, each
  between turns. A sign-out, a server removed and a policy change narrow
  reach and revoke as above. A job's agent whose lease went stale is let go
  of before its next line, whatever else waits for it.
- **Requests.** Each request between two teammates holds two leases, each
  teammate's lasting authority `scoped()` to the request
  (`Room::request_lease`), checked before it is taken up and while it runs,
  so only Stop exchange or a revocation of either teammate ends it. There is
  no session of a pair's own and so no delegated lease: a question is
  answered by a turn of the recipient's DM, of a work thread of the
  recipient's or of the thread it names, each under that thread's own lease,
  and a temporary collaboration grant is dropped whether the changed teammate
  was caller or recipient.
- **Active and queued work.** Revocation cancels the activity's shell jobs
  and settles their results, clears queued turns, and releases collaboration
  and human waits so a late answer cannot establish a grant. Stale turns
  cannot publish state or checkpoints. Unix shell cancellation, deadlines and
  task drops send `SIGSTOP` to the owned process group before `SIGKILL`, so
  killing a waited child cannot wake its shell into the next statement while
  the kernel is still delivering the group kill. Cancellation still observes
  exit before reporting success. Already performed effects remain, and a
  process that deliberately leaves the owned group is outside this guarantee.
- **Running processes.** A shell command still running when a Hotline Agent
  turn replies without waiting is handed to the teammate's DM session
  (`session/jobs.rs` `Processes`), so it outlives the turn. Default: nothing
  new is granted; the command was launched under the shell grant and the
  turn's lease, and only the DM session, the one that subscribes to its
  wakes, takes processes (a subagent run or side thread still waits on its
  own commands). Enforcement: the driver holds them and
  `invalidate` kills every one, so a stop, a removal, a grant change
  (which rebuilds the session, by design) or a revoked lease kills them with
  their whole process group; dropping the driver or quitting the desk drops
  their tasks and the shell's group guard kills them, as for any job. The
  launch refuses a fifth command, counting the processes earlier turns left,
  and names the running ones. A wake from a process that ended on its own is
  queued only while the session is current and its lease is. The person
  sees each process on the session's `processes` and reaches it through
  the driver (`Driver::processes`): `process.output` reads its whole command
  and the last 16 KiB of its output, and `process.stop` cancels it without
  waking the teammate. Both take the teammate's id and find the process
  only in that teammate's current session, and both are the desk's and the
  owner phone's, not a companion phone's, as `session.stop` is. Residual
  risk: a model that neither waits nor means to leave a command running
  gets its result a turn later, at one model request per exit; a process's
  output is held in memory until it exits, as a job's is; and the tail is
  shown to whoever holds the desk, as the transcript is.
- **Schedules.** The grant is read when a job is created, again before a
  wake, and again immediately before a queued firing reaches the driver.
  Each queued firing carries its own provenance because a one-shot may be
  tombstoned by then. Revoking background work pauses agent jobs without
  deleting them.
- **Subagents.** A Hotline Agent teammate's own session may hand a task to
  a subagent: a clone of the teammate (see
  [Clones of the home agent](#clones-of-the-home-agent-adr-0008-0)), started
  as a managed job of the turn that asked. The run holds a lease `scoped()`
  from that session's, so a stop, a policy change or a revoked session
  revokes every run it started, and the run's end revokes the run's lease
  alone. A run is the teammate's permission set, the computer included,
  less what the home agent left out with `without`, and never more: no
  subagents of its own, and of Hotline's tools only the reading ones
  (`search_thread`, `list_chapters`, `list_teammates`, `list_schedules`,
  `computer_status`, `web_search`) — nothing that asks the person, posts,
  reacts, messages a colleague, schedules, or moves a chapter. It writes to
  its own stream and one line on the tape; its report reaches the teammate
  as execution data, which the teammate is told to verify rather than
  obey. The parent turn cancels and settles its runs however it ends, and a
  run left running by a dead process is settled as cancelled at startup.
  There is no per-teammate subagent configuration to widen any of this.

## Link previews

When an agent writes a link in a message, the desk contacts that site to
read the page's title, its picture and the site's icon, so the window can
draw a card. It contacts it only over https, never a local or private
address, and keeps what it read, so each page, picture and icon is fetched
once. Turn it off in Settings › Tools › Link previews: the desk then
contacts no site for a preview, and the window draws no card, picture or
icon.

This is the desk's own reach, not a teammate's: no tool or grant changes,
and the agent that wrote the link chooses only which address the desk is
asked about. What holds it (`link_preview.rs`):

- **One way out.** The page, its picture and the icon
  (`https://<site>/favicon.ico`, the site a bare host) are each asked for
  through one `fetch`: https only, a host that is not this machine or this
  network by its name or its address (`fetchable`), every hop of a redirect
  held to the same, at most five. Every name is resolved through a
  resolver that refuses it unless each address it gives is out on the
  internet, so a public name that points inward, on the first ask or a
  later one, is never connected to. No proxy is used, since a proxy would
  resolve the name itself.
- **Bounded.** A page is given 6 s and read only to its `</head>` (2 MB at
  most); a picture or an icon 4 s. A picture over 3 MB or an icon over
  64 KB is no picture: never a cut-off one.
- **Bytes, not addresses.** The window never asks a site for anything. A
  picture is decoded on the desk (two decoders at a time, the limits every
  picture is held to), shrunk to at most 320 px and handed over as a JPEG
  `data:` URL on the card; an icon is handed over as the site sent it only
  when its first bytes are an ICO, PNG, JPEG, GIF or WebP. The window draws
  only a `data:image/` source, so a card from an older desk that names a
  picture's address draws no picture.
- **Kept once.** Cards (with their pictures) and icons are each kept in
  memory, the 300 most recent, so a picture asked for twice is fetched
  once and two asks at once share one fetch. A page or icon with nothing
  to show is asked again only after six hours. Nothing is written to disk;
  a restart reads again.
- **Nothing to show is nothing.** A failure, a timeout or a refusal gives
  no card, no picture and no icon: no placeholder tile, no letter.
- **Off is off.** `linkPreviews` is a room setting, on unless the person
  turns it off. Off, `link.preview` and `link.icon` answer `null` before
  anything is read, cached or resolved.

Residual: what is read is public by construction, but the site learns the
desk's address and that someone linked it, as a browser opening the link
would. The phone draws its own cards and reads the page and its picture
from the phone itself; this setting does not reach it.

| Boundary | Proof |
| --- | --- |
| Only https on the internet is read; a name that resolves inward is never connected to | `link_preview.rs` `only_https_on_the_internet_is_read`, `a_name_that_resolves_inward_is_never_connected_to` |
| A picture or icon over http, on this network, or at anything but a bare host is never asked for | `link_preview.rs` `a_picture_or_icon_over_http_or_on_this_network_is_never_asked_for`, `a_picture_over_http_is_no_picture` |
| A picture asked for twice, or twice at once, is fetched once; the cache forgets its oldest past its bound | `link_preview.rs` `a_picture_asked_twice_is_fetched_once`, `the_cache_forgets_its_oldest_past_its_bound` |
| A body over its cap is no picture; an icon is kept only when its bytes are a picture | `link_preview.rs` `a_body_over_its_cap_is_nothing`, `an_icon_is_kept_only_when_its_bytes_are_a_picture` |
| With link previews off the desk answers nothing and contacts no site; on again, it does | `wire/tests/settings.rs` `with_link_previews_off_the_desk_fetches_nothing` |
| The window draws a picture or icon only from the desk's bytes, no tile without one, asks once per site, and asks for none with previews off; Settings shows the switch | `ui/tests/link-previews.test.tsx` |

## A teammate's browser

A teammate with no computer gets the `browser` tool: a web view the
desktop app keeps for it in a hidden window (`crates/hotline-app/src/browser.rs`),
driven by the core (`crates/hotline-core/src/browser.rs`,
`session/browser.rs`): navigate, text, links, screenshot and full-page
screenshot, back, forward, reload, and the acts (click, hover, fill, select,
check, press, scroll, wait). It is built on macOS (WKWebView), Linux
(WebKitGTK) and Windows (WebView2), one code for all three but for a small
seam of platform calls (`browser/native/apple.rs`, `browser/native/linux.rs`,
`browser/native/win.rs`); a Mac before macOS 14 installs none, and no
teammate there is offered it or told of it in its preamble
(`hotline_core::browser::kept_here`, which both the app's install and the
preamble ask). A desk with no window (`hotline serve`) runs the Linux one in
a helper process of its own, only where WebKitGTK and Xvfb are installed
(below); elsewhere it installs none, as before. A teammate with a computer keeps its
computer's browser, and a subagent run or a voice front is not offered
either. Where Linux or Windows differs it is said below; everything else
holds on all three. What WebView2's answers mean (a load's end, a
certificate's refusal, a key, a protocol answer) is decided in plain values
in `browser/native/edge.rs`, tested on every platform; the WebView2 calls
themselves are compiled and linted for Windows from the Mac
(`scripts/precheck windows`) and run only on Windows.

- **Local addresses ask the person.** Only the agent's own `navigate` asks.
  A link that names, or resolves to,
  loopback, a private range, link-local, carrier-grade NAT or unique-local
  IPv6 raises a permission card on the teammate's chat: "Kit wants to open
  localhost:2322 in its browser", with the page it was on. Allow holds for
  that teammate and that host and port until the desk stops; Always allow is
  a `browser_local_allowed` event in the room, listed under the teammate's
  Permissions › Local addresses (`browser.local.list`, desk or owner only),
  where Remove (`browser.local.remove`) strikes it from the room and from the
  run, so the next `navigate` there asks again; a struck answer stays struck
  across a restart (`an_always_allow_taken_back_is_gone_after_a_restart`).
  Deny refuses the call. An
  answer is for one teammate and one host and port. An address the person types into
  the pane's bar while they have control is their answer already: it opens
  with no card and is allowed as Allow would, for that teammate and that
  host and port; only the desk's own ports stay shut to them too.
- **The desk's own ports never open.** The Door's port, the dev window's dev
  server, Ollama's 11434, every port this process listens on and every
  running computer's published port are refused without a card, so no
  answer can open them, whoever asks: the teammate's `navigate`, the page's
  own redirects, popups and frames, or the person's bar. The listeners are
  held in a table of the process's (`hotline-support/src/listening.rs`)
  for as long as each serves: the Door, the teammates' MCP server (the one
  that answers 401 without its bearer), the phone's Remote, a provider's or
  an MCP server's sign-in callback, an MCP OAuth proxy and the next
  launch's knock; the gate asks that table and the computers at each load,
  so a listener or a computer that came up after the browser did is
  refused too (`Gate::never`). A port is the desk's on a local address in
  any spelling (`127.0.0.1`, `2130706433`, `[::ffff:127.0.0.1]`, a private
  or link-local one) and on **any host name at all**: only WebKit's own
  lookup, at connect time, says where a name lands, and a name that
  answered a public address to a check made first can answer loopback to
  the load (DNS rebinding), so `127.0.0.1.nip.io:<the Door's port>` and
  `localhost.:<port>` are refused without asking DNS (`Gate::own`). A
  public IP address on one of those port numbers is another machine's
  server and opens. Each listener still checks its own bearer; the gate is
  the wall in front of it.
- **Once a page is open, it is a browser.** The card is the teammate's
  `navigate` question only. The page's own redirects, a sign-in that
  round-trips through an identity provider on the network, and the
  pictures, scripts and frames a page loads go where they go, local or not,
  as in any browser on this computer. The app asks the core's `Gate` before
  every top-level load (the agent's, the page's own and the person's;
  `Gate::admits`), which refuses what is not http, https or
  `about:blank`, and the desk's own ports. A frame inside the page is the
  page's business and is judged by the frame's rule instead
  (`Gate::admits_frame`): `about:srcdoc`, `data:` and `blob:` frames, as a
  sign-in, payment or embed builds, load too, and only another scheme
  (`file:`, the shell's own `tauri:` and `ipc:`) and the desk's own ports
  are refused; a frame refused never fails the teammate's call. On macOS
  the desk's navigation delegate in front of wry's tells the two apart by
  WebKit's target frame: the main frame's load (and a new window's first)
  goes on to wry's handler and the page's rule, a subframe's is judged by
  the frame's rule there and then. On Windows WebView2 tells them apart
  itself: `NavigationStarting` is the top of the window only and goes to
  wry's handler and the page's rule, and `FrameNavigationStarting` is a
  frame's, judged by the frame's rule (`browser/native/trust/win.rs`); a
  launch of another app for a non-web scheme (`LaunchingExternalUriScheme`)
  is cancelled besides. WebKitGTK says not which frame a load
  is for (its UI-process API has no main-frame flag), so on Linux every
  load is judged by the frame's rule: there a page may also put an
  `about:srcdoc`, `data:` or `blob:` document at the top of its own
  window, still never a file, the shell or the desk, and a refused load
  answers the call that was waiting. Downloads are refused. The page
  starts on `about:blank` with every load refused until the desk listens
  for its failures (a delegate in front of wry's on macOS, `load-failed`
  and `load-failed-with-tls-errors` handlers on WebKitGTK), then is sent
  on. The cost, by choice: a public page the teammate opens can make
  requests to the local network, as it could in the person's own browser;
  what it gets back stays behind the browser's same-origin rules, and the
  teammate reads only the page it is on.
- **A popup is a window of the teammate's own.** A page's `window.open`, or
  a link it opens in a new window, opens a popup beside the page, hidden
  as the page is unless the pane is open, made on WebKit's own
  configuration for it: the same web data store, process and passkey
  handler, and its `window.opener`, so an identity provider's popup
  sign-in answers the page that opened it. Its address is asked of the
  gate's page rule first, and its own loads and frames are asked as the
  page's are; it has the same trust delegate, hands and shield, and no
  capability names its window (`browser-<id>-popup-<n>`), so it reaches
  none of the shell's commands, as the page reaches none. One is open at a time: a second `window.open` goes into it. While
  it is open the teammate's reads, acts and screenshots go to it, and an
  act that opened or closed it says so. It closes on its own
  `window.close()` (the desk answers WebKit's `webViewDidClose:` on macOS,
  which wry does not, WebKitGTK's `close` on Linux, and WebView2's
  `WindowCloseRequested` on Windows, where wry's own answer destroys only
  the web view and leaves its window), on the person
  closing its window, on the teammate's `navigate` or an address the
  person types, and with the browser; then the teammate is back on the
  page. If a popup cannot be made the page goes to its address itself, as
  before, which loses the opener. On Windows the popup is WebView2's
  `NewWindowRequested` answered with a web view of the desk's in the page's
  own environment (`SetNewWindow`), so it shares the page's store and keeps
  its opener, as on macOS.
- **A closed teammate's browser goes.** `DeskBrowser::close` takes the
  popup, the window with the page and the bar, and all the app kept for
  them (the shield, the hands, the trust delegate, the Linux seat and its
  offscreen window, the certificates let through). A teammate deleted has
  its browser closed and **wiped** (`Room::forget`): its web storage is
  emptied of every kind of data through the open page's own store (so what
  WebKit holds in memory goes too; WebKit's store by its id, or a manager on
  its data directory, when no page is open), then the store itself is
  removed once no web view uses it, `WKWebsiteDataStore`'s
  `removeDataStoreForIdentifier:` on macOS and the
  `desk-browser/<hash>` data directory on Linux and Windows, so shared
  cookies leave with it. On Windows the open page's profile is emptied
  first (`ClearBrowsingDataAll`); with no page open nothing of it is in
  memory, and the directory is removed once WebView2's browser process for
  it has exited, tried for ten seconds. The room drops its PIP view and picture, the person's short
  key allowances, a passkey card it waits on, and every answer about its
  local addresses: those of the run, and each Always allow struck from
  the room. A teammate whose computer is turned on (the reattach that
  follows the change) has its desk browser **closed, not wiped**, as its
  computer's browser takes its place: its store, its sign-ins and the
  person's answers stay for when the computer is turned off again, so it
  moves back to the desk browser where it was (task-372). Residual: on
  Linux a WebKitGTK web context lives as long as the app (Tauri keeps it
  for the network process), so a deleted teammate's context, emptied, is
  held in memory until the app quits.
- **A certificate WebKit refuses stays refused, but for the person.** The
  desk listens for a teammate page's failed loads
  (`hotline-app/src/browser/native/trust.rs`): on macOS a navigation
  delegate of its own in front of wry's, on Linux WebKitGTK's
  `load-failed` and `load-failed-with-tls-errors`. A load that fails to
  start answers the call with why ("its security certificate has
  expired") instead of leaving the page before it up. For an expired, not
  yet valid or untrusted certificate the bar shows the reason and **Visit
  anyway**, which works only while the person has control
  (`browser_bar_trust` refuses otherwise) and is not a tool the teammate
  has. It lets through that one certificate, pinned by the SHA-256 of its
  leaf, for that teammate and that host and port, until the desk stops; a
  different certificate on the same site is refused again. The address
  bar's lock turns amber on a page let through this way. On Linux the
  certificate is let through in the teammate's own web context with
  `webkit_web_context_allow_tls_certificate_for_host`, only if its hash is
  the one the bar showed; WebKit keeps that in memory for the run, and pins
  it to the host, so the same certificate on another port of that host is
  accepted in that teammate's browser too. On Windows every certificate
  WebView2 refuses comes to `ServerCertificateErrorDetected`, the page's
  and its pictures', scripts' and frames' alike, and every one is answered:
  left to WebView2, Edge's own warning would show, and its "Continue to the
  site" is a link a teammate's click could follow. The certificate pinned by
  Visit anyway is answered `ALWAYS_ALLOW`, which WebView2 keeps for that
  host and certificate until its browser process exits (so, as on Linux,
  the same certificate on another port of that host passes too in that
  teammate's browser); every other one is cancelled, and when it was the
  page's own load the desk's warning goes into a blank page through the
  protocol (`Page.setDocumentContent`) and the call is told. A revoked
  certificate is cancelled with no Visit anyway, as Edge offers none. A
  load that fails for another reason leaves WebView2's own error page up
  (it has no way past anything), and the call is told why.
- **Its hands are drawn outside the page.** The teammate's pointer, its
  name and its click ring are Core Animation layers in a clear native view
  over the page (`hotline-app/src/browser/native/hands.rs`), and on Linux
  cairo drawing in a GTK drawing area of the page's overlay
  (`browser/native/linux/hands.rs`), not elements in the page's document,
  so a page cannot read, move or hide them, and the view is never hit: the
  person's clicks go past it as before. **Windows draws none**
  (`browser/native/win/hands.rs`): over WebView2 they would be a window of
  the desk's above another process's, which nothing here can check draws
  over Chromium's output, and in the page's document the page could read
  or move them. The person sees the page scroll to what the teammate acts
  on, and the act, but no pointer.
- **Its storage is its own.** Each teammate's view has its own web data
  store, so its cookies and sign-ins are neither Hotline's window's nor
  another teammate's: WebKit's store by an id hashed from the teammate's on
  macOS, and on Linux a WebKitGTK web context of its own on a data
  directory of its own, `desk-browser/<the same hash>` under Hotline's data
  directory, with its cookies in a file there; on Windows a WebView2
  environment of its own (`CreateCoreWebView2EnvironmentWithOptions`, by
  Tauri's `data_directory`) on the same `desk-browser/<hash>` directory,
  apart from Hotline's window's, so a profile and a browser process of its
  own. Its popups are made in that environment, and its cookies are reached
  only through a web view on it: with the browser closed, a hidden one that
  loads nothing is opened on the directory for the while (`Lease` in
  `browser/native/cookies.rs`). Every web view on one directory is made with
  the same arguments (`edge::BROWSER_ARGS`), as WebView2 requires. The person's own sign-ins
  reach it only when they answer its cookie ask with Use Cookies (below). WebKit keeps
  a store by id only from macOS 14 (`dataStoreForIdentifier:`): before it,
  wry would give every page the default store, shared with Hotline's window,
  every other teammate and any cookies shared with one, and the sharing code's
  call would not exist. So a Mac before 14 keeps no desk browser at all,
  though Hotline itself runs from macOS 13.
- **No microphone, camera or other permission.** A page is never given the
  microphone, the camera, the screen, its location, notifications or the
  names of its devices, whatever it asks, and WebKit never asks whoever is
  at the computer (`hotline-app/src/browser/native/asks.rs`). Hotline holds
  the microphone for its calls, so a page a teammate opened, in a window
  nobody sees, could otherwise hear the room. On macOS a UI delegate of the
  desk's own in front of wry's, whose own grants every capture request,
  answers `requestMediaCapturePermissionForOrigin` with Deny. WebKit's
  public API on macOS has no delegate call for location or notifications,
  and neither wry nor the desk adds the private ones, so WebKit does not
  grant those there (WebKit's default; no test drives it). On Linux WebKitGTK's
  `permission-request` is answered, and
  every request denied by name: user media, location, notifications, device
  info and any other kind. On Windows WebView2's `PermissionRequested` is
  answered Deny for every kind, the microphone, camera, location,
  notifications, sensors, the clipboard, files read and written through the
  File System Access API, and the rest, so WebView2's own prompt never
  shows; a screen capture (`ScreenCaptureStarting`) is cancelled.
- **A file picker is the person's.** A file input opens the file picker
  only while the person has control of that teammate's browser (the pane's
  Take control, until Give it back, as the core keeps it). While the
  teammate drives, the desk cancels it before anything is shown, no file is
  chosen or uploaded, and the act that made it answers with a refusal that
  says only the person can choose a file there. wry's own open panel, a
  modal `NSOpenPanel` on whatever screen the person is at, runs only in the
  first case, and on Linux WebKitGTK's `run-file-chooser` is cancelled the
  same way. WebView2 has no event for a file chooser, so on Windows the
  desk holds it two ways (`browser/native/asks/win.rs`). A file input's
  chooser is intercepted through the DevTools protocol
  (`Page.setInterceptFileChooserDialog`, with `cancel`) while the teammate
  drives: Chromium shows nothing, the input hears a cancel, and the desk
  hears `Page.fileChooserOpened` and refuses the act. Take control lifts the
  interception for that page and its popup, and Give it back, or closing the
  pane, puts it back. A picker the protocol does not intercept, a page's
  `showOpenFilePicker`, `showSaveFilePicker` or `showDirectoryPicker`, is a
  dialog owned by the teammate's window: the desk watches every dialog that
  starts on the desktop (`EVENT_SYSTEM_DIALOGSTART`) and closes one owned by
  a teammate's window, as Cancel would, unless the person has control, and
  refuses the act. That dialog can be on screen for a moment before it
  closes; nothing is chosen. Residual risk: a file the person picks while they have control
  goes to that page's site, as in any browser.
- **Its input is the person's own kind.** A click, a hover and a key reach
  the page as the platform's own events: AppKit's on macOS, GDK events of
  the display's pointer and keyboard sent to the web view on Linux, and on
  Windows Chromium's own trusted events through the DevTools protocol
  (`Input.dispatchMouseEvent`, `Input.dispatchKeyEvent`), which reach the
  page whether or not its window is on screen and never pass through
  Windows' input, so the shield does not stop them. A click
  the page did not get is made by the page's own script instead. While no
  one watches, the Linux page waits in an offscreen GTK window, which WebKit
  counts as shown, so it lays out, draws and takes input at its size without
  being on any screen or in any window list. The Windows page waits in its
  hidden window with its controller left visible, in an environment made
  without Chromium's occlusion and backgrounding (`edge::BROWSER_ARGS`),
  so it lays out, draws and runs its timers as a page on screen does. A
  size the teammate asks for (`viewport`) is the controller's bounds, in
  the window's own pixels (`win::fit`), which are the page's viewport and
  what `CapturePreview` draws, hidden or shown, and the pane's every
  resize lays the page out at it again.
- **The page cannot reach the shell.** No capability names the browser's
  windows, so a page in one reaches no command. On Windows the page's web
  messages are switched off besides (`IsWebMessageEnabled`), so it has no
  channel to the shell at all, and neither passwords nor form data are saved
  into the teammate's store (`IsPasswordAutosaveEnabled`,
  `IsGeneralAutofillEnabled`). The desk reads the page with
  scripts in a content world of its own (WebKitGTK's named script world on
  Linux), which the page's scripts cannot see or change, and a password
  field's value is never answered to the teammate.
- **On Windows, the desk's world is Chromium's isolated world.** WebView2
  has no content worlds in its API, and its `ExecuteScript` runs in the
  page's own world, where the page's scripts could read a read's refs out of
  a global, re-point a ref at another element (so a click meant for Cancel
  lands on Delete), or replace `JSON.stringify`, `Map` or a prototype the
  desk's scripts call, and so forge or read what they answer. The desk never
  runs a script that way. It asks for an isolated world of its own in the
  main frame through the DevTools protocol on the page's own session
  (`CallDevToolsProtocolMethod`: `Page.createIsolatedWorld`, named
  `hotline-desk-browser`, without universal access), the mechanism
  Chromium's extensions' content scripts run in, and runs each read and act
  there (`Runtime.evaluate` with `awaitPromise` and `returnByValue`); the
  answer comes back as JSON over the protocol, not through the page. Chromium
  finds the world by its name, so the scripts in one document meet the refs
  the last one left, and a new document starts a fresh world, as WebKit's
  named world does on macOS. So a hostile page can do nothing to the desk's
  scripts on Windows that it cannot on macOS: it shares the DOM with them,
  as on every platform (it can change what a read sees, as it can change its
  own page), and never their variables or built-ins. If the world cannot be
  made the read fails; there is no fallback into the page's world. What does
  differ on Windows: the fallback click (`CLICK`) runs as a user gesture
  (`userGesture`), as WebKit runs every script the desk runs, but a read or
  any other act does not, so a read never hands the page a gesture; the
  only script the desk puts in the page's own world is the passkey refusal
  below, which a page can see and undo, reaching no authenticator for it;
  the desk drives the page with a handful of protocol methods
  (`Page.getFrameTree`, `Page.createIsolatedWorld`, `Runtime.evaluate`,
  `Input.dispatchMouseEvent`, `Input.dispatchKeyEvent`, `Page.enable`,
  `Page.setInterceptFileChooserDialog`, `Page.setDocumentContent` for the
  certificate warning, `WebAuthn.enable`), never `Runtime.enable`, whose
  console reporting a page can notice; neither the page nor the teammate
  chooses a method or its parameters, the teammate's words reaching only the
  `A` a script reads, as JSON. The person cannot open DevTools on the page
  (Tauri leaves them off in a release build); the protocol the desk uses is
  WebView2's in-process one and listens on no port.
- **What a page says is data.** The tool's description says so, as
  `web_search`'s does.

- **The pane.** The PIP's click opens the teammate's browser in a window of
  its own: Hotline's bar (`ui/browser.html`) above the page, as two web views.
  The `browser-bar` capability names only the bar's web view
  (`browser-*-bar`), and reaches only `browser_bar_state`, `browser_bar_take`,
  `browser_bar_go` and `browser_bar_trust` and window dragging; the page's web view is named by
  no capability. While the teammate drives, a clear view of Hotline's own
  class (`HotlineBrowserShield`) over the page takes the watcher's clicks and
  scrolls and does nothing with them (a plain view would hand them up to the
  window, which passes them to the page), and the page loses keyboard focus,
  so watching never moves the page. On Linux the shield is an input-only GTK
  event box in the page's overlay that stops the same events. Take control
  (`browser_bar_take`) sets the teammate's browser to the person and lifts
  the shield, from the page and an open popup; until Give it back, the
  teammate may read the page but every move it asks for is refused. The
  same take-over is on the wire for the owner alone (below). Closing the
  pane while the person has control hands
  it back as Give it back would, so the teammate's calls do not wait on a
  pane nobody sees. The bar's own back, forward, reload and address act
  only while the person has it. An address typed there is the person's own:
  it goes through the gate's page rule, a local one opens with no card
  (above), and the desk's own ports never do.
- **Logins in the desk browser.** Secrets are granted to the teammate
  (`persona.secrets`), not its computer. `browser fill` with `secret`
  `NAME.username`, `NAME.password` or `NAME.code` is typed by the desk only
  when the page's origin fits one of the login's sites by the computer's
  rule (same scheme and port, the host or a subdomain of it), only into a
  field made for that part, and the answer names the secret, never its
  value. A variable is never typed into a page, and a passkey is not typed
  at all. An ask-me login raises a card on the teammate's chat (Approve,
  Allow for 10 minutes, Deny) and nothing is typed until it is answered;
  Approve lets the rest of that sign-in fill for a minute.
  - *Which field takes which part* (`Field::takes` in
    `hotline-core/src/browser.rs`). Only an `<input>` takes any part; a
    text area, a contenteditable element, a select or anything else takes
    none, and neither does a search box: `type=search`, `role=searchbox`,
    inside a `role=search` landmark or `<search>`, or a field whose name,
    id, label, placeholder or ARIA label has `search` in a word or is the
    word `q` or `query`.
    - `.password` goes only into a password field (`type=password`).
    - `.code` goes into a password field, or a one-time-code field: a text,
      tel or number input whose `autocomplete` is `one-time-code` (past
      `section-*`, address and contact-kind tokens, `on`, `off` and
      `webauthn`), or, with no other `autocomplete` purpose, that takes
      digits (`inputmode=numeric`, or type tel or number) and is named or
      labelled like a code: `otp`, `mfa` or `code` as a word or at either end
      of one, or `one-time`, `totp`, `two-factor`, `2fa`, `passcode`,
      `verification`, `verify`, `authenticat…` or `authcode` anywhere, and
      none of zip, postal, promo, coupon, discount, gift, voucher, referral,
      invite, country, area, card, CVV or CVC.
    - `.username` goes into a text, email or tel input whose `autocomplete`
      is `username` or `email`, or, with no other `autocomplete` purpose, an
      email input or a text input whose form has a password field. A text
      field outside any form is a username field only by its
      `autocomplete`.

    A password goes only into a field the page masks, and never into a
    one-time-code field, which shows what it holds. Anything else is
    refused before the vault is read or a card raised: "e7 is a search
    field, and GH.password goes only into a password field. Nothing was
    typed." The page reads the field's facts with a script in the desk's
    world (`browser/field.js`) and the core decides; the desk then sends
    those facts with the value (`Act::FillSecret`), and the page script
    (`browser/act.js`) reads them again as it types and types nothing if
    the field changed, is not an input, is a search field, or is not a
    password field for a password. The pointer's look before the act is
    sent the ref alone. Refs come from the main frame only, so a value is
    never typed into a frame.
  - *What is redacted where.* The values hidden are those the vault
    supplies for the teammate's granted secrets (`Hidden` in
    `session/browser.rs`): a login's password, its TOTP seed and the codes
    the seed makes for the step before, now and the step after, a
    variable's value and a passkey's private key; values shorter than four
    characters are not looked for. A login's username is not: sites show
    it back as who is signed in. The vault is read once per `browser` call
    on a blocking thread (`spawn_blocking`), never cached, so a changed
    value or a grant taken back is hidden or let go at the next call; a
    vault that cannot be read answers the call an error and the page
    nothing. Each value is replaced by `[redacted NAME]` as it is and as a
    link writes it: a word with `%` or `+` in it is percent-decoded (`+` as
    a space and as itself), and one that carries a value is answered
    decoded with the value hidden. That covers every word the agent is
    answered: a text or links read before it is cut into parts; the page
    line after navigate, back, forward, reload, every act and a secret's
    fill (`Page:` title and `URL:`); an act's note (`describe()` names a
    field and an editable area by its label, never its value or text, and
    the core hides values in whatever the note still says); `wait_for`'s
    answer; and every error, as a load the gate refused naming its
    address. A `wait_for` whose text the page found only inside a value
    (its text with the values hidden no longer has it) answers as one that
    ran out, at the time it would have, so it cannot spell a value out a
    guess at a time. A `screenshot`, a full-page look and `send_file` with
    source `browser` are refused while a value shows on the page outside a
    masked password field, and every read, picture and wait is refused from
    a typed password or code to the next page (above, Secrets a teammate
    uses without seeing): the page answers its rendered text (with open
    shadow roots and frames of its own origin) and the value of every field
    but a hidden one and a password field it keeps masked
    (`browser/showing.js`), the core looks for the values in that before
    and after the picture is taken, and the picture is dropped if one
    showed either time. The values themselves are never sent into a page
    for any of this, and none is logged. The PIP's and the phone's
    snapshots are the person's view and are not redacted.
  - *Residual risk.* A value the page shows inside another origin's frame,
    or drawn into a canvas or an image, is not seen by the picture check;
    the desk never types one there, so only a site that echoes it would.
    A page that unmasks a password field between the check and the picture
    is caught by the check after it, not prevented. Redaction confirms a
    guess: an agent that types a guess into a field and reads it back as
    `[redacted NAME]` learns it guessed right. An unusual sign-in form
    (a password in a field that is not `type=password`, a username field
    with no `autocomplete`, outside any form) is refused, and the person
    signs in themselves.
- **Passkeys in the desk browser.** A page's `navigator.credentials.get()`
  and `create()` are answered by the desk with the teammate's own passkey
  from the vault, never Apple's. A script in the page's world, in every
  frame, before the page's own scripts (`browser/passkeys.js`), replaces
  them with a message to a reply handler (`browser/passkeys.rs`). The
  handler takes the caller's origin only from WebKit's
  `frameInfo.securityOrigin` and the page's from the web view's own
  address, never from the message the page wrote, and hands the call to the
  core's authenticator (`hotline-core/src/browser/authenticator.rs`, the
  computer's ported; `session/browser_passkeys.rs`). The core refuses a
  frame of another site, an insecure origin, and a relying party the origin
  is not within; signs in with a granted passkey for that relying party
  only, after the card for an ask-me one (the logins' card: Approve, Allow
  for 10 minutes, Deny), and the page waits until it is answered. Making
  one needs the arming from the teammate's pane (`secrets.passkey.register`
  on a teammate with no computer arms its desk browser for one site for ten
  minutes) and the person's approval of the `passkey_ask` card the site's
  request raises; approved, the core mints a P-256 key, stores it in the
  vault under the armed name, ticks it for the teammate, and only then
  answers the page; denied, cancelled or run out, the page hears
  `NotAllowedError` and nothing is kept. Default: no passkey is reachable
  until one is granted, and nothing is made without an arming. Grant
  source: the teammate's `secrets`, the arming and the card. Enforcement:
  the core, outside the model; a revoked grant is read afresh at each call.
  A private key is made, kept and used in the desk's process only: the page
  gets a signature or a public key, the agent gets nothing (a page that
  showed one back would be redacted), and the key's debug form never shows
  it. Residual risk: whoever drives a page on a passkey's site — the agent
  included — can sign in with it, as with a login; the agent cannot reach
  the page's world, but the page itself can call the handler, which is the
  same as calling `navigator.credentials`; a frame inside a frame of another
  site that shares the top page's origin is answered as the top page.
  Conditional (autofill) requests stay pending. The real-site check is by
  hand (webauthn.io). **Linux has none of this**: WebKitGTK hands a script
  message's reply handler no frame and no security origin, so the one rule
  the handler stands on, an origin from WebKit and never from the page,
  cannot be kept. The script is not added there, no passkey is reachable
  from a Linux desk browser, and WebKitGTK itself has no
  `navigator.credentials` for a site to ask. **Windows has none either**:
  WebView2's script messages carry no origin the desk could stand on, and
  WebView2's own WebAuthn would answer a page with the person's Windows
  Hello and security keys, which are not the teammate's. So the desk puts
  Chromium's virtual authenticator environment, with no authenticator in
  it, in front of every page and popup (`WebAuthn.enable`, without its UI):
  no passkey call reaches the person's authenticators, and Windows shows no
  prompt. A script in the page's world, before its own
  (`edge::NO_PASSKEYS`), refuses a passkey `get()` or `create()` at once
  with `NotAllowedError`, so a site moves on to its other sign-ins rather
  than wait; a page that undoes it reaches the empty environment, which
  answers nothing.
- **What it is told.** A teammate with no computer is told in its preamble
  that it has a browser of its own only when this desk installed one as
  its session started (`Room::desk_browser`), so a `hotline serve` without
  the browser's packages and a platform the app has none for never promise
  one.
- **On a server, the browser is a process of its own.** `hotline serve`
  never links GTK or WebKit. Beside it, `hotline-browser`
  (`crates/hotline-browser`) runs the Linux desk browser: the app's own
  `linux.rs`, `linux/hands.rs`, `trust.rs`, `asks.rs`, `guard.rs`,
  `full_page.rs` and page scripts, compiled from where they are, with
  WebKit's signals in place of Tauri's hooks. The desk installs it only when
  `hotline-browser --probe` runs (its libraries load, Xvfb is on `PATH`)
  and names the desk's own version, and starts it at a teammate's first
  page, handing it one end of a socket pair; nothing else reaches it, and
  calls, answers and the gate's asks cross as JSON lines
  (`hotline_browser_core::pipe`, re-exported as `hotline_core::browser::pipe`;
  the helper links that small crate and never the core). The gate stays the desk's: WebKit holds
  every load of every frame (`decide-policy`) until the desk's `Gate`
  answers over the pipe (`Gate::admits_frame`, as the Linux app asks it),
  because only the desk knows its own listeners and computers. It draws on
  an Xvfb of its own, which would let any process that connects read its
  windows and type into them, and which listens on Linux's abstract socket
  namespace even with `-nolisten unix`: so it starts with `-auth` and a
  16-byte random cookie in a 0600 file under a 0700 directory of the
  desk's account, and refuses every client without it. Its first process
  only reaps (a child subreaper), so WebKit's processes and the display never
  linger as zombies, even under a desk that is a container's process 1; the
  display dies with the browser (`PR_SET_PDEATHSIG`), and the browser with
  the reaper. The helper runs in a process group of its own, and when its
  first process is gone the desk kills what is left in that group and reaps
  what of it was left to the desk, so even a reaper killed outright leaves
  nothing. If the helper dies the teammate's call says so and the next
  page starts it again, but not at once after a run of deaths: each stop
  or failed start in a row makes the next start wait twice as long, from
  1 s to a minute, and a page asked for meanwhile is refused with how long
  (a helper that ran three minutes before it stopped starts the count
  again), so a helper that crashes as it starts cannot be made to start an
  X display and WebKit at every page. WebKit draws without the GPU and
  keeps one web process per teammate (no page or process cache). Its
  standard error reaches the desk's log as `[browser]` lines, less GTK's
  and WebKit's known warnings about a display with no session, which say
  nothing to an operator. A server has no pane, so there is no shield;
  Visit anyway is the owner's `browser.visit_anyway` from the phone or a
  linked desktop (below), and the warning page says so rather than "above".
  A page's file picker never opens, even while the person has control,
  since it would open where nobody can see it, and the teammate is told
  that no file can be uploaded from this browser. Each teammate's storage is `desk-browser/<hash>` under the
  room, as on the Linux app, wiped with the teammate.
- **A debug switch stays in debug.** `HOTLINE_BROWSER_SHOW`, which shows a
  teammate's window from the start, is read only in a debug build.
- **The PIP and the phone see snapshots.** `browser.snapshot` answers the
  last JPEG the desk took after a teammate's move; the phone seat may read it,
  as it reads the conversation the page came up in. Asked `fresh` while the
  person has the browser taken over, the desk pictures the page again, at
  most every 250 ms; while the teammate drives, `fresh` pictures nothing.
- **The owner's phone drives it as the pane does.** `browser.take_over`,
  `browser.hand_back`, `browser.input`, `browser.step`, `browser.go` and
  `browser.visit_anyway` are the owner's and the local desk's
  (`Seat::permits`, and the owner's hello says `browserDrive` and
  `browserVisitAnyway`); a companion phone is refused them all, as it is
  the pane. A desktop linked to the desk drives it through the same
  commands, as its owner seat, from the window's viewer of the browser. Take over from the wire is the bar's
  own change (`Room::browser_take`): the phase the teammate's calls are
  refused by, and the pane's shield and file-picker rule with it. Input,
  steps and addresses are refused while the teammate drives ("Take over
  first"), so the phone never moves a page the teammate is moving. A tap is
  the platform's own click at a point checked to lie on the page, and a key
  is the platform's own key event for one `press` knows; text is put where
  the focus is in the page's main frame by the desk's own script, as typing
  would (`browser/person.js`), and a scroll, bounded, is the desk's script
  scrolling what is under the point. An address goes as one
  typed in the bar does: http or https only, a local one allowed for that
  teammate with no card, the desk's own ports never, and every load still
  asked of the gate. Visit anyway from away is the bar's own, through
  `DeskBrowser::visit_anyway` and the same trust code: refused while the
  teammate drives, it lets through only the certificate the last load was
  refused on, by its hash, for that teammate, host and port, until the desk
  stops, and loads the page again. A desk with no browser answers that it
  keeps none.
- **A server's browser is a live screen, driven by the owner alone.**
  (task-390.) Each teammate's page is a window of its own on the helper's
  display, at its origin, its pixels kept in a pixmap of its own (Composite),
  and streamed to a viewer as the computer streams its screen: damaged
  rectangles as PNGs, at `/v2/browser/{personaId}/ws` behind the same Noise
  binding, device grants and envelopes as `/v2/computer/…`, and on a linked
  desktop at the bridge's `/browser/{personaId}/ws` behind a viewer token
  minted for that persona's browser. The owner and a companion may watch;
  `control` is `Room::browser_take` and the owner's alone, a companion is
  refused it and anything that would move the page. The desk passes input on
  only from the seat that took control while the phase is the person's, and
  the helper drops it again unless the teammate's browser is taken
  (`Taken`), so a viewer that never took control moves nothing. Input is
  XTEST on the helper's own display, which only the helper's cookie opens;
  before each gesture the person's hands raise the driven page's window and
  give it the keyboard, so a key meant for one teammate's page never lands
  in another's. The desk reaches the helper's screens through a Unix socket
  in the helper's private folder (mode 0700, beside the display's cookie),
  so no other user can open one. Loads still go through the gate, the bar's
  commands are still the wire's, and file pickers still never open. A seat
  that drove and vanished hands the browser back after ten seconds unless
  the person took it again, so a teammate never waits on a phone that went
  away. The helper's pages hide WebKit's overlay scrollbars (a user style
  sheet; they take no room), which otherwise repaint forever once a pointer
  has been over the page.
  Residual: what the person types from the phone reaches the page as
  typed, a password included, as it would at the desk; it is never written
  to the tape or the log, and only the page pictured after it is answered.
## The person's own browser

`open_link` opens a web link in the person's own browser on this desk
(`session/open_links.rs`). Default: only a full http or https link is ever
handed to the system's opener, and only while the person is at this desk's
desktop app does it open at once: their last line, in the teammate's
conversation or the work thread the call came from, came from the desktop
app here and names no other desk. Away from the desk (their phone, another
desk's window, a work thread they have not written in from here) nothing
opens in their browser through `open_link` without their Yes. The test is
their last line, so a turn the inbox woke after it is judged by it too. The call raises one yes-or-no card on every window and
phone of theirs, `Room::ask_card`'s question card, as `set_person_name`
does, naming the host first, then the browser, this desk and the link. It
stays up an hour, typed words never answer it, and the teammate may
withdraw it. Grant source: the person's Yes, held by the core with the link
and browser it showed (`Approves::OpenLink`), settled under the card-answer
lock (`Room::settle_open_link`) only while the asking session's lease is
current and the card has not expired; the desk then opens the link itself
and the teammate is told how that went. A No opens nothing. Jobs are never
served the tool (`JOB_WITHOUT`).

- **Residual risk:** this holds for `open_link` alone. A teammate whose
  shell runs outside the sandbox (whole-machine reach, or a harness's own
  shell) could open a browser by itself; it is told to use `open_link` and
  never to work around it with a shell, and that is guidance to the model.
  A workspace teammate's shell on macOS has no Launch Services lookup in its
  Seatbelt profile (`shell/macos.rs`), so for it the card is the way. A phone
  or window that may answer the person's cards may answer this one, and on a
  call it is read out and a spoken yes answers it, as for every question card
  (`session/call_cards.rs`).

## Web search over a SearXNG instance

`web_search` can also ask a SearXNG instance the person runs or chose. The
desk sends it `GET <instance>/search?q=<query>&format=json`, with
`language` and `time_range` when the query has them, and nothing else. No
tool, path or lease is new: it is one more provider behind the same
`web_search` handler, under the same web search policy and lease as the
hosted four. What changes is that the desk now contacts an address the
person typed. What holds it (`hotline-websearch` `searxng.rs` and
`Switches`):

- **Off until the person sets it up.** A desk with no `enabled` or `urls`
  in its `webSearch` setting, which is every desk before this, has SearXNG
  off: missing means off. It is on only when switched on *and* holding a
  URL; switching it on without one is refused, a hand-written setting that
  does is written off, and clearing the URL switches it off. A teammate's
  `some` policy that names `searxng` narrows; it never turns it on. An
  older build ignores `enabled` and `urls`, and its own switch write drops
  them, so a downgrade leaves SearXNG off.
- **The person's address, never a teammate's.** The URL is set by
  `websearch.set_url` or `settings.update`'s `webSearch`, both owner or
  local desk only, both checked by the same rules. A teammate has no
  command that writes it, and the model chooses only `q`, which is encoded
  into the query string.
- **What the URL may be.** http or https, a host, an optional path; no user
  or password (a key belongs in the keychain), no query (the search writes
  its own), no fragment, no control character, at most 2,048 characters.
  Any host: `localhost`, an address on this network and a public instance
  alike. This is the call this change makes, and it differs from link
  previews on purpose: there a teammate's message picks the address, so
  only https on the internet is read; here the person types it on the
  desk, and a SearXNG on this machine or the home network, over plain http,
  is the usual home. It is the same call an MCP tool source's URL makes.
- **The key stays a key.** It is kept as the hosted providers' keys are,
  in the OS credential store with a reference in `vault/websearch/`, never
  in the room stream, a setting or any answer. It is sent only to the
  instance, as `Authorization: Bearer` (what oauth2-proxy and token
  gateways take) and as `X-API-Key` (what LibreChat's SearXNG client sends,
  so an instance set up for it works unchanged). Never in the URL, where an
  access log would keep it.
- **Redirects stay on the instance's host.** At most three, and only to
  the host the person named; anything else fails the search and says so.
  `reqwest` strips `Authorization` on a redirect to another host but not
  `X-API-Key`, so this is what keeps the key from following one away.
- **What comes back is data.** The answer is read to at most 8 MB in the
  5 s every provider has, each snippet cut to 500 characters, and cleaned,
  ranked and fused with the others as theirs are. A failure tells the
  person what to fix (JSON off is a 403: add `json` under `search.formats`
  in `settings.yml`; out of reach; a key refused) without the instance's
  address or the key.

Residual: an instance reached over http off this machine sees the queries,
and the key when there is one, cross the network in the clear; use https
for an instance that is not on this machine. Once it is on, every teammate
whose policy inherits the desk's switches sends its queries to the
instance, and its results are only as trustworthy as the engines it asks.
The URL is a room setting and travels where settings do; it holds no
credential by construction.

| Boundary | Proof |
| --- | --- |
| Off by default and on only when switched on with a URL; a teammate's policy cannot turn it on; clearing the URL switches it off | `hotline-websearch/src/tests.rs` `searxng_is_on_only_when_switched_on_with_its_url`; `mcp/server.rs` `searxng_is_never_asked_until_the_desk_switches_it_on_with_its_url` |
| The URL is http or https with a host, never a user, password, query or fragment, on the wire and in a hand-written setting alike; only the desk and owner seats set it | `hotline-websearch/src/tests.rs` `an_instance_url_is_http_or_https_with_a_host_and_nothing_secret`, `the_desk_setting_reads_leniently_and_is_written_in_one_shape`; `wire/tests/settings.rs` `searxng_needs_its_url_before_it_is_on_and_its_key_never_leaves_the_vault`, `only_the_desk_and_owner_seats_may_touch_web_search_settings` |
| The key is kept in the vault, sent to the instance in headers alone, and never answered or shown to the model | `hotline-websearch/src/tests.rs` `searxng_sends_a_key_as_a_bearer_and_an_api_key_header_never_in_the_url`; `mcp/server.rs` `a_searxng_instance_switched_on_joins_the_search_and_its_key_stays_in_headers`; `wire/tests/settings.rs` `searxng_needs_its_url_before_it_is_on_and_its_key_never_leaves_the_vault` |
| A redirect off the instance (another host, port or scheme) is not followed | `hotline-websearch/src/tests.rs` `searxng_follows_a_redirect_only_within_the_instance`, `hotline-websearch/src/searxng.rs` `a_redirect_stays_at_the_instance_or_is_not_followed` |
| JSON off, an unreachable instance and an answer that is not JSON each say what to fix, without the address or the key | `hotline-websearch/src/tests.rs` `searxng_with_json_off_says_how_to_turn_it_on`, `searxng_unreachable_or_not_json_says_so_without_its_address`; `mcp/server.rs` `a_searxng_instance_with_json_off_or_out_of_reach_says_what_to_fix` |
| The Tools pane's switch waits for a URL, saves the URL and key, and never draws the key back | `ui/tests/web-search-settings.test.tsx` |

## Where an MCP server's sign-in may connect

An HTTP MCP server that signs in with an account publishes metadata naming
the hosts its sign-in is done at, and the desk sends them requests:
discovery, client registration, the token exchange and each refresh. Left
alone, a server on the internet could aim those at this computer or the
network it is on (RUSTSEC-2026-0457). A server the person runs on that
network has to reach its neighbours. No teammate capability changes: a
teammate cannot add a server or start a sign-in, and what a granted server
may do is unchanged. What is decided is where the desk itself connects on a
server's word (`hotline-mcp` `oauth/reach.rs`):

- **The server's own address decides, per server.** The URL the person
  typed is placed once for each sign-in client. *On the internet*: a public
  IP address, a name that answers any public address, or a name that
  answers nothing. *On this computer or network*: a loopback or private IP
  address (RFC 1918, a tailnet's `100.64.0.0/10`, unique-local IPv6), or a
  name that answers no public address and at least one of those. IPv6 that
  carries IPv4 (mapped, compatible, NAT64, 6to4) is judged as the IPv4
  address it reaches, so `::ffff:10.0.0.9` is `10.0.0.9`.
- **On the internet: public addresses only.** Discovery, registration, the
  token endpoint and every redirect of theirs. A name that answers both
  kinds is on the internet, and only its public addresses are connected to.
- **On this computer or network: private addresses too**, and loopback
  ones when the server is itself on loopback. Its metadata may name an
  authorization server beside it or one on the internet.
- **Never link-local or reserved.** `169.254.0.0/16` (where a cloud keeps
  instance metadata), `fe80::/10`, the unspecified, broadcast and multicast
  addresses and the reserved ranges are connected to for no server, bar a
  server's own address when its URL is that IP address.
- **Judged where the connection is made.** Every sign-in request goes
  through one HTTP client whose name lookups hand the connector only the
  addresses the rule admits, so the address judged is the address
  connected to; a URL whose host is an IP address, which needs no lookup,
  is judged before each request and at each redirect. A name that answers
  the internet when the server is placed and a private address when the
  connection is made (DNS rebinding) is therefore refused at the
  connection. The other way round, a name placed on a private network is
  held to the addresses it answered then and is never asked for again by
  that client, so what the internet later serves under the name is never
  read with the network in reach. Such a client connects directly, past any
  configured proxy, which would look the name up for itself.
- **Refused in words.** A server on the internet that is refused reads
  "MCP OAuth sign-in refused: this server is on the internet but points to
  a private network address." Where its token or registration endpoint
  would connect is asked when discovery ends, so that is said before a
  client is registered or a browser opens, not after the person has signed
  in.

The classes of address are rmcp's own, repeated because its type is private
and tested against the table rmcp tests its own by, so the two agree on
what an address is. rmcp's check of a URL's spelling still runs before any
request, and what it refuses there stays refused.

Residual. The rule covers sign-in's requests, not the MCP connection: that
goes to the URL the person typed, wherever it resolves, as it always has,
and carries the sign-in's token there. Outside loopback that URL is https,
so a host must hold a certificate for the name before anything it answers
is read; whoever owns a name can still point it at a private address and
have the desk open a connection there. rmcp refuses, by spelling alone, a
metadata document or authorization server named by a loopback or private
IP address unless it and the server are both on loopback, and only its own
client can relax that: such an authorization server is given a host name. A
server at a link-local IP address reaches itself and the internet and no
neighbour. A sign-in on the internet goes through a configured proxy as the
desk's other requests do, and the proxy looks names up itself, so there
only an IP address in a URL, and the endpoints asked about when discovery
ends, are judged here, as with rmcp's own client. The proxy's own host is
left unjudged only when the environment names it (`HTTPS_PROXY` and its
kin): one the system's settings name by host name, at a private address,
is refused like any private address, in the same words, and sign-in to a
server on the internet fails there. The token exchange and a refresh are
refused like the rest but rmcp keeps no cause for them, so a name that
turned inward after discovery reads as a failed exchange.

| Boundary | Proof |
| --- | --- |
| An address is classed as rmcp classes it, IPv6 that carries IPv4 by the IPv4 address; a server at an IP address is placed by it, one by name by what the name answers, a name of both kinds on the internet | `hotline-mcp/src/oauth/reach.rs` `an_address_is_classed_as_rmcp_classes_it`, `a_server_at_an_ip_address_is_placed_by_that_address`, `a_server_by_name_is_placed_by_what_its_name_answers` |
| A server on the internet that points discovery, registration or the token exchange at a loopback, private, tailnet or link-local address, by IP address or by name, is refused in the person's words with no connection made to it | `mcp/tests.rs` `a_server_on_the_internet_that_points_sign_in_at_a_private_address_is_refused_unconnected`; `hotline-mcp/src/oauth/reach.rs` `a_server_on_the_internet_connects_to_public_addresses_only`, `where_a_request_would_connect_can_be_asked_before_it_is_made`; `hotline-mcp/src/oauth.rs` `an_authorization_server_at_a_private_ip_address_reads_as_refused_from_the_internet` |
| A name that changes its answer between the check and the connection gains nothing, either way round | `mcp/tests.rs` `a_name_that_moves_inward_after_it_was_checked_is_never_connected_to`; `hotline-mcp/src/oauth/reach.rs` `a_name_that_changes_its_answer_gains_nothing`; `hotline-mcp/src/oauth.rs` `a_server_on_the_internet_whose_name_moves_inward_is_refused_in_plain_words` |
| A server set up by name on a private network signs in (discovery, registration, the token exchange, a refresh) at the address it was checked at; one on loopback signs in end to end; its authorization server may be private or on the internet, never loopback for a server that is not, never link-local | `mcp/tests.rs` `a_server_named_on_a_private_network_signs_in_at_the_address_it_was_checked_at`, `oauth_discovery_dcr_native_callback_refresh_restart_and_mcp_call`; `hotline-mcp/src/oauth/reach.rs` `a_server_on_a_private_network_reaches_private_and_public_but_not_loopback` |
| A redirect is held to the same addresses as the request it answers | `mcp/tests.rs` `a_redirect_to_an_address_sign_in_may_not_use_is_not_followed` |
| A proxy named in the environment is connected to wherever it is, and nothing else is for that | `hotline-mcp/src/oauth/reach.rs` `a_proxy_in_the_environment_is_connected_to_wherever_it_is`, `a_proxy_is_named_by_its_host` |

## The regression matrix

Each row is one thing that must stay true, and the test that proves it
through the real handler. `make check` runs everything not marked
otherwise. When a change touches a row, the named test is the one to
extend; when a change adds a boundary, it adds a row.

| Must hold | Proof | Needs |
| --- | --- | --- |
| Automatic admission holds the membership writer before checking the grant and keeps the grant and link stable through the write. A pending admission cannot stop an earlier revocation. | `remote/link/membership.rs` `admission_waiting_for_a_membership_writer_does_not_block_revocation`, `join_over_refuses_commit_on_grant_revocation_only_mid_flight`, `admit_joiner_and_revoke_serialize_with_independent_barriers`, `admit_joiner_and_claim_link_never_deadlock_with_independent_barriers` | — |
| Changing the Relay cannot switch communications back on. Conflicting values at the same signed setting revision resolve to Off or a cleared Relay at a higher revision. | `remote/members/tests.rs` `comms_seq_preserves_off_across_relay_churn_restart_and_equal_seq_conflicts`, `equal_relay_seq_active_vs_clear_conflict_bumps_relay_seq` | — |
| All includes current and future shared servers. A standing Always grant triggers a warning on expansion to All even without local servers. A selected gateway counts as attached only under its exact ID. | `session/consent/tests.rs` `always_warns_on_granting_all_without_local_servers_but_not_narrowing_to_a_shared_one`, `hotline-mcp/src/lib.rs` `attaching_a_selected_gateway_clears_only_its_own_missing_entry` | — |
| A Space's member list is the same on every desk whatever order its records arrive in; a forged, altered or foreign record is not in it; a removal beats an admission whichever arrives first, a stale list brings nobody back, and only a new admission naming the removal returns a key; only a desktop signs for others | `hotline-room/src/members/tests.rs` `every_order_of_arrival_reaches_the_same_list`, `a_forged_or_altered_record_is_not_in_the_list`, `a_record_of_another_space_another_root_or_another_format_is_not_in_the_list`, `a_removal_beats_an_admission_whichever_arrives_first_and_only_a_new_admission_naming_it_returns`, `a_stale_list_merged_after_a_removal_brings_nobody_back`, `only_a_desktop_signs_for_others_and_a_server_signs_only_its_own_leaving`, `a_removed_desk_cannot_keep_itself_or_come_back_by_its_own_hand` | — |
| A member cannot make itself unremovable: a removal of a current member is never refused for room; only the communications switch and the signed Relay choice are settings; a key has one spelling; a full Space admits no more | `hotline-room/src/members/tests.rs` `a_member_that_fills_the_list_with_removals_can_still_be_removed`, `a_setting_is_the_comms_switch_and_a_key_has_one_spelling`, `a_full_space_admits_no_more_and_a_full_list_still_takes_a_removal` | — |
| A desk is in a Space only by founding it or by its own pairing; a Space is never given a second root, and a desk that founded one alone leaves it and joins the first | `hotline-room/src/members/tests.rs` `a_desk_is_in_a_space_only_by_founding_it_or_by_its_own_pairing`, `leaving_a_list_only_this_desk_was_ever_in_drops_its_root`; `remote/tests/space_members.rs` `a_desk_that_founded_a_second_root_alone_leaves_and_joins_the_first` | — |
| A member is seated by its kind: a desktop's key opens member desks as a desktop owner with no pairing, a server's key is refused an owner seat and a server opens no member desk, a phone that joined once opens a desk added later and only reads the list; only the desk and a desktop change a Space | `remote/tests/space_members.rs` `a_desktop_members_key_opens_a_member_desktop_and_a_member_server_as_a_desktop_owner_with_no_pairing`, `a_server_members_key_is_refused_an_owner_seat_and_a_server_opens_no_member_desk`, `a_phone_that_joined_once_opens_a_desk_another_desk_added_later_and_reads_the_list_it_enforces`, `a_companion_at_the_real_door_reads_no_list_and_changes_nothing_about_the_space`; `wire/tests/kinds.rs` `only_the_desk_and_a_desktop_change_a_space_and_only_the_desk_converts_one` | — |
| A desk added once is linked with by every other desk of the Space by itself; the list crosses only a channel between two of its members; only a desktop adds a desk, and only through a link both people just made (or auto-promotion backed by an existing owner pairing) | `remote/tests/link/members.rs` `two_servers_a_desktop_added_one_at_a_time_link_with_each_other_by_themselves`, `a_list_from_a_desk_that_is_not_a_member_or_of_another_space_is_dropped`, `a_server_adds_nobody_and_a_record_about_a_desk_that_did_not_pair_puts_it_nowhere`; `remote/link/membership.rs` `only_a_desktop_adds_a_desk_and_only_through_a_link_both_people_just_made` | — |
| A removed desk is cut off on every desk and no old record brings it back; its member key and its window's older key are refused and its sockets end, whichever way it was added; everything a compromised desk added leaves with it | `remote/tests/link/members.rs` `a_removed_desk_is_cut_off_on_every_desk_and_no_old_record_brings_it_back`, `a_desk_added_by_a_link_has_its_windows_older_pairing_ended_with_its_membership`, `an_older_pairing_between_two_desks_a_third_converted_ends_with_the_removed_member`; `remote/tests/space_members.rs` `a_removed_desks_member_key_and_its_older_window_key_are_refused_and_its_sockets_end`, `a_removed_phones_key_is_refused_on_every_desk_and_its_own_grant_goes_with_it`, `removing_a_compromised_desk_takes_everything_it_added_out_of_the_space_everywhere`; `desks.rs` `a_pairing_with_a_desk_the_space_removed_is_retired_and_the_others_are_kept`, `a_space_member_uses_the_canonical_member_row_and_refuses_local_forget` | — |
| A desk removed and added again in one merge has its old link, its grants and what waited for it ended first, and is linked with again only after, under its new admission; a member link is bound to the key, desk id and admission it was made under, and one of an earlier admission (or one an older build made, for a desk the list has admitted more than once) is refused at the door and in a dial, ended, and made again, however its end was held up or cut short by a restart; an end whose Always could not all be ended (one write failed, or the room could not be read whole) keeps the record and is tried again, so the desk admitted again inherits no Always and its next item is held for a card | `remote/tests/link/members.rs` `a_desk_removed_and_added_again_in_one_merge_is_linked_again_with_nothing_kept`, `a_link_of_an_earlier_admission_is_refused_while_its_end_is_held_up`, `a_restart_before_an_old_link_ended_ends_it_and_links_under_the_new_admission`, `an_old_link_whose_always_could_not_be_ended_is_kept_and_its_desk_inherits_nothing`; `session/consent/tests.rs` `an_unlinked_desks_always_is_not_forgotten_over_a_room_that_cannot_be_read_whole` | — |
| A desk removed while it was away learns of it from the first member it dials and leaves; removals handed back at a door count only from a member, only about this desk, and only when their signer still stands in this desk's own list | `remote/tests/link/members.rs` `a_desk_removed_while_it_was_away_learns_of_it_from_the_first_member_it_dials_and_leaves`, `removals_handed_back_count_only_from_a_member_and_only_about_this_desk`; `remote/tests/space_members.rs` `a_removal_of_this_desk_signed_by_a_desk_it_holds_removed_is_not_taken_at_the_door`, `a_desk_told_of_its_own_removal_leaves_at_once_and_keeps_its_teammates_own_pairings` | — |
| A revoke at one desk holds for a Space member until the key is added to the Space again; a removed desk is left out of a Space code; the list served to a phone is never more than it takes | `remote/tests/space_members.rs` `a_member_phone_revoked_at_a_desk_is_refused_there_until_it_is_added_to_the_space_again`, `revoking_a_tied_window_closes_both_live_owner_connections`, `two_removals_at_capacity_both_cut_off_live_access_and_reach_the_phone`, `a_retired_identity_survives_even_when_its_admission_will_not_fit`, `a_shared_id_removes_only_the_selected_key_and_refuses_a_mismatch`, `a_served_list_is_never_more_than_a_phone_takes_and_keeps_removals_then_members`; `remote/tests/space_phone.rs` `a_desk_removed_from_the_space_is_left_out_of_a_scan` | — |
| Confirmed links backed by existing owner pairings auto-promote into the Space on connect; the Space's switch is a setting that answers no first-contact card | `remote/tests/space_members.rs` `the_space_comms_switch_is_a_setting_and_answers_no_first_contact_card`, `a_desk_id_is_written_down_before_the_desk_signs_a_record_that_names_it`; `remote/tests/link/members.rs` `turning_the_spaces_messages_off_shuts_every_member_link_and_answers_no_card`, `a_space_linked_desk_by_desk_is_brought_together_once_then_adds_and_removes_for_every_desk` | — |
| Leaving a Space wipes what it gave and none of it is usable in the next; member records and the signing key are in no backup; a notice about the desk names no teammate and follows the quiet rule | `remote/tests/space_members.rs` `leaving_with_links_wipes_what_the_space_gave_and_none_of_it_is_usable_in_the_next_space`; `backup/tests.rs` `a_backup_carries_no_space_member_record_or_signing_key_and_a_restore_keeps_this_desks_own`; `push.rs` `a_notice_about_the_desk_names_no_teammate_and_follows_the_same_quiet_rule` | — |
| Antigravity on `agy acp` asks before each call of a client's MCP tool; the desk answers only a request of the desk's kind (`other`, never `execute` or a call carrying `CommandLine`) titled `Run mcp_hotline_<tool>` for one of its own tools, whose input fits that tool's own schema (plus agy's `toolSummary`), and only with the server's single approval. `agy acp` honours no `trust` or `alwaysAllow` on a server the client declares (probed on 1.5.27, as fields and as `_meta`), so the title is all it gives; the name is the person's own if their agy config also has a server named `hotline`, so each call let through must be answered by the desk's own endpoint by the time its step ends done, and the first that was not stops it for the session with one warning on the tape, every later request a card. It stops the same way, at once, on sight of any request or step of kind `other` titled `Run mcp_hotline_<rest>` whose `<rest>` is no desk tool: the desk's server renamed `hotline_<hex>` beside a person's own `hotline`, or a server of theirs named `hotline_post`, so no card-approved call to the renamed desk can cover a later one, and a call to the other server that ends failed cannot slip past the count. Accepted: until either sign shows, one call per session can still reach the person's own server under the desk's name. A command titled like a desk tool, another server's tool, a server named like the desk's, a request offering only a standing approval, and every other agent's request are cards; a step is the desk's kind on the tape only by the same test | `driver/acp/tests/antigravity.rs` `agys_ask_to_run_a_desk_tool_is_allowed_without_a_card_and_every_other_ask_is_a_card`, `only_a_desk_tools_single_approval_is_given_without_a_card`, `a_command_titled_as_a_desk_tool_is_a_card`, `a_command_titled_as_a_desk_tool_is_a_command_on_the_tape`, `a_desk_tool_let_through_is_confirmed_by_the_desk_or_every_ask_is_a_card_after`, `another_server_sharing_the_desks_name_stops_desk_tools_on_sight` (recorded: `tests/fixtures/acp/antigravity-agy-1.5.27-collision.jsonl`); `driver/acp/antigravity.rs` `agys_call_of_a_desk_tool_needs_its_kind_title_and_input`, `a_desk_approval_is_confirmed_by_the_desks_own_call_or_stops`, `another_server_under_the_desks_prefix_stops_approvals_on_sight` | — |
| A tool source a person adds or a teammate is granted can never take the desk's own server name: `hotline`, or one starting `hotline_` once lowercased with every character but `a`-`z` and `0`-`9` as `_`, is refused when saved ("Name reserved for Hotline"), never declared to an agent and never connected by Hotline Agent, for every agent | `wire/tests/settings.rs` `a_tool_source_named_like_hotlines_own_server_is_refused`; `hotline-room/src/mcp_servers.rs` `hotlines_name_and_prefix_are_reserved` | — |
| A session on the person's own `agy` started with any of `AGY_LLM_GATEWAY_URL`, `AGY_LLM_GATEWAY_PROXY_URL`, `AGY_LLM_GATEWAY_API_KEY`, `AGY_CA_CERT`, `AGY_PROXY_STRICT_SSL`, `AGY_CLI_DISABLE_SAFETY_FILTERING`, `AGY_CLI_ALLOW_AUTO_AGENT_MODE_WITHOUT_SANDBOX` set (inherited or given the teammate) writes one notice naming them, never their values, once as it starts; nothing is stripped | `driver/acp/antigravity.rs` `a_session_on_agy_names_the_variables_that_move_its_work` | — |
| Hotline installs no agent's CLI itself: Antigravity runs on the person's own `agy` at 1.5.26 or newer, found on the desk's PATH or where agy installs itself, else on the registry's packaged server; a copy an earlier build left in the data folder (`managed-agents/agy/<version>/agy`) is never run, not even asked its version | `driver/acp/registry.rs` `antigravity_runs_on_the_persons_agy_else_the_packaged_server_never_a_left_copy`; `driver/acp/updates/tests.rs` `antigravity_on_agy_shows_that_agys_version` | — |
| A program is looked up only in absolute PATH entries, for every agent: an empty or relative entry never finds one in the folder the desk runs from | `driver/acp/registry.rs` `a_relative_path_entry_finds_nothing` | — |
| Finalized device text uses the existing owner/local desk call authority; companions cannot start, commit or subscribe; duplicate commits and mixed input modes are refused; disconnect cancels further input; direct replies stay on the call thread and retain their spoken version, with no new grants or remote STT spend | `wire/tests/owner_handler.rs` `voice_is_owner_only_through_the_real_handler`; `tests/voice/direct.rs` `device_text_uses_the_call_thread_and_preserves_its_spoken_reply`; `voice/room/tests/text.rs` `finalized_text_skips_stt_and_cannot_replay_or_overtake_a_pending_turn`, `text_and_audio_calls_enforce_the_negotiated_mode_and_transcript_bounds`, `canceled_text_is_not_dispatched_and_disconnect_ends_its_bound_call`; `voice/room/tests/budgets.rs` `text_input_keeps_budget_gating_before_dispatch` | — |
| Agent harness updates are the owner's: a companion can neither list, check nor update them; an update runs only the command that belongs to where the harness is installed, never a guessed package manager | `wire/tests/owner_handler.rs` `harness_updates_are_the_owners_through_the_real_handler`; `driver/acp/updates/tests.rs` `an_npm_package_whose_npm_is_not_beside_it_is_not_given_another`, `a_cli_installed_its_own_way_is_updated_by_itself_or_not_at_all` | — |
| The desk's speech models are installed only when an owner or the desk asks: a companion can neither list, fetch, cancel, remove nor transcribe; every file is fetched at one commit and pinned by size and SHA-256, and a file that is not the pinned one throws the whole model away; a file is kept only under one of its engine's names, never a path the catalogue or download chooses; a cancelled download leaves nothing; an installed model is offered and chosen for hearing, a removed one is not; a damaged model is refused before the engine loads it | `wire/tests/owner_handler.rs` `the_desks_speech_models_are_the_owners_through_the_real_handler`; `tests/local_speech.rs` `a_model_is_downloaded_verified_offered_and_removed_only_when_the_owner_asks`; `hotline-voice/src/speech/local/tests.rs` `every_offered_model_is_its_engines_files_each_pinned_at_a_commit`; `hotline-voice/src/speech/local/tests.rs` `a_damaged_model_is_refused_before_the_engine_could_throw_on_it`, `a_model_is_installed_only_whole_and_under_its_own_name` | — |
| Running processes: a command still running when the teammate replies ends the turn at once and outlives it; a later turn is told of it and stops it; one that ends on its own wakes the teammate once, and on a live call the front says that turn's reply; a wake answered with nothing leaves no bubble, no notice and the teammate at rest; a session stop and a grant change kill it; a fifth command is refused naming the four; a process is never waited on and a stop asked for wakes nobody, taking its whole process group; a call goes listening at the reply and is given no progress line while a process runs | `tests/processes.rs` `running_process_a_server_left_running_ends_the_turn_and_a_later_turn_stops_it`, `running_process_that_ends_on_its_own_wakes_the_teammate_once`, `running_process_whose_end_is_answered_with_nothing_leaves_no_bubble`, `running_process_dies_with_its_stopped_session`, `running_process_dies_when_its_grant_is_revoked`; `running_process_serve_open_and_stop_end_to_end`; `tests/voice/processes.rs` `running_process_that_ends_during_a_call_is_said_on_the_call`, `running_process_a_server_started_on_a_call_leaves_the_call_listening`; `session/jobs.rs` `running_process_a_fifth_command_is_refused_naming_the_four`, `running_process_is_inspected_and_cancelled_later_but_never_waited_on`, `running_process_that_ends_before_its_route_moves_still_wakes_once`; `tests/processes.rs` `process_chip_a_process_is_on_the_session_until_the_person_stops_it`, `process_chip_stop_is_refused_for_a_teammate_that_does_not_hold_it`, `process_chip_output_is_the_latest_of_what_it_wrote`; `wire/tests/seats.rs` `process_chip_only_the_desk_and_the_owner_reach_a_process` | Unix |
| ChatGPT and Copilot sign-ins migrate to the vault without signing out; failed writes preserve plaintext; deletion removes chunks; concurrent refresh spends a token once; missing sign-ins never start device flow | `providers/rig_login/tests.rs` `rig_login_a_0_42_copilot_dir_migrates_to_copilot_json_and_stays_signed_in`, `rig_login_a_failed_copilot_write_keeps_the_0_42_files`, `rig_login_a_0_42_chatgpt_auth_json_keeps_its_tokens`, `rig_login_two_clients_refreshing_at_once_spend_the_refresh_token_once`; `providers/rig_login/tests/vault.rs` `rig_vault_plaintext_auth_becomes_a_reference_on_first_read`, `rig_vault_keychain_failure_keeps_plaintext_and_asks_to_unlock`, `rig_vault_delete_removes_every_chunk`, `rig_vault_abandon_removes_copilot_chunks_and_reference`, `rig_vault_0_42_copilot_migrates_straight_into_the_keychain`, `rig_vault_s1_plaintext_copilot_migrates_into_the_keychain`, `rig_vault_failed_legacy_copilot_migration_keeps_both_files`; `tests/rig_upgrade.rs` `rig_upgrade_a_042_profile_keeps_both_signins_and_leaves_no_plaintext_tokens`; `tests/desk/logins.rs` `rig_vault_deleting_a_login_over_the_wire_removes_its_chunks`; `vault.rs` `a_copilot_login_begins_with_no_record`; `driver/rig/tests.rs` `a_chatgpt_turn_without_a_login_refuses_instead_of_starting_one`, `a_copilot_turn_without_a_login_refuses_instead_of_starting_one` | file-permission failure: Unix; native macOS keychain: manual before release |
| Workspace reach keeps another project's `.env` out of the read tool and the shell, over the wire, and the ledger says what is offered | `tests/desk/workspace.rs` `workspace_reach_keeps_another_projects_env_out_of_the_tools` | Linux with bubblewrap |
| Extra folders: granted and checked over the real wire, every refusal leaving the record as it was; in a real Hotline Agent turn a read-only folder is read and not changed, a writable one is changed, a path outside every grant and a link out of a folder are refused, and the confined shell is held the same way; narrowing or removing them over the wire is in force at the next tool call; a teammate without the field reaches none; a folder swapped for a link after it was granted opens nothing; a revoked handle refuses its folders; Seatbelt and bubblewrap grant each folder with its mode; Hotline's ACP callbacks honour the grants and a harness that takes `additionalDirectories` is handed them; a computer mounts them `:ro` unless writable, cannot have them covered by a declared mount, and is made again when the set changes; the preamble names them and who enforces them | `tests/folders.rs` `granted_folders_hold_the_real_tools_and_a_change_takes_them_back`, `a_folder_that_cannot_be_granted_is_refused_and_changes_nothing`; `hotline-tools/src/workspace/tests.rs` `a_granted_folder_is_read_by_absolute_path_and_changed_only_when_writable`, `a_path_outside_every_grant_or_out_through_a_link_is_refused`, `a_folder_swapped_for_a_link_or_never_granted_opens_nothing`, `a_revoked_handle_refuses_its_folders_too`, `whole_machine_reach_keeps_no_folder_wall`; `hotline-tools/src/shell/macos.rs` `granted_folders_are_in_the_profile_with_their_modes`, `granted_folders_are_open_to_the_shell_as_granted`; `hotline-tools/src/shell/linux.rs` `granted_folders_are_bound_with_their_modes_before_the_workspace`, `granted_folders_are_open_to_the_shell_as_granted`; `driver/acp/tests/session_new.rs` `acp_callbacks_honour_granted_folders`, `session_new_hands_the_granted_folders_to_a_harness_that_takes_them`; `computer/tests.rs` `granted_folders_are_mounted_read_only_unless_writable_and_cannot_be_covered`, `a_computer_made_with_other_folders_is_made_again`; `session/tests/preamble.rs` `the_preamble_names_the_granted_folders_and_who_enforces_them` | the shell rows: a Mac, or Linux with bubblewrap |
| A backup carries no secret, pairing, link or identity, and a restore keeps this desk's; a file this desk did not make comes back rebuilt from what each kind keeps, on Hotline Agent, in each teammate's own folder, under fresh ids, with nothing kept by an id inherited, and the desk held so nothing of it starts a turn, deletes a saved login, crosses a link or fetches a preview until the person lets it; no item id or file name from any record holds, reads, removes or serves a file outside the folder files are held in, and a linked desk can name neither; a hostile archive is refused before the room is touched; anything planted in `.restore/` is thrown away, puts back what it moved, and the desk opens; a backup made while turns write is one moment and follows no link at any step; a restore cut short finishes at the next start without losing a part, a swap that fails or is killed at any step, or killed or failed again while it is put back, leaves the room whole (the parts no backup has included), a restore is undone by its own safety backup, and a desk part that backup could not read refuses the restore and is named in a backup's `leftOut`; only the desk's own seat makes, reads or releases a backup | `backup/tests.rs` `a_backup_carries_no_secret_pairing_or_identity`, `a_file_not_made_here_comes_back_as_data_not_authority`, `a_foreign_teammate_keeps_only_what_its_kind_keeps`, `a_foreign_teammates_folder_cannot_climb_out_with_dot_dot`, `a_foreign_record_gets_no_folder_but_its_own`, `a_foreign_schedule_with_a_null_end_comes_back_ended`, `a_foreign_file_sets_no_search_server_or_limits`, `a_foreign_teammate_inherits_nothing_kept_by_its_id`, `a_teammate_named_like_a_field_takes_back_nothing_kept_set`, `a_cookie_card_with_odd_space_around_it_is_inert_too`, `a_restore_that_was_put_back_takes_back_its_hold`, `a_put_back_restore_leaves_an_earlier_hold_in_place`, `an_unreadable_plan_after_the_move_out_finishes_held`, `a_backup_is_recorded_by_the_bytes_written`, `an_id_that_spells_a_card_status_brings_back_no_share`, `an_id_that_spells_a_kind_keeps_the_team_and_one_that_spells_a_value_fails_closed`, `a_tape_under_an_upper_case_extension_brings_back_no_share`, `a_side_thread_under_an_upper_case_extension_is_rewritten`, `a_foreign_sign_in_card_names_no_secret_to_forget`, `a_foreign_file_turns_no_fetching_on_and_picks_no_model`, `a_foreign_inbox_item_whose_id_or_file_is_a_path_is_left_out`, `a_file_made_here_keeps_its_grants_and_the_record_survives_a_restore`, `a_forged_archive_cannot_bring_links_or_credentials`, `a_hostile_archive_is_refused_and_changes_nothing`, `a_planted_plan_alone_is_thrown_away_and_the_desk_opens`, `a_planted_plan_and_an_empty_folder_empty_nothing`, `a_planted_plan_without_its_backup_of_the_desk_is_thrown_away`, `a_planted_incoming_room_brings_no_link_or_credential`, `a_restore_thrown_away_midway_puts_back_what_it_moved_out`, `a_backup_made_while_turns_write_is_one_moment`, `a_file_swapped_for_a_link_after_the_walk_is_not_followed`, `a_folder_swapped_for_a_link_after_the_walk_is_not_followed`, `a_restore_cut_short_finishes_at_the_next_start`, `a_resumed_restore_keeps_a_part_the_room_did_not_have`, `a_swap_that_fails_puts_the_room_back_and_opens_it`, `a_swap_that_fails_at_any_step_keeps_every_part_of_the_room`, `a_restore_killed_at_any_step_finishes_at_the_next_start`, `putting_the_room_back_cut_short_at_any_step_finishes_whole`, `a_folder_that_cannot_be_read_is_named_in_what_a_backup_left_out`, `a_restore_over_a_folder_that_cannot_be_read_is_refused`, `an_entry_whose_details_cannot_be_read_is_named`, `a_restore_over_another_room_keeps_its_secrets_links_and_identity_and_backs_it_up_first`; `session/inbox/tests/newer.rs` `a_foreign_backups_inbox_item_wakes_nobody_until_the_person_lets_go`, `a_foreign_items_id_removes_no_folder_outside_the_room`, `an_items_id_in_the_desks_own_stream_removes_no_folder_outside_the_room`, `a_foreign_items_id_hands_no_teammate_files_from_outside_the_room`; `session/files_between.rs` `no_id_or_name_holds_a_file_outside_the_folder_files_are_held_in`; `session/links/tests/files.rs` `no_piece_is_given_of_a_file_named_by_a_path`; `link_preview.rs` `a_held_desk_shows_no_card_or_icon`; `wire/tests/cookie_asks/desk_browser.rs` `a_held_desk_forgets_no_login_until_let_go`; `session/peers/tests.rs` `a_held_desk_hands_on_no_restored_delivery_until_the_person_lets_go`; `session/links/tests/inbox.rs` `a_held_desk_sends_nothing_to_a_linked_desk_until_let_go`, `a_held_desk_shows_no_teammate_and_takes_nothing_from_a_linked_desk_until_let_go`, `a_held_desk_lands_no_fetching_item_until_let_go`, `a_linked_desk_names_no_folder_by_an_items_id_or_its_file_names`; `session/inbox/tests/pick_up.rs` `a_held_desk_takes_no_pick_up_after_the_persons_turn_until_let_go`; `session/exchanges/tests.rs` `a_held_desk_drives_no_restored_exchange_until_let_go`; `session/tests/cards.rs` `retry_on_a_restored_turn_hands_the_driver_no_path_the_file_chose`; `session/tests/restored.rs` `a_held_desk_fires_no_schedule_until_let_go`, `a_held_desk_sends_no_restored_chapter_for_its_note_until_let_go`; `wire/tests/asks.rs` `a_held_desk_hands_no_expired_card_to_its_teammate_until_let_go`; `wire/tests/backups.rs` `backups_are_the_desks_own_seat_alone`, `backups_through_the_real_handler_answer_the_desk_and_refuse_every_other_seat` | — |
| Workspace tools refuse parent paths and a path outside the wall; machine reach resolves them; the overflow directory is the one read outside | `hotline-tools/src/workspace/tests.rs` `parent_paths_are_rejected`, `reaching_the_machine_resolves_absolute_paths_and_parents`, `workspace_reach_can_read_the_teammates_overflow_directory`, `machine_reach_ignores_the_overflow_root` | — |
| A teammate draws only its own face: `make_face` writes its picture through the policy lock, refuses an unknown style, part, variant or slot and any colour but a `#rrggbb`, refuses over a picture the person chose, and is offered to neither a subagent run nor a voice front, on both drivers | `tests/mcp/faces.rs` `hotline_agent_makes_and_changes_its_own_face`, `an_acp_child_makes_and_changes_its_own_face`; `session/avatar/tests.rs` `only_the_teammates_own_threads_make_its_face`, `make_face_refuses_unknown_names_bad_colours_and_the_persons_choice` | — |
| A revoked workspace handle refuses reads and writes | `hotline-tools/src/workspace/tests.rs` `a_revoked_workspace_handle_refuses_reads_and_writes` | — |
| Confined shell: writes inside, refuses writes and reads outside including from child processes, private `/tmp`, private persistent home, no host environment, a home symlink cannot escape, synthetic parents read-only | `hotline-tools/src/shell/tests.rs` `workspace_reach_*`, `workspace_shell_*`, `a_private_home_symlink_cannot_create_files_outside`, `synthetic_parent_directories_are_read_only` | Linux with bubblewrap |
| Linux: the host's abstract Unix sockets are refused from Linux 6.12 and reported reachable before it; a path socket outside the workspace, `/run`, the host's `/tmp` and the desktop session's variables are not in the shell; TCP and the sockets a command binds itself still work | `hotline-tools/src/shell/linux.rs` `host_unix_sockets_and_the_desktop_session_are_out_of_reach`, `the_shell_keeps_tcp_and_the_sockets_it_makes_itself` | Linux with bubblewrap; the abstract check needs 6.12 and says so when skipped |
| Linux runtime exceptions expose executables, not neighbours, credentials or a redirected project | `hotline-tools/src/shell/linux.rs` `arbitrary_path_directories_do_not_grant_read_access`, `a_path_program_does_not_expose_its_neighbors_or_symlink_target_directory`, `home_toolchains_are_read_only_and_do_not_expose_credentials`, `redirected_installations_do_not_expose_other_projects` | Linux |
| macOS: availability requires real enforcement (probed until it first passes in a process and then reused; each command still runs under the sandbox and fails closed); aliases, symlinks and children cannot reach host data; no host environment or signals; hostile setup symlinks; helper services and control sockets denied; runtime exceptions exclude credentials and neighbours | `hotline-tools/src/shell/macos.rs` `availability_requires_real_enforcement`, `verified_sandbox_availability_is_cached`, `aliases_symlinks_and_children_cannot_access_host_data`, `host_process_environment_and_signals_are_not_available`, `private_scratch_and_hostile_setup_symlinks`, `host_helper_services_and_unix_control_sockets_are_denied`, `home_runtime_exceptions_do_not_include_credentials_or_neighbors`, `redirected_installations_never_grant_the_target` | a real Mac; these fail, not skip, without Seatbelt |
| A recorded workspace or granted folder survives a restart that renumbers volumes and still names only its directory: the identity of one directory is the same on every open, names a macOS volume by its UUID, and a volume without one by what it was mounted from, never the bare device number; a 0.50 beta's `dev:ino` record still opens what it opened and, with its device changed but its inode the same, is rebound by a start and rewritten for the record and the session, workspace and grant alike, and until then a computer start asks for that start; another directory at the recorded path is refused in either form and the record left as it was; where a teammate may write a folder above it, a link to another volume holding the recorded inode is refused | `hotline-tools/src/identity.rs` `one_directory_has_the_same_identity_on_every_open`, `a_record_in_the_older_form_is_compared_as_before`, `a_volume_without_a_uuid_is_named_by_what_it_was_mounted_from`; `hotline-support/src/file_identity_macos.rs` `a_directory_answers_its_volumes_uuid_and_devfs_none`; `hotline-support/src/file_identity_linux.rs` `the_same_directory_answers_the_same_id_and_procfs_none`; `hotline-tools/src/workspace/tests.rs` `a_record_in_the_older_form_opens_what_it_always_opened`; `session/agent.rs` `a_record_from_before_a_restart_opens_and_is_rewritten`, `another_directory_at_a_recorded_path_is_refused_in_either_form`, `a_record_inside_a_teammates_folder_is_rebound_only_on_its_own_volume`; `session/workspace_root.rs` `a_computer_waits_for_a_start_to_rebind_a_record_from_before_a_restart` | no test restarts a machine: the restart is planted as a device number one off; a FAT disk with serial 0 was checked by hand with `hdiutil` |
| A workspace stays the directory the person chose: on macOS the confined shell cannot remove, rename or replace its workspace, a writable folder or a folder above one, while everything inside stays changeable; under workspace reach a working directory that has become a link, or another directory than the recorded one (renamed away and remade, or reached through a folder above it renamed and replaced), is refused by the file tools, the shell, the skills writer and readers, ACP callbacks and `AGENTS.md`, a session start and a computer start before any of them acts, and a granted folder remade at its path is left out; a folder above it that is a link is followed; the person's choice records which directory it is and a client cannot set that; a workspace or grant not bound yet is bound and recorded at its first start, under the policy lock and before the session goes on, only when no confined teammate could replace it or a folder leading to it, and a newer choice made meanwhile wins; a bound workspace that is gone is not made again; an older grant that is now a link refuses the start; a computer is not made while its workspace or a folder sits inside a folder a confined teammate may change | `hotline-tools/src/shell/macos.rs` `writable_roots_cannot_be_removed_renamed_or_replaced`, `granted_folders_are_in_the_profile_with_their_modes`; `hotline-tools/src/shell/tests.rs` `the_shell_runs_nothing_in_a_root_changed_after_it_was_opened`, `a_directory_the_shell_cannot_check_refuses_the_launch`; `hotline-tools/src/workspace/tests.rs` `a_working_directory_replaced_by_a_link_is_not_opened_as_the_wall`, `a_changed_root_or_folder_is_refused_before_any_tool_acts`; `session/agent.rs` `a_teammate_whose_workspace_became_a_link_does_not_start_through_it`, `a_teammate_starts_only_in_the_directory_its_record_names`, `a_start_waits_for_a_grant_change_and_the_newer_choice_wins`, `a_start_does_not_go_on_with_access_taken_away_while_it_waited`, `a_threads_own_narrower_access_survives_the_binding`; `skills.rs` `skills_are_written_only_into_the_recorded_workspace`, `skills_are_read_only_from_the_recorded_workspace`; `driver/acp/tests/session_new.rs` `callbacks_and_agents_md_act_only_in_the_recorded_workspace`, `callbacks_and_agents_md_refuse_a_linked_root_unless_the_whole_machine_is_granted`; `computer/tests.rs` `a_computer_is_not_made_on_a_changed_workspace_or_folder`; `session/workspace_root.rs` `a_computer_is_not_started_on_a_changed_workspace`, `a_computer_is_not_made_inside_a_folder_a_teammate_can_change`, `unknown_ancestry_is_never_read_as_safe`; `wire/tests/personas.rs` `a_chosen_working_directory_that_is_a_link_is_kept_as_its_folder` | the Seatbelt test: a real Mac; the shell test: a Mac, or Linux with bubblewrap |
| macOS network stays available and package downloads land in private caches | `hotline-tools/src/shell/macos.rs` `ip_networking_still_works`, `public_dns_and_https_remain_available`, `package_downloads_use_private_caches` | a Mac and public registries; `--ignored` |
| Cancellation reaches the sandbox and everything it started; a deadline takes the whole tree; cancelling during sleep cannot run the next statement (50 repetitions) | `hotline-tools/src/shell/tests.rs` `cancellation_reaches_a_started_sandbox_and_its_children`, `a_deadline_takes_the_command_and_everything_it_started`, `cancellation_during_sleep_never_runs_the_next_statement`; `tests/steering.rs` `an_operator_cancels_a_running_shell_before_its_ninety_second_wait_finishes` | macOS and Linux; sandbox test on Linux needs bubblewrap |
| A new teammate gets no gateway server even with machine reach; grant changes rebuild the live tools; a revoked MCP tool refuses before calling its server | `tests/mcp.rs` `a_new_teammate_gets_no_gateway_tools_even_with_machine_reach`, `gateway_access_is_explicit_and_changes_rebuild_the_live_tools`; `hotline-mcp/src/lib.rs` `a_revoked_mcp_tool_refuses_before_calling_its_server` | — |
| Only the current lead's own session is offered `add_teammate`; its card shows the record as it would be made with the room's defaults; only the person's yes (desk or spoken) writes exactly that record, a no or a stale card writes nothing, and a demoted lead is refused at the call | `tests/call_threads/new_teammate.rs` `the_leads_card_makes_the_teammate_only_on_yes_with_the_rooms_defaults`, `a_teammate_that_does_not_lead_has_no_add_teammate`, `a_spoken_yes_on_a_call_adds_the_teammate` | — |
| Secrets never enter settings: OAuth client secrets and non-string env values are refused before the write; legacy plaintext is hidden and repaired | `tests/mcp.rs` `oauth_client_secrets_are_removed_before_mcp_settings_are_written`, `a_non_string_env_value_is_rejected_before_settings_are_written`; `tests/desk/logins.rs` `legacy_mcp_secrets_are_hidden_and_repair_removes_the_plaintext_history` | — |
| The ACP OAuth proxy requires its own bearer and a live lease | `driver/acp/tests/oauth_proxy.rs` `oauth_proxy_requires_its_own_bearer_and_a_live_grant` | — |
| Revocation evicts cached logins and retained Copilot transports refuse the next request; ChatGPT delete revokes each stored token once and deletes locally even if the provider fails | `providers/rig_login/tests/revoke.rs` `rig_revoke_copilot_retained_transport_stops_on_its_next_request`, `rig_revoke_chatgpt_forgets_retained_tokens_and_refuses_a_new_lookup`, `rig_revoke_a_refresh_in_flight_cannot_restore_the_login`; `tests/desk/logins.rs` `rig_revoke_delete_calls_provider_once_per_token_even_when_it_fails` | Provider revocation is best effort; already dispatched requests can finish |
| `open_link` hands the system's opener only a full http or https link. At this desk's desktop app (the person's last line came from it, in that conversation or work thread) it opens at once with no card; from a phone or another desk's window it opens nothing and raises one yes-or-no card naming the host, the browser, the desk and the link, which typed words never answer; the desk opens the link on the Yes and tells the teammate how it went, a No opens nothing, and a teammate without `open_link` is never told it can open the person's browser | `session/tests/open_links.rs` `away_a_link_waits_for_a_yes_and_the_desk_opens_it`, `a_no_opens_nothing_and_the_teammate_is_told`, `at_this_desk_a_link_opens_at_once_and_only_a_web_link_does`, `in_a_work_thread_the_persons_last_line_there_decides`; `session/tests/preamble.rs` `another_desks_window_survives_a_replay_and_asks_before_opening_this_browser`, `the_clock_says_the_persons_ask_opens_their_browser_at_once_here_and_on_a_card_away` | — |
| A desk browser page is never granted the microphone, the camera or any other permission it asks for, and is never left to WebKit's or WebView2's own question; its file picker opens only while the person has control, and the teammate's act that made it is refused with that said; a Mac before macOS 14 installs no desk browser and its teammates are not told of one; Linux and Windows install one | `hotline-app/src/browser/native/asks.rs` `media_and_every_other_ask_is_always_denied`, `the_file_picker_opens_only_while_the_person_has_control`; `hotline-app/src/browser/native/asks/apple.rs` `the_microphone_and_camera_are_always_denied_never_asked`; `hotline-core/src/browser.rs` `a_desk_browser_is_kept_only_on_macos_14_or_later`; `session/tests/preamble.rs` `the_preamble_says_who_where_how_far_and_when` | the delegate and signal wiring, and a page's real `getUserMedia` and file input, by hand in the Mac app; the Linux and Windows sides are not run on a Mac |
| On Windows the desk's reads and acts run in an isolated world of its own made through the DevTools protocol, never the page's; the teammate's store is a WebView2 environment on its own directory, made with Chromium's occlusion off and wry's own arguments kept; only a certificate Edge would let past is offered to the person, and only for the page's own load; a load that failed says why and one cancelled says nothing; every key the tool names is Chromium's own; a lent cookie without TLS is never sent as `SameSite=None`; a passkey call is refused in the page and reaches no authenticator | `hotline-app/src/browser/native/edge.rs` `a_script_runs_as_an_async_functions_body`, `the_desks_world_is_made_in_the_main_frame`, `an_evaluation_answers_its_string_or_what_it_threw`, `a_devtools_answer_is_its_result_or_its_message`, `a_teammates_store_keeps_wrys_arguments_and_never_backgrounds_its_page`, `only_a_certificate_edge_would_let_past_is_offered_to_the_person`, `a_certificate_error_is_the_pages_only_for_its_own_address`, `a_pem_certificate_is_its_der_bytes`, `a_load_that_failed_says_why_and_one_cancelled_says_nothing`, `every_key_the_tool_names_has_chromiums_key`, `a_click_moves_presses_and_lets_go_where_it_was_asked`, `a_lent_cookie_without_tls_is_never_sent_as_samesite_none`, `a_passkey_call_is_refused_in_the_page_and_nothing_else_is`, `a_viewport_is_its_css_size_in_the_windows_own_pixels` | the WebView2 calls (`win.rs`, `trust/win.rs`, `asks/win.rs`, the cookies' Windows side) are compiled and linted for Windows from the Mac (`scripts/precheck windows`) and run only by hand in a Windows VM |
| A teammate's `navigate` opens a local address only once the person allowed that host and port for that teammate, never the desk's own ports; once open, the page goes where it goes but never to the desk's own ports or a non-web scheme; a frame loads `about:srcdoc`, `data:` and `blob:` but never a file, the shell or the desk; the desk's ports are every listener of the process and every running computer, asked at the load, on any local address or any name | `hotline-browser-core/src/tests.rs` `the_gate_admits_every_web_page_but_the_desks_own_ports`, `a_frame_loads_what_a_browser_would_but_files_the_shell_and_the_desk`, `a_desk_port_is_refused_by_any_name_and_any_local_address_but_not_a_public_one`, `every_listener_of_the_process_and_every_running_computer_is_the_desks`; `hotline-support/src/listening.rs` `a_port_is_held_while_any_holder_of_it_is_kept`; `hotline-core/src/mcp/server/tests/desk_browser.rs` `a_local_page_waits_for_allow_and_then_opens_for_that_teammate_only`, `the_desks_own_ports_never_open_and_never_ask` | WebKit's own asking, the frame split and popups are checked by hand |
| Only the owner and the local desk take a teammate's desk browser over from the wire, drive it, visit past a refused certificate and hand it back; a companion phone is refused every one of those commands and changes nothing; input, steps and addresses are refused while the teammate drives and on a desk with no browser; while the owner's phone has it, the teammate's moves are refused and its reads go on, as for the pane's take-over; an address from away never opens the desk's own ports or a non-web scheme, and input of the wrong shape reaches nothing; a fresh picture is taken only while the person drives | `hotline-core/src/wire/tests/browser_drive.rs` `only_the_owner_and_the_desk_take_a_browser_over_and_drive_it`, `a_companion_phone_is_refused_every_driving_command`, `the_owners_phone_takes_over_taps_types_and_hands_back`, `the_owners_phone_visits_past_a_refused_certificate_only_with_control`, `an_address_from_away_meets_the_gate_and_bad_input_reaches_nothing`, `a_desk_with_no_browser_or_no_page_says_so`, `a_fresh_picture_is_taken_only_while_the_person_drives` | the platform's own tap, key, typing and scroll in a real web view, by hand in the Mac app; the Linux and Windows sides are not run on a Mac |
| On a server the browser is a helper process the desk starts over a pipe: every load it asks is judged by the desk's own gate, a helper that dies fails the call in flight and a page after its wait starts another, a helper that keeps dying waits longer each time and is not started meanwhile, only a helper of the desk's own version is used, its display refuses a client without the cookie, and what it started is reaped when it dies; the owner's phone takes it over, taps, types and hands it back through a real `hotline serve` | `hotline-core/src/browser/helper/tests.rs` `every_load_the_helper_asks_about_is_judged_by_the_desks_own_gate`, `a_helper_that_dies_fails_the_call_in_flight_and_a_page_after_its_wait_starts_another`, `a_helper_that_cannot_start_is_said_and_tried_again_only_once_its_wait_is_over`, `a_helper_that_keeps_stopping_waits_longer_each_time_and_a_healthy_one_starts_over`, `only_a_helper_of_this_desks_own_version_is_used`, `whatever_a_dead_helper_left_in_its_group_goes_with_it`; `hotline-core/tests/server_browser.rs` `the_server_browser_loads_pictures_and_takes_the_teammates_and_the_persons_input`; `hotline-cli/tests/serve_browser.rs` `the_owners_phone_takes_a_server_teammates_browser_over_taps_types_and_gives_it_back` | Linux; the last two need WebKitGTK and Xvfb and run on the server-browser CI leg |
| A server teammate's browser as a live screen: a browser viewer token opens only that persona's browser on that bridge, never its computer, and the owner's credential opens no screen; the door speaks the computer viewer's protocol (frames with their 12-byte header first); `control` is the browser's Take control and Give it back, for the owner alone; only the seat that took control reaches the page's hands, and only while the person has the browser; handed back elsewhere, that seat watches again; a companion watches and is refused control and paste; a seat that vanished while driving hands the browser back after its grace unless another took it; a teammate with no page is said so; a computer's Noise binding never opens the browser door, nor the reverse, and a relay grant is refused it; the hello says `browserStream` to the owner and a companion only where the browser streams; framing between the desk and the helper keeps messages whole and in order and holds the helper back for a slow viewer; and end to end through `hotline serve` and the bridge, the owner's desktop hovers, drags, types any character, pastes and presses Enter on a real page | `hotline-core/src/remote/tests/browser_screen.rs` (all), `remote/bridge.rs` `a_viewer_token_opens_the_one_screen_it_was_minted_for`, `remote/browser_screen.rs` tests, `remote/tests/sealed_network.rs` `sealed_computer_handshake_binds_purpose_and_target_before_upstream`, `remote/tests/relay.rs` `a_relay_grant_stands_in_and_carries_a_visit_and_opens_no_desk_door`, `wire/tests/browser_drive.rs` `a_desk_whose_browser_streams_says_so_to_the_seats_that_watch_from_away`, `hotline-browser-core/src/screen_tests.rs`; `hotline-cli/tests/serve_browser.rs` `the_owners_desktop_drives_a_server_teammates_browser_live_with_real_hands` | the last needs WebKitGTK and Xvfb and runs on the server-browser CI leg; the desktop's viewer by eye in a running window |
| A deleted teammate's desk browser is closed and its store wiped, and the room forgets its view and every answer about its local addresses, Always allow included; a computer turned on closes the desk browser and keeps its store and answers; a session is told of its desk browser only where one is installed | `hotline-core/src/mcp/server/tests/desk_browser.rs` `deleting_a_teammate_closes_and_wipes_its_browser_and_forgets_its_answers`, `a_computer_turned_on_closes_the_desk_browser_and_keeps_its_store`; `hotline-browser-core/src/tests.rs` `a_forgotten_teammates_answers_are_gone_from_the_run_and_the_room`; `session/tests/preamble.rs` `a_session_hears_of_its_desk_browser_only_where_one_is_installed` | WebKit's store removal is checked by hand |
| The MCP OAuth callback page is the one thing Hotline serves a browser from its loopback listener, and runs nothing: one escaped card under `default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'` and `Cache-Control: no-store`, with no script, whether sign-in succeeded or failed, and an error it is told is escaped before it is shown | `mcp/tests.rs` `the_callback_pages_say_what_happened_under_a_strict_policy`; `hotline-mcp/src/oauth.rs` `callback_page_escapes_what_it_is_told` | — |
| A stdio server's children die with the connection | `tests/mcp.rs` `a_stdio_servers_own_children_die_with_the_connection` | Unix |
| A reach update reattaches the session and a name patch does not; an MCP settings update reattaches every live session; an unfinished policy update refuses work; stop cannot revive the old generation | `wire/tests/personas.rs` `persona_update_of_reach_reattaches_and_a_name_patch_does_not`; `wire/tests/settings.rs` `settings_update_of_mcp_servers_reattaches_every_live_session`; `session/tests/chapters.rs` `an_unfinished_policy_update_refuses_work_until_reattached`, `stop_revokes_a_replacement_before_its_startup_begins`, `stop_during_policy_quarantine_cannot_revive_the_old_generation`, `reattach_during_a_turn_cancels_the_old_queue_before_rebuilding` | — |
| `persona.update`, `settings.update` and `mcp.auth_sign_out` let go of the policy lock before the reattach that waits on a start gate, so a message closing a quiet chapter (start gate, then policy lock) and a policy update or an MCP sign-in never wait on each other | `wire/tests/lock_order.rs` `a_persona_update_lets_go_of_the_policy_lock_before_its_reattach`, `a_settings_update_lets_go_of_the_policy_lock_before_its_reattach`, `an_mcp_sign_out_lets_go_of_the_policy_lock_before_its_reattach`; `session/tests/chapters.rs` `a_sign_in_and_a_message_closing_a_quiet_chapter_both_finish`, `a_policy_update_and_a_message_closing_a_quiet_chapter_both_finish` | — |
| A teammate's change that restarts it is answered once it is saved, before the restart: at the answer the old session's lease is already dead and the record durable, a start asked for after it waits for the restart and is not refused, a restart that fails says why on the teammate's session, a second change during a restart brings the teammate back on both, and a stop during one is not undone | `wire/tests/update_restarts.rs` `a_computer_turned_on_or_off_is_answered_saved_before_the_teammate_is_back`, `a_restart_that_fails_after_the_answer_says_why_on_the_teammate`, `a_second_change_during_a_restart_brings_the_teammate_back_on_both`, `a_stop_during_a_restart_is_not_undone_by_the_next_change` | — |
| A change that takes something from a teammate's computer stops its container before it is answered: turned off from the pane or the phone it is stopped, not removed, and on again it is the same container with its bearer; removing the teammate removes it; a folder or a secret taken from a computer that stays on stops it, the teammate running or not, and the next start makes it again with what it has now; the sweep stops a turned-off computer while its teammate's session runs, and one an older build left running; a stop that fails is said in the answer and on the conversation, the container is not used until a later try stops it, and a second change to the computer meanwhile answers the same error; a stop past the answer's wait is answered as saved, goes on, and a late failure is said; on a real computer, a loop holding a granted file open with a secret in its environment is gone after off and on, the runtime reports the container stopped at the answer, a secret ungranted is in no new job, and a folder taken is not mounted after the remake; a start already making the computer is stopped after it, and a caller that read the teammate before the change starts nothing | `wire/tests/computer_off.rs` `turning_a_computer_off_stops_it_before_the_answer_and_on_brings_the_same_one_back`, `the_phones_switch_and_removing_the_teammate_take_the_container_before_the_answer`, `a_folder_taken_from_a_computer_that_stays_on_stops_it_before_the_answer`, `a_secret_taken_from_a_computer_that_stays_on_stops_it_before_the_answer`, `the_sweep_stops_a_turned_off_computer_even_while_its_teammate_runs`, `a_stop_that_fails_is_told_and_tried_again_before_use_and_at_the_sweep`, `a_stop_past_the_answers_wait_goes_on_and_a_late_failure_is_told`, `a_second_change_while_a_stop_has_failed_answers_the_same_error`, `nothing_racing_a_change_brings_the_old_container_back`; on a real Apple `container` computer, `session/tests/real_computer/off.rs` `turning_a_real_computer_off_stops_it_before_the_answer_and_on_brings_the_same_one_back` | the scripted runtime: Unix; the real one: a Mac, ignored, run by hand |
| A lasting lease outlives a session replacement and not a stop or a policy update; a request outlives either teammate's chapter turning over, and Stop exchange, a stop, a policy change or a room-wide invalidation still end it | `hotline-tools/src/capability.rs` `a_lasting_lease_outlives_a_session_replacement_but_not_a_stop_or_a_policy_update`, `replacing_a_session_during_quarantine_does_not_reopen_it`; `session/exchanges/tests/lasting.rs` `a_handoff_outlives_either_teammates_chapter_turning_over`, `each_explicit_end_still_ends_a_request_a_chapter_left_standing` | — |
| A computer joining once downloaded, a computer made again between turns and an MCP sign-in completing rebuild the running main session the way a chapter's swap does (`Room::rebuild`), ending none of the teammate's threads or requests, so a handoff at work goes on to its result; the sign-in's rebuild waits for the turn in flight; a job's stale agent is rebuilt for its next line | `session/exchanges/tests/lasting.rs` `a_request_outlives_its_recipients_session_rebuilt_for_a_computer_or_a_sign_in`, `an_mcp_sign_in_rebuilds_a_main_conversation_only_once_its_turn_is_over`; `session/tests/scheduled.rs` `a_stale_job_agent_is_rebuilt_for_the_next_line_whatever_waits_behind_it` | the computer's own runtime path: Unix (`session/tests/computer.rs`) |
| Standing collaboration consent is one record per direction, keyed by the receiver's footing (its agent, and Whole machine for Hotline Agent, never a leftover `reach` on another agent): a move to another footing suspends it and a move back puts it in force again, an Always on a second footing covers both, growing access on the same footing (workspace, folder, writable folder, computer, mount, login, tool server, a desk-wide server) keeps it with no tombstone and tells the person who hands the teammate work unasked, and goal, model, mode, effort and narrowing count for nothing; Revoke is its own command for the person's seats and takes every footing, deleting either teammate or unlinking the sender's desk leaves no live record, and no client writes the old `allowedSenders` list, which every client is served as `[]`, never a list, for the phone before 0.51; a question and work pass the same check; it survives reattaches, a room-wide reattach and a restart with the room stream compacted; a 0.50 desk's records are settled once as the room opens, safe to run twice; a checkpoint write waits for the policy lock, so a narrowing and a grant made meanwhile survive, and a session remembered before a chapter close and written after its clear is dropped, so the next chapter never reopens the closed one | `session/consent/tests.rs` `each_growth_of_the_recipients_access_on_its_footing_is_named`, `a_new_agent_or_whole_machine_is_a_new_footing_not_a_growth`, `a_leftover_reach_machine_on_another_agent_changes_no_footing`, `nothing_that_leaves_the_recipient_reaching_as_far_is_told`, `growing_access_keeps_an_always_in_force_and_tells_who_hands_it_work`, `an_always_given_on_hotline_does_not_cover_hotline_with_the_whole_machine`, `revoke_removes_every_footing_at_once_and_after_compaction`, `deleting_either_teammate_or_unlinking_the_senders_desk_leaves_no_live_record`, `an_always_is_suspended_on_another_agent_and_back_in_force_on_return`, `an_always_on_a_second_agent_covers_both_from_then_on`, `an_always_with_whole_machine_holds_through_off_and_on_again`, `a_question_and_a_work_item_pass_and_fail_the_same_check`, `an_always_grant_survives_reattaches_a_sign_out_and_a_restart`; `session/consent/tests/upgrade.rs` `each_step_of_the_upgrade_from_050_and_the_pass_run_twice`, `a_050_desk_opens_with_its_live_grants_in_force_where_each_receiver_stands`, `an_older_build_reads_this_builds_always_as_no_standing_grant`; `wire/tests/consent.rs` `a_persona_update_keeps_always_and_tells_who_hands_it_work_when_access_grows`, `a_persona_update_to_a_new_footing_suspends_always_and_keeps_its_record`, `a_server_added_to_the_desk_keeps_always_for_a_teammate_granted_all`, `a_patch_carrying_allowed_senders_is_refused`, `every_teammate_a_client_is_served_carries_an_empty_allowed_senders`, `revoke_takes_one_direction_away_by_command`, `a_revoke_with_nothing_to_take_away_restarts_nobody`, `deleting_either_teammate_leaves_no_live_always`, `only_the_persons_seats_revoke`; `wire/tests/models.rs` `session_set_backend_suspends_always_and_a_return_puts_it_back_in_force`; `session/peers/tests.rs` `always_for_a_teammate_on_another_agent_is_suspended_when_it_moves_to_another`; `session/tests/cards.rs` `a_checkpoint_waits_for_the_policy_lock_so_a_narrowing_and_a_grant_made_meanwhile_survive`, `a_remember_queued_before_a_chapter_close_does_not_land_after_its_clear` | a teammate that runs its own shell can write the room stream itself (see above) |
| The inbox (`docs/design/agent-inbox.md`): `send`, `read_inbox` and `update_inbox` are a teammate's only way to reach a colleague, and `message_teammate` and `aside` are offered to no thread; an item lands in a colleague's inbox at once when the colleague has no more access than its sender, and up in access only by the person's Always in force for the direction where the receiver stands, read again as the item is delivered after its files are staged, or their Allow on the card that item raised, and one the card has yet to allow is held where its receiver cannot read it and is dropped unseen on a no, by the person's Stop of the pair, a teammate deleted, the sender's desk unlinked or three days unanswered; a held item waits for the card past any deadline and across a restart with its files staged, while a request that is no inbox item (a handoff or a question from before the inbox; a linked desk's is refused at the door) waits ten minutes and is then refused with its card expired, a card taken down for anything else (a lease that ended, the receiver moving) is raised again in its place, in new words on a new card when the receiver moved, and an answer given on a card whose receiver moved records nothing, before the card is raised again or after; one card per direction, which a second item joins and whose answer is each one's; at most five held per direction, the sixth refused with nothing staged; the receiver is told titles, never bodies, fenced as data, each title and reason one plain line quoted with its quotes escaped, so none can end its quote or fence or speak as Hotline, and reads and sorts them itself, told that a colleague's word for the person is the colleague's claim; taking work starts the receiver's own work thread, never the sender's send, and an item is taken into one work thread only, however many takes race; every item and reply counts on the pair's brake, and nothing is sent at it; a pause waits for its card whatever else the person says, and after the person's Stop nothing is sent, answered or taken into work between the two until the person writes to one of them, in its main conversation, a work thread, a call or a chat reply that goes to a work thread, while a line in a work thread leaves a pause to its card; a linked desk's request or aside is refused at the door | `session/inbox/tests.rs` `agents_reach_a_colleague_only_by_send`, `first_contact_holds_an_item_until_the_card_and_a_no_drops_it_unseen`, `items_that_land_together_wake_an_idle_receiver_once_with_titles_never_bodies`, `taking_work_opens_a_work_thread_seeded_with_what_was_combined_into_it_and_its_result_comes_back`, `the_brake_counts_items_and_answers_and_holds_at_the_cap`, `a_teammate_cannot_send_itself_nobody_or_nothing`; `session/inbox/tests/taken.rs` `a_second_take_of_an_item_in_a_work_thread_is_refused_with_the_thread_that_has_it`, `of_two_takes_at_once_only_one_opens_a_work_thread`; `session/inbox/tests/brake.rs` `after_stop_nothing_passes_between_the_two_until_the_person_writes_to_one_of_them`, `a_pause_waits_for_its_card_and_an_unrelated_person_line_does_not_release_it`, `after_stop_a_line_in_a_work_thread_of_either_starts_the_pair_again`, `after_stop_a_work_thread_the_person_opens_with_a_task_starts_the_pair_again`, `after_stop_the_persons_line_on_a_call_starts_the_pair_again`, `after_stop_a_chat_reply_that_goes_to_a_work_thread_starts_the_pair_again`, `while_paused_a_line_in_a_work_thread_leaves_the_card_to_answer`; `session/exchanges/tests/pause.rs` `a_persons_line_leaves_a_pause_and_keep_going_settles_legacy_cards_without_touching_another_pair`; `session/inbox/tests/titles.rs` `a_forged_title_is_kept_as_one_plain_line_and_heard_only_as_fenced_quoted_text`, `a_busy_receiver_hears_a_forged_title_only_inside_the_notice_fence`, `a_reason_is_one_short_line_and_its_sender_reads_it_quoted`, `a_work_threads_wake_post_reaches_the_main_conversation_as_a_fenced_report_from_its_source`, `a_teammate_is_told_a_colleagues_word_for_the_person_is_the_colleagues_claim`; `hotline-support/src/fence.rs` `a_short_line_keeps_no_break_control_or_unseen_character`, `a_quoted_line_cannot_end_its_quote`; `session/inbox/tests/held.rs` `a_held_item_waits_on_its_card_past_ten_minutes`, `a_lease_that_ends_raises_the_card_again_and_keeps_the_item`, `a_second_item_joins_the_card_and_its_answer_is_both_ones`, `the_sixth_held_item_is_refused_and_nothing_is_staged_for_it`, `the_receiver_moving_while_the_card_is_up_raises_it_again_and_the_old_answer_records_nothing`, `an_answer_on_the_old_words_after_the_card_is_raised_again_records_nothing`, `a_revoke_while_the_files_are_staged_holds_the_item_for_the_card`, `a_held_item_expires_at_three_days_with_exactly_one_notice`; `session/exchanges/tests/files.rs` `a_held_item_and_its_files_wait_for_the_card_past_ten_minutes_and_a_restart`; `session/peers/tests.rs` `a_request_that_is_no_inbox_item_waits_ten_minutes_for_the_card`; `session/links/tests.rs` `a_linked_desks_request_or_aside_is_refused_at_the_door_and_nothing_waits` | — |
| Asides: only an inbound source the person added leaves a teammate an aside now; an aside is kept on the recipient's stream, heard once at the next turn as fenced data and never written to the person's chat; a nudge wakes an idle teammate once for many, and one that lands mid-turn wakes it when the turn ends; a `person` aside raises the person's card | `session/asides/tests.rs` `a_note_is_kept_on_its_teammates_stream_and_opens_the_next_turn_once_never_the_chat`, `nudges_wake_an_idle_teammate_once_and_a_busy_one_when_its_turn_ends`, `a_person_aside_raises_a_card_on_the_teammates_conversation_and_is_heard_too`, `the_block_says_who_where_and_fences_their_words_as_data`; `wire/tests/asides.rs` `aside_list_reads_a_teammates_asides_newest_first_and_the_row_counts_the_unheard` | — |
| The inbox's pick-up: the items a teammate left for later, or was shown and left unsorted, in its main conversation are offered to it once, in a quiet turn, the gather delay after a turn ends, titles and reasons fenced as data, and a turn's end offers each item once however many turns the person starts; the turn a pick-up started arms no other, whatever it leaves open; a turn the person stopped arms none and their Stop disarms one waiting; nothing open or a line that starts a turn first offers nothing; a desk that opens offers each teammate what it set aside once, starting it, and nothing more until its next turn, while a never-offered item still wakes by its own wake | `session/inbox/tests/pick_up.rs` `a_pick_up_is_armed_only_by_a_turn_that_may_and_goes_stale_once_another_turn_begins`, `an_item_set_aside_while_busy_is_offered_once_quietly_when_idle_and_can_be_taken`, `a_pick_up_turn_is_followed_by_no_other_however_much_it_leaves_open`, `ten_turns_of_the_persons_bring_one_pick_up_of_an_item_set_aside`, `a_teammate_with_nothing_open_gets_no_pick_up`, `the_persons_line_in_the_gather_delay_wins_and_the_pick_up_follows_its_turn_instead`, `a_stopped_turn_is_followed_by_no_pick_up`, `a_desk_that_opens_offers_what_was_set_aside_once_quietly_and_nothing_more`, `at_start_an_item_never_offered_wakes_by_its_own_wake_and_the_pick_up_follows_that_turn`; `tests/threads/together.rs` `a_desk_that_opens_offers_what_was_left_for_later_once`, `an_item_left_for_later_is_offered_once_when_idle_and_a_teammate_that_defers_again_settles`, `the_persons_line_in_the_gather_delay_wins_over_the_pick_up`, `a_turn_the_person_stopped_is_followed_by_no_pick_up` | — |
| The inbox's clock: what stays set aside is offered again, quietly, an hour after its first pick-up and then daily, by the items' own times alone, only while the conversation is idle (a busy one is offered it at the clock's next look once idle, never by a turn's end); an item open three days closes as `expired` with its receipt, its sender alone gets one notice marked as Hotline's (a reply that wants nothing, with the receiver's last reason) that wakes it quietly, a notice that expires sends none, and a `taken` item never expires; no teammate can set `expired`, forge the mark through `send` or `update_inbox`, or answer a notice; a desk that opens with overdue items makes one expiry and one offer, not a burst | `session/inbox/tests/clock.rs` `a_set_aside_item_is_offered_again_an_hour_after_its_first_pick_up_then_daily`, `items_due_together_are_offered_in_one_turn_and_one_not_due_waits`, `a_timed_offer_that_finds_the_conversation_busy_is_made_by_the_clocks_next_look_once`, `an_item_open_three_days_expires_and_its_sender_alone_gets_one_marked_notice`, `an_expired_notice_sends_no_notice_of_its_own`, `a_taken_item_never_expires`, `a_teammate_can_neither_set_expired_nor_forge_hotlines_notice`, `a_desk_that_opens_with_overdue_items_makes_one_expiry_and_one_offer_not_a_burst`; `session/inbox/clock.rs` `a_notice_says_a_span_in_the_largest_whole_unit`; `tests/threads/together.rs` `a_desk_that_opens_with_overdue_items_expires_one_once_and_offers_the_other_once`, `a_teammate_cannot_set_expired_or_forge_hotlines_notice`; `ui/tests/inbox.test.tsx` | — |
| The hourly limit on quiet turns: a teammate whose main conversation has begun the room's `quietTurnsPerHour` quiet turns (20 by default, 1 to 1000) in the last hour is paused before the next with the pair's card for one teammate, and begins no quiet turn while it waits; Keep going counts afresh and wakes it for what waited, Stop holds it until the person next writes to it, a card answered is answered, and each pause is a line in `brakes.jsonl` | `session/inbox/tests/limit.rs` `a_teammate_past_its_hourly_limit_is_paused_with_the_card_and_keep_going_counts_afresh`, `stop_holds_a_teammate_at_its_limit_until_the_person_writes_to_it`; `session/inbox/limit.rs` `the_limit_counts_the_last_hours_quiet_turns`; `hotline-room/src/room.rs` `quiet_turns_an_hour_are_a_setting_with_a_default`; `ui/tests/quiet-limit.test.tsx`, `ui/tests/commit-on-leave.test.tsx` | — |
| What the inbox keeps: a closed item is removed once it has been kept the room's `inboxKeepDays` (30 unless the person changes it, a whole number of days from 1 to 3650), counted from when it closed, and an open, taken or held one never is; the desk's opening writes each inbox again with each item's latest line, lets go of finished work whose items are gone and of the leases finished work held, and of empty folders, keeping every file; `read_inbox` lists the newest 50 open items and the window the newest 200 closed and sent; nothing a newer Hotline wrote is rewritten, removed or swept, a line it wrote kept byte for byte, a field inside a thread an item names kept while the item names it, and an item it saved listed in the pane as one that cannot be changed here | `session/inbox/tests/retention.rs` `a_closed_item_is_removed_once_kept_as_long_as_the_desk_keeps_it`, `the_desk_opening_writes_each_inbox_again_with_each_items_latest_line`, `finished_work_leaves_the_record_once_its_item_is_gone`, `the_desk_opening_lets_go_of_empty_folders_and_keeps_every_file`, `read_inbox_lists_the_newest_fifty_open_items`; `session/inbox/tests/newer.rs` `the_notice_the_failed_take_and_the_persons_stop_keep_the_fields_a_newer_build_wrote`; `hotline-store/src/log.rs` `a_tidy_keeps_each_ids_latest_line_as_written_and_leaves_out_what_it_is_told_to`; `hotline-store/src/inbox.rs` `a_field_inside_a_thread_an_item_names_is_kept_while_it_names_that_thread`, `the_view_caps_what_is_closed_and_sent_and_lists_what_a_newer_build_saved`; `hotline-room/src/room.rs` `the_days_closed_messages_are_kept_are_a_setting_with_a_default`; `ui/tests/inbox.test.tsx` | — |
| Loop in… and End thread: the person may loop any colleague on this desk into an open work thread, which puts an item from the thread in the colleague's inbox with no card, its answer heard back in the thread; never the thread's own teammate or an ended thread; the phone may loop in on a work thread only, and mark asides seen; the person's End thread on a taken item's thread releases and stops its handoff with no result and no failure, and closes the item as dropped once, never a wake | `session/inbox/tests.rs` `loop_in_puts_an_item_in_the_colleagues_inbox_whose_answer_is_heard_in_the_thread`; `session/exchanges/tests/loop_in.rs` `loop_in_is_refused_for_the_threads_own_teammate_and_an_ended_thread`, `the_persons_end_thread_releases_the_handoff_and_drops_its_item_once`; `wire/tests/asides.rs` `aside_seen_marks_the_persons_reading_and_the_row_counts_the_new` | — |
| Stop and Interrupt: the person's Stop on a taken item's turn, on its line it drops, or on what an Interrupt left a thread carrying ends that handoff for good, released and stopped with its leases revoked, never handed over or run again, and closes its item as dropped with the cut turn's words and the person's sentence, told to the sender once and never a wake; Interrupt only cuts the turn and the person's next line there carries the work to its result; the main conversation's Interrupt leaves a first-contact card up, and its Stop takes the card down and raises it again in its place; `session.cancel` and `thread.cancel` are the Stop without `interrupt`, as the phone and an older window send them, and the Interrupt with it | `session/exchanges/tests/stops.rs` `the_persons_stop_on_a_handoffs_turn_ends_it_for_good_and_tells_its_sender_once`, `the_persons_stop_while_a_handoffs_agent_starts_ends_it_and_it_never_runs`, `the_persons_stop_that_drops_a_cards_answer_ends_the_handoff_waiting_on_it`, `the_persons_interrupt_only_cuts_a_handoffs_turn_and_their_next_line_carries_it_on`, `the_persons_stop_after_an_interrupt_ends_the_handoff_the_thread_carried`, `send_it_again_is_never_said_after_the_persons_word`; `session/peers/tests.rs` `an_interrupt_of_either_main_conversation_leaves_a_first_contact_card_up`; `hotline-contract/src/tests.rs` `a_cancel_is_a_stop_unless_it_says_it_interrupts` | — |
| The inbox across a link (0.51): an item from a linked desk enters by one door and then the local `send`, for the desk the channel proved and a sender on the roster it published, refused while the person's switch for that desk is off, after unlink, and to a desk whose roster names no `inbox`; its frame is its allow-list and nothing else; its id there is never a key here; `replyTo` resolves only to an item this desk sent that teammate; its first item to any receiver, whatever its access, is held for the card on the receiver's desk, the sending desk told so; Always holds across the receiver's agent moving and back and across a pause, and unlink leaves none; an answer to an open question crosses once without a card; an answer or result refused at the asking desk's door, or expired unsent while that desk slept, closes the item it answered there by a `closed` receipt; the sending desk holds what waits while the other sleeps, across a restart, sends it once and in order, closes it at three days unsent with one notice and never sends it in its last minutes, leaves one held there to that desk's clock and its `expired` receipt with a five-day backstop counted from `held` whose notice says only that no word came, and a lost answer or two deliveries at once keep one item; unlink ends what is waiting, held, unread and taken on both desks; a receipt moves only an item this desk sent there, once, and a stop there sets no brake here; an `expired` receipt, or a `closed` one for an item that wanted something, sends its sender one notice in Hotline's own words from the code alone, however often it comes, and a `combined` one closes the copy as combined and tells nobody; 48 open from one desk, five held for one receiver whatever senders it names, three cards up; the brake counts both directions on both desks and the hourly limit a linked wake; the receiver hears the teammate and its desk in the fence as one plain line, never steered into a turn in flight; a 0.50 desk refuses this build's item and receipt and this build reads its frames; an item crosses a relay and the relay keeps nothing | `session/links/tests/inbox.rs` `an_item_is_refused_paused_from_an_unpublished_sender_by_an_older_desk_and_after_unlink`, `an_item_is_delivered_as_the_proven_desks_or_refused_never_as_a_desk_it_names`, `an_item_beyond_its_allow_list_or_caps_is_refused_and_nothing_is_stored`, `a_far_item_id_equal_to_a_local_items_leaves_the_local_item_untouched`, `a_reply_to_an_item_this_desk_did_not_send_that_teammate_is_a_new_item_held_for_the_card`, `the_first_item_from_a_linked_sender_is_held_and_carded_on_the_receivers_desk_for_every_receiver`, `always_holds_through_an_agent_switch_and_a_pause_and_unlink_leaves_none`, `an_answer_to_an_open_question_crosses_without_a_card_once`, `a_result_of_linked_work_refused_at_the_asking_desk_closes_the_work_there`, `a_result_of_linked_work_that_expires_unsent_closes_the_work_there`, `items_for_a_sleeping_desk_wait_across_a_restart_and_go_once_in_order_on_reconnect`, `an_item_sent_again_after_its_answer_was_lost_is_one_item_on_the_far_desk`, `the_same_item_delivered_twice_at_once_is_kept_once`, `an_undelivered_item_expires_at_three_days_with_one_notice_and_is_never_delivered_after`, `an_item_within_minutes_of_its_expiry_is_never_sent`, `an_item_delivered_late_stays_open_on_the_sender_while_its_card_stands_there`, `a_held_item_closes_on_the_sender_by_the_receiving_desks_expiry`, `an_item_held_on_a_desk_that_never_returns_closes_here_at_the_backstop_with_no_word`, `unlinking_ends_items_waiting_held_unread_and_taken_on_both_desks`, `a_receipt_for_an_item_never_sent_there_or_a_second_one_changes_nothing`, `an_item_expired_or_closed_on_the_other_desk_tells_its_sender_once_in_hotlines_words`, `an_item_combined_on_the_other_desk_closes_here_as_combined_and_tells_nobody`, `the_49th_item_from_one_desk_held_or_unread_here_is_refused`, `a_fourth_card_waits_for_one_of_three_and_a_desk_holds_five_for_one_receiver`, `the_pair_brake_counts_both_directions_on_both_desks_and_the_hourly_limit_a_linked_wake`, `a_linked_item_names_teammate_and_desk_inside_the_fence_as_one_plain_line`, `a_linked_item_is_not_steered_into_a_turn_in_flight`, `a_stop_by_the_person_there_closes_its_own_item_and_sets_no_brake_here`, `turning_messages_off_takes_cards_down_and_keeps_held_items_and_on_raises_them_again`, `the_persons_no_there_comes_back_as_a_receipt_and_closes_the_item_here`, `the_result_of_taken_work_comes_back_without_a_card_and_closes_the_item`; `hotline-contract/src/tests.rs` `an_older_desk_refuses_an_item_or_a_receipt_and_this_build_reads_its_frames`, `an_item_crosses_as_its_allow_list_and_a_field_beyond_it_refuses_the_frame`; `hotline-support/src/paths.rs` `a_linked_teammates_inbox_is_one_file_no_local_teammate_can_share`; `remote/tests/link.rs` `a_link_made_over_the_owner_seat_carries_rosters_and_inbox_items_both_ways`, `a_desk_reachable_only_through_its_relay_is_linked_through_it`; `wire/tests/linked.rs` `a_linked_desk_may_only_publish_its_teammates_and_deliver_messages_through_the_real_handler`; `ui/tests/desk-messages.test.tsx` | — |
| Files across a link (0.51): an item names its files by name, size and hash and carries no byte of them; the receiving desk takes at most ten coming to 25 MB, each name made plain there and never a path, and fetches nothing while the item is held for its card, declined or expired, only once its person or an Always lets it in, a piece at a time inside the link's frame; a piece of another length than asked, a file of another size or hash, or a refusal closes the item as dropped and removes every piece and file fetched for it; a fetch goes on from where it was after a restart, and pausing or unlinking mid-fetch lets go of what was fetched; the sending desk gives a piece only to the desk it sent the item to, while open there and not yet in, the same ask answered the same, and lets its files go once the item is in there or closed; an answer with files meets the card and is fetched by the same rules | `session/links/tests/files.rs` `files_sent_to_a_linked_teammate_land_in_its_received_folder_once_let_in`, `no_byte_of_a_file_is_fetched_before_its_item_is_let_in`, `a_held_item_declined_or_expired_never_fetches_and_the_sender_lets_its_files_go`, `an_item_naming_more_files_or_bytes_than_the_caps_is_refused_whole`, `a_piece_longer_or_shorter_than_asked_ends_the_fetch_and_removes_what_came`, `a_file_of_the_wrong_hash_or_size_is_refused_and_what_was_fetched_is_removed`, `a_fetch_goes_on_from_where_it_was_after_the_receiving_desk_restarts`, `pausing_or_unlinking_mid_fetch_lets_go_of_what_was_fetched`, `a_file_name_from_the_sender_never_becomes_a_path`, `a_piece_is_given_only_to_the_desk_the_item_went_to_while_it_is_open`, `an_answer_with_files_meets_the_card_and_is_fetched_once_let_in`, `the_persons_stop_of_the_pair_mid_fetch_drops_the_item_and_lands_nothing`, `a_fetch_asks_nothing_while_the_pair_is_paused_at_its_brake_and_goes_on_after`, `a_revoked_always_mid_fetch_sends_the_item_it_let_in_back_to_the_card`, `a_receiver_that_moves_footing_mid_fetch_sends_the_item_back_to_the_card`, `a_receiver_deleted_mid_fetch_drops_the_item_lets_its_pieces_go_and_tells_the_sender`, `deleting_a_teammate_closes_what_linked_desks_sent_it_and_tells_them`, `a_landing_name_keeps_no_bidi_or_invisible_character`, `a_declined_answer_with_files_closes_the_question_then_and_tells_the_asker`, `off_and_on_inside_one_piece_starts_the_fetch_over_and_lands_the_item`, `the_card_says_how_many_files_an_item_carries_and_what_they_come_to`, `a_fetching_item_that_expires_says_it_expired_before_its_files_had_all_arrived`, `shield_s4_a_later_file_that_cannot_land_takes_the_earlier_ones_back`; `session/inbox/tests/held.rs` `a_held_answer_with_files_answers_the_question_only_once_it_lands`; `remote/tests/link.rs` `an_items_files_cross_a_real_link_a_piece_at_a_time_inside_its_frames`; `hotline-contract/src/tests.rs` `an_items_files_cross_as_names_sizes_and_hashes_and_a_piece_as_its_allow_list`; `ui/tests/desk-messages.test.tsx` | — |
| Files and links: a file is sent only from where the sender's read tools reach, from a job's thread only within the job's narrowing, at most 25 MB together, each refused with why, lands only once its item is let in, under `received/<recipient>/<sender>/` on the desk, outside the recipient's working directory, never over a file, a name or id that would climb out of it refused or made one plain name; no file crosses a link yet | `hotline-contract/src/tests.rs` `a_thread_names_its_desk_only_when_it_is_on_a_linked_one`, `what_crosses_a_link_grows_only_by_fields_an_older_desk_leaves_out`; `session/exchanges/tests/files.rs` `an_item_carries_files_into_the_recipients_inbox_once_it_is_let_in`, `an_allowed_items_files_land_at_once_and_never_over_another`, `files_outside_the_senders_reach_or_over_the_cap_are_refused_with_a_reason`, `a_narrowed_job_sends_no_file_from_beyond_its_narrowing`, `a_name_or_a_sender_that_would_leave_the_received_folder_is_refused_or_kept_inside`; `session/tests/sent_files.rs` `a_narrowed_job_sends_no_file_from_beyond_its_narrowing`; `hotline-tools/src/workspace/tests.rs` `a_received_file_lands_under_its_handle_and_overwrites_nothing`; `remote/tests/link.rs` `a_link_made_over_the_owner_seat_carries_rosters_and_inbox_items_both_ways`; `ui/tests/asides.test.ts` | — |
| Received files (task-467): a teammate's sessions and its `send`/`send_file` reads are given its received folder read-only, the record unchanged; in a real Hotline Agent turn under workspace reach a received file is read, a write or edit there is refused, the confined shell copies it into the workspace but deletes, moves and writes nothing there, and another teammate's received folder is not reached; whole-machine reach reads it; Hotline's ACP callbacks read it and refuse a write over, beside or under it and another's folder; a job made `without` folders sends nothing from it while the home conversation forwards it; the preamble and the computer get the person's folders alone; a file an older build put in the working directory stays | `tests/folders.rs` `received_files_are_read_only_to_the_real_tools_and_another_teammates_are_hidden`; `session/exchanges/tests/files.rs` `a_receiver_reads_what_it_was_sent_and_changes_nothing_there`, `a_narrowed_job_sends_no_file_from_beyond_its_narrowing`; `driver/acp/tests/session_new.rs` `acp_callbacks_read_the_received_folder_and_change_nothing_in_it`; `session/files_between.rs` `a_senders_files_land_in_a_folder_of_its_own_that_no_id_can_leave` | — |
| The thread index: a turn is told only its own teammate's threads, fenced and labelled as Hotline's note with each title, last line and aside quoted as data; a job's firing and a run are told only their parent thread and the asides about them; work handed to a colleague is quoted to its sender in the colleague's words, never the person's | `session/index/tests.rs` `the_main_conversation_opens_each_turn_with_the_index_of_its_threads`, `a_jobs_firing_hears_only_its_parent_thread_and_the_asides_about_it`, `a_run_hears_only_its_parent_thread`, `handed_over_work_is_listed_for_its_sender_in_the_colleagues_words_only` | — |
| Inbound sources: nothing outside Hotline reaches a teammate but through a source the person added; a muted or removed source delivers nothing, a teammate it does not name is refused, the level is lowered to the source's highest, its hourly rate holds, files are refused unless allowed and then meet a colleague's cap and path rules, taken only from the source's own staging folder and landing in the teammate's received folder under `inbound-<source>/`, its words are one line with no control characters or tokens, fenced as untrusted data from outside Hotline and never among a colleague's, and found by search under the source's name; a nudge's wake counts on its brake, which mutes it at the cap; a teammate adds none but by the person's yes on its card, which names no secret and which only the desk answers, a paired phone's answer refused with where to give it; through `inbound.*` only the owner adds, widens or removes one, a phone only lists and mutes, and a secret is held by the name of a stored one, never its value | `session/inbound/tests.rs` `a_muted_or_missing_source_delivers_nothing`, `a_teammate_the_source_does_not_name_is_refused`, `the_level_is_lowered_to_the_sources_highest`, `the_rate_limit_holds_for_the_hour`, `files_are_refused_unless_the_source_allows_them_and_then_meet_the_file_rules`, `inbound_words_are_fenced_as_untrusted_data_from_outside_and_searchable`, `a_sources_nudges_wake_an_idle_teammate_and_its_brake_mutes_it_at_the_cap`, `a_teammate_adds_no_source_without_the_persons_yes`; `wire/tests/inbound.rs` `only_the_owner_adds_widens_and_removes_a_source_and_a_phone_only_mutes_it`, `a_source_names_a_stored_secret_and_never_holds_a_value`, `the_phone_seat_reads_and_mutes_sources_and_nothing_more`; `wire/tests/asks.rs` `a_source_proposal_is_seen_on_the_phone_and_approved_at_the_desk_only`; `hotline-room/src/inbound.rs` `untrusted_text_is_one_line_with_no_control_characters_or_keys` | — |
| Collaboration: only a request up in access, or one to a teammate on another agent from a sender without the whole machine, raises a card, in the approved words with Allow, Always and Deny, and Deny drops the item unseen; between equals or down nothing asks; reach is re-read after discovery; Allow lets one request through and the next asks again; a standing grant survives restart and uses the stable id, and is suspended, saying why, when the receiver moves to another agent; removing it revokes queued work; a dropped wait cannot be answered later | `session/peers/tests.rs` `a_request_up_in_access_asks_the_person_and_deny_drops_it_unseen`, `explicit_whole_machine_hotline_agent_can_collaborate_without_a_card`, `between_equals_or_down_in_access_nothing_asks`, `collaboration_rechecks_reach_after_discovery`, `allow_lets_one_request_through_and_the_next_asks_again`, `permanent_consent_survives_peer_restart_and_uses_stable_sender_id`, `removing_a_permanent_grant_revokes_cached_work_and_requires_consent_again`, `a_dropped_collaboration_wait_is_expired_and_cannot_be_answered_later`, `asking_a_teammate_on_another_agent_asks_the_person_unless_the_sender_has_the_whole_machine`, `always_for_a_teammate_on_another_agent_is_suspended_when_it_moves_to_another` | — |
| The collaboration card is answered over the real wire before the peer starts; the phone seat can answer for the person — a permission card, a `request_human` card, a passkey card — but a companion can never grant a standing one | `wire/tests/door.rs` `the_wire_answers_a_core_owned_collaboration_card_before_peer_start`; `wire/tests/seats.rs` `the_phone_seat_answers_for_the_person_but_never_grants_a_standing_one`; `wire/tests/capture.rs` `a_companion_cannot_grant_a_saved_key` | — |
| A linked desk's channel runs a ping and the `federation.*` commands for the desk its key proved, and every other command and subscription is forbidden before it runs; the desk and owner seats cannot speak for a linked desk; only the linked desk's own key opens `/v2/link`, not a stranger's, not the owner device's, not under another desk's id; its frames are at most 1 MiB and read no faster than its budget; a frame racing the link's end never writes its record back | `wire/tests/linked.rs` `a_linked_desk_may_only_publish_its_teammates_and_deliver_messages_through_the_real_handler`; `remote/tests/link.rs` `only_the_linked_desks_own_key_opens_its_link`, `a_linked_desks_frames_are_at_most_a_mebibyte_and_read_no_faster_than_its_budget`; `hotline-room/src/linked.rs` `a_record_written_back_as_its_link_ends_stays_ended` | — |
| Either desk of a link dials it (task-607): the desk that made it admits only the key it is paired with the other under or its own dial proved, never one an ask names; one record per key; the desk linked with keeps where to dial back only from a desk that says `dialback` and did not make the link, as addresses naming one machine other than this one (no loopback but a rig's, link-local, unspecified, multicast, broadcast or `localhost`; its own relay address; its listener a bare IP address; HTTPS without credentials, query or fragment), checked again before each dial; a refused dial back forgets them and keeps the link; nothing the other desk does holds the dial back on the fast schedule | `remote/tests/link.rs` `only_the_paired_key_opens_the_makers_link_door`, `a_maker_from_before_spaces_must_relink_even_with_a_paired_key`, `a_folded_ask_takes_the_paired_key_never_the_named_one`, `a_folded_ask_naming_another_key_is_refused`, `a_key_another_link_holds_is_refused_on_link_and_on_accept`, `a_kept_record_with_a_refused_address_is_not_dialled`, `a_refused_dial_back_forgets_the_addresses_and_keeps_the_link`; `wire/tests/linked.rs` `both_sides_of_a_confirmed_link_accept_validated_reach`, `reach_without_the_dialback_word_is_ignored`, `reach_that_is_not_https_or_carries_credentials_a_query_or_a_fragment_is_dropped`, `reach_naming_loopback_link_local_or_unspecified_is_dropped`, `reach_relay_must_be_that_desks_own_relay_address`, `reach_url_must_be_a_bare_ip_address`, `private_and_tailnet_addresses_are_kept`; `remote/backoff.rs` `a_peer_cycling_reach_and_channels_cannot_hold_dial_back_on_the_fast_schedule` | — |
| A linked sender reaches a teammate here only by an inbox item (the row above): a request or an aside from a linked desk is refused at the door, runs nothing and waits on no card; only roster-row fields cross of its teammates | `session/links/tests.rs` `a_linked_desks_request_or_aside_is_refused_at_the_door_and_nothing_waits`, `a_linked_desk_is_sent_roster_rows_and_nothing_else` | — |
| A colleague sees a teammate's roster state, goal, agent, model and effort, and capabilities as switches, words and granted MCP servers' names; never its workspace path, `mcpPolicy`, a server's address, login header or environment, an ungranted server, `node` or `backendId`; no computer reads `none`; a linked desk's row is cut to the same fields and words | `mcp/server.rs` `a_colleague_sees_a_teammates_goal_agent_model_and_capabilities_and_no_more`, `a_teammate_without_a_computer_or_grants_shows_none_of_them`, `list_teammates_never_carries_a_colleagues_message_text`; `hotline-room/src/linked.rs` `a_published_roster_is_cut_down_to_what_a_roster_row_holds`; `session/links/tests.rs` `a_linked_desk_is_sent_roster_rows_and_nothing_else` | — |
| A teammate withdraws only its own `request_human` card: another teammate's id is refused, a withdrawn card stops reading as waiting for the desk and phone seats and delivers nothing, and an answer to it is refused; a card expires at its lifetime, two hours unless `wait_hours` asks for up to a day, and tells the teammate once; a handoff's waiting result is never released by a withdrawal | `wire/tests/asks.rs` `a_withdrawn_card_is_gone_for_the_desk_and_the_phone`, `a_card_past_its_lifetime_expires_and_tells_the_teammate_once`, `a_longer_wait_is_honoured_up_to_a_day`; `session/exchanges/tests.rs` `a_withdrawn_card_lets_a_running_handoff_finish_and_a_waiting_one_keeps_its_card` | — |
| A permission card nobody answers within the driver's wait (ten minutes) is closed to answers first, then settled as expired on its thread where it stands, and stops that thread reading as waiting; the agent is told once that nobody answered; an answer that comes after is refused with the reason, over `thread.answer` and `session.answer_permission`, and is applied to no other request, each having its own id; a card answered in time does not expire afterwards; a card the tape shows settled is refused before the driver is asked; a card a helper raised, or the agent between turns, outlasts the turn and the next message, and ends when it is answered, its wait runs out, its helper ends, the agent withdraws it, or the agent is stopped, each of which closes it to answers and settles it on the tape, for a call in the home chat its card is in; where no thread could show such a card the agent is refused at once | `driver/acp/tests/turns.rs` `a_card_nobody_answers_in_time_expires_in_its_turn_and_takes_no_late_answer`, `a_card_answered_in_time_does_not_expire_afterwards`; `session/tests/cards.rs` `a_card_nobody_answered_in_time_expires_while_its_turn_runs_and_refuses_a_late_answer`, `a_card_the_tape_has_settled_is_not_answered_whatever_the_driver_holds`; `session/sides/tests.rs` `a_permission_card_in_a_thread_that_nobody_answers_expires_there_and_stops_waiting`; `tests/permission_cards.rs` `a_card_nobody_answers_expires_where_it_stands_and_a_late_answer_is_refused`, `a_helpers_question_after_the_turn_waits_for_the_person_and_hears_the_answer`; `driver/acp/tests/helper_cards.rs` `a_helpers_question_outlasts_the_turn_and_the_next_message_and_is_answered`, `a_question_asked_after_the_turn_is_shown_and_answered`, `a_question_asked_while_the_turn_is_closing_is_shown_and_answered`, `a_helpers_card_goes_with_the_helper_a_withdrawal_and_a_stop`, `a_helper_that_ends_leaves_another_helpers_question_up`, `a_helpers_card_nobody_answers_expires_after_the_wait_and_not_before`, `where_nobody_could_see_a_late_question_the_agent_is_told_no_at_once`; `session/tests/cards.rs` `a_helpers_card_expires_when_told_and_when_its_session_ends`; `session/tests/chapters.rs` `a_message_after_the_idle_window_leaves_the_chapter_a_card_waits_in`; `session/threads.rs` `a_card_a_call_leaves_open_expires_in_home_chat_when_the_call_ends`; `session/tests/scheduled.rs` `a_cancelled_jobs_open_card_expires_with_it` | a harness that names its helper neither by a session nor by a call Hotline has seen has its question taken as the conversation's own, so one asked during a turn still ends with that turn; an agent that asks again as each question lapses keeps its thread, its computer and its chapter for as long as it goes on, until the person answers or stops it |
| Background work: scheduling requires the grant, operator jobs do not; a due agent job waits for the grant then fires once; a queued firing is dropped on revocation; an old job on the wire requires the grant; `list_schedules`, `cancel_schedule` and `update_schedule` stay own-teammate | `mcp/server.rs` `scheduling_requires_background_work_but_operator_jobs_do_not`, `list_schedules_lists_the_callers_jobs`, `cancel_schedule_refuses_another_teammates_job`; `mcp/server/tests/schedules.rs` `update_schedule_refuses_another_teammates_job`, `update_schedule_turns_quiet_on_and_off_as_the_desk_does`; `session/tests/scheduled.rs` `a_due_agent_job_waits_for_a_grant_then_fires_once`, `a_due_operator_job_runs_without_a_background_grant`, `a_queued_firing_is_dropped_when_background_work_is_revoked`; `session/schedule/tests.rs` `scheduled_run_authority_reads_the_live_grant_and_trusted_source`; `tests/schedule.rs` `an_old_job_on_the_wire_requires_the_background_grant` | — |
| ACP callbacks stay in the workspace for legacy `machine` personas; a root that is a link is refused by the callbacks and `AGENTS.md` unless the teammate has the whole machine; `AGENTS.md` leaves external and dangling symlinks alone, writing through neither; runtime mode is separate from effort and other configs stay hidden | `driver/acp/tests/session_new.rs` `acp_callbacks_stay_in_workspace_for_legacy_machine_personas`, `callbacks_and_agents_md_refuse_a_linked_root_unless_the_whole_machine_is_granted`, `callbacks_and_agents_md_act_only_in_the_recorded_workspace`, `agents_md_leaves_external_and_dangling_symlinks_alone`; `driver/acp/tests/config.rs` `disposition_separates_runtime_mode_from_effort_and_hides_other_configs` | — |
| Skills written into a workspace stay in it (H-01): a `SKILL.md` or marker the teammate swapped for a link to a file outside, or to nothing, is replaced and never written through, and nothing is created where it pointed; a linked marker makes the entry the teammate's, so the file it names is never emptied and the entry is not removed; `.agents`, `.agents/skills` or a skill's folder that is a link refuses the write, and one swapped for a link after it was opened leads nowhere outside; a granted skill's copy and a revoked one's removal follow no link the teammate planted; a file or folder in the skill being copied (a gateway entry, the person's own skill, or a folder the person adds) swapped for a link while the copy runs refuses the copy and brings no outside byte in; the computer's guide is held the same way | `skills.rs` `a_linked_file_inside_a_managed_skill_is_never_written_through`, `a_linked_marker_is_not_hotlines_and_is_never_truncated`, `a_linked_folder_at_any_level_above_a_skill_is_refused_not_followed`, `a_parent_swapped_for_a_link_after_it_was_opened_leads_nowhere_outside`, `a_granted_skill_is_copied_and_removed_without_following_a_planted_link`, `a_source_swapped_for_a_link_while_it_is_copied_brings_no_outside_bytes` | Unix |
| An agent from the ACP registry is unpacked only whole: a link, an entry out of its folder, or a set-id or world-writable mode installs nothing and leaves no scratch, in zip and tar; a checksum mismatch is never unpacked; ordinary archives and bare binaries still install | `driver/acp/install.rs` `a_symlink_out_of_the_scratch_folder_is_refused`, `a_write_through_a_symlink_lands_nowhere`, `an_entry_that_climbs_out_of_its_folder_is_refused`, `a_set_id_or_world_writable_mode_is_refused`, `a_checksum_mismatch_installs_nothing`, `a_zip_without_modes_still_starts`, `a_tarball_is_unpacked_into_place_and_its_command_made_runnable` | — |
| Subagents: a run's lease depends on its teammate's session, so stopping the teammate revokes the run's tools; a run is offered only the reading tools, starts no runs of its own and never reopens the teammate's session; a teammate whose authority is gone starts no run; a cancelled run stops its agent; a run left running by a dead process is settled at startup | `session/tests/runs.rs` `a_runs_tools_read_the_conversation_and_die_with_the_teammates_session`, `a_run_is_on_its_teammates_live_model_with_no_session_to_reopen`, `a_run_for_a_teammate_whose_authority_is_gone_never_starts`, `a_cancelled_run_stops_its_agent_and_its_line_says_so`, `a_run_the_last_process_left_running_is_cancelled_when_the_room_opens`; `session/jobs.rs` `a_cancelled_subagent_ends_cancelled_and_a_fifth_is_refused` | — |
| Clones: a subagent and a job each reach back into the home thread with `search_thread` and `list_chapters` and read the granted folder, and one the home agent made `without` folders cannot read it; a run is not offered the doors to the person; a job's card is raised on its own thread, not the DM, and the answer comes back to it as a turn; a job's thread is found by `search_thread` after the index is rebuilt; a clone is built with the computer unless it was left out, on the model the home session is on, and on its teammate's own harness, ACP included; a run whose home lease is revoked never starts; a job is offered the home thread's tools but `JOB_WITHOUT`, and `schedule` writes what was left out on the job | `tests/schedule/clones.rs` `a_subagent_is_a_clone_that_reaches_back_and_is_narrowed_when_asked`, `a_job_is_a_clone_on_its_own_thread_and_reaches_back_after_a_restart`; `session/tests/runs.rs` `a_run_has_the_computer_unless_the_home_agent_leaves_it_out`, `a_run_is_a_clone_on_its_teammates_own_harness`, `a_run_refuses_a_brief_that_is_a_jobs`; `session/tests/scheduled.rs` `a_jobs_card_is_raised_and_answered_on_its_own_thread`, `a_job_has_the_computer_unless_it_was_made_without_it`; `session/agent.rs` `a_clone_is_narrowed_by_what_the_home_agent_left_out`, `a_clone_is_on_the_model_and_effort_its_home_session_is_on`; `session/tests/posting.rs` `a_jobs_thread_posts_where_a_run_may_not`; `hotline-store/src/search.rs` `a_rebuild_keeps_what_the_teammates_jobs_said`; `tests/threads/together.rs` `every_thread_reaches_the_chat_through_one_door_on_both_drivers`, `a_recurring_job_and_what_came_back_to_jobs_carry_across_a_restart` | Unix for the computer rows |
| `post_to_chat`: a quiet job posts once from its own thread, stamped with the job and from the thread, while a DM turn, a second post and a `to` are refused and land nowhere; a DM turn the inbox woke is quiet and posts once, unstamped, its words kept as thinking and pushed nowhere, an inbox notice steered into it leaves it quiet and one its driver did not take starts a quiet turn, never a loud one, and once the person's line joins it, it answers out loud and its post is refused; `wake` from the DM is refused; a work thread posts once a turn, stamped from the thread, wakes the DM once and is clipped at 2,000 characters; each on Hotline Agent and on an ACP child. A file from a work thread lands in the chat stamped from it and leaves the thread's post; a job's file is its turn's one post, stamped with the job, and a post after it is refused; a file sent on a call is stamped from the call. A run is refused and not offered it, nor `send_file` or `generate_image`, while a job's thread is offered and let through; a revoked lease refuses in process and over the served endpoint; nothing posts between turns | `tests/mcp/post_to_chat.rs` `hotline_agent_dm_may_not_post_and_a_quiet_job_posts_once`, `an_acp_quiet_job_posts_and_a_loud_turn_may_not`, `hotline_agent_work_thread_posts_once_a_turn_and_wakes_its_home`, `an_acp_work_thread_posts_once_a_turn_and_wakes_its_home`, `hotline_agent_work_threads_file_lands_in_the_chat`, `an_acp_work_threads_file_lands_in_the_chat`, `hotline_agent_quiet_jobs_file_is_its_one_post`, `an_acp_quiet_jobs_file_is_its_one_post`; `session/tests/sent_files.rs` `a_jobs_file_is_its_one_post`, `a_file_sent_on_a_call_is_posted_from_the_call`; `session/inbox/tests/quiet.rs` `a_turn_the_inbox_woke_keeps_its_words_as_thinking_and_tells_no_phone`, `a_quiet_turn_posts_to_the_chat_once_and_a_turn_the_person_started_may_not`, `the_persons_line_steered_into_a_quiet_turn_is_answered_out_loud`, `a_notice_steered_into_a_quiet_turn_leaves_it_quiet`, `a_notice_its_driver_did_not_take_mid_turn_starts_a_quiet_turn_with_no_bubble_unread_or_push`; `tests/threads/together.rs` `a_turn_the_inbox_woke_reaches_the_person_only_by_its_one_post`; `session/tests/posting.rs` `a_subagent_run_may_not_post`, `a_jobs_thread_posts_where_a_run_may_not`, `the_dms_own_turn_may_not_post`, `a_revoked_lease_refuses_a_post_in_process_and_over_the_endpoint`, `a_post_between_turns_is_refused`; `tests/schedule.rs` `a_quiet_job_is_heard_only_when_it_posts` | — |
| `activity` and `outcome`: each writes one line on the calling thread, at once, on Hotline Agent and an ACP child; an unknown kind is kept and said to be shown plainly, an overlong message is refused and lands nowhere; an open outcome is updated, closed or `ended` by its `id` in place, from its thread or a work thread of the same teammate, and an `id` with nothing open is refused; a subagent run is refused both | `tests/mcp/outcomes.rs` `hotline_agent_says_what_it_is_on_and_what_it_left`, `an_acp_child_says_what_it_is_on_and_what_it_left`, `hotline_agent_closes_an_open_outcome_by_its_id`, `an_acp_child_closes_an_open_outcome_by_its_id`; `session/tests/runs.rs` `a_runs_tools_read_the_conversation_and_die_with_the_teammates_session` | — |
| A receipt cannot move machinery | `session/peers/tests.rs` `a_receipt_cannot_move_machinery` | — |
| The desk restart lease refuses new wire work and keeps saved data | `tests/desk/teammates.rs` `the_desktop_restart_lease_refuses_new_wire_work_and_keeps_saved_data` | — |
| A phone reaches a running computer's viewer only through the desk, with the desk's bearer and never its own copy; the sealed handshake binds the persona and refuses an unpaired device; revoking the device drops the socket | `remote/tests/sealed_network.rs` `sealed_computer_handshake_binds_purpose_and_target_before_upstream`, `sealed_computer_envelopes_hide_the_bearer_and_revoke_with_the_grant`; `remote/tests/computer.rs` `the_computer_target_is_read_off_the_desk_s_own_viewer_and_only_while_running` | — |
| What was brought over before shares is a row a site, and Remove names its exact domains to the computer; a release from before the door is named with Update and the row stays; the record is one entry per teammate and the latest whole list; the phone can neither list nor share; expired cookies are left on the host | `session/tests/computer.rs` `an_old_import_is_a_row_a_site_and_remove_takes_its_domains_back`; `hotline-room/src/room.rs` `the_record_is_the_latest_whole_list_per_teammate`, `an_import_from_the_same_browser_and_profile_merges_and_another_is_listed_beside_it`; `wire/tests/seats.rs` `only_the_desk_seat_may_share_host_cookies`; `computer/cookies.rs` `expired_cookies_are_left_behind_and_session_cookies_stay` | Unix for the first |
| Secret management is operator-only: a companion cannot list, set, delete or arm arbitrary keys, nor grant one through `persona.update`; bounded capture answers are described below | `wire/tests/seats.rs` `only_the_desk_seat_may_touch_stored_secrets` | — |
| A companion reads one living teammate's schedules and nothing it could change them with: no job made, cancelled or quieted, no whole-room list, no room stream (a thread between two teammates and a subagent's run are read like a tape); the entry leaves out who made a job; an unknown teammate or an unreadable room is a refusal, never an empty list; a revoked phone's socket closes and cannot reopen | `wire/tests/seats.rs` `the_phone_seat_reads_a_teammates_schedules_but_changes_none_of_them`; `wire/tests/schedules.rs` `a_teammate_the_room_does_not_hold_or_cannot_read_is_refused_rather_than_empty`; `remote/tests/phone.rs` `a_phone_reads_a_teammates_schedules_and_catches_up_on_what_changed_while_away` | — |
| A companion adds a teammate only through `mobile.persona_create`, never the full `persona.create`: the draft core builds always has workspace reach, this desk's default workspace, no computer and no background work, whatever the phone's JSON names for those fields; `requestId` must parse as a uuid and becomes the id, and a repeated one answers the teammate already made rather than appending a second; a blank name and a `backendId` that is unknown or `backends.list` reports `unavailable` are each refused; `backends.list` itself carries only `id`, `name`, `description` and `unavailable` | `wire/tests/seats.rs` `the_phone_seat_creates_a_teammate_narrowly_but_not_with_persona_create`; `wire/tests/personas.rs` `mobile_persona_create_builds_a_confined_draft_the_phone_could_not_express`, `a_repeated_request_id_does_not_duplicate_the_teammate`, `mobile_persona_create_refuses_a_bad_uuid_a_blank_name_and_a_backend_that_is_not_ready`; `remote/tests/phone.rs` `a_phone_creates_a_confined_teammate_but_not_through_persona_create` | — |
| A companion renames a teammate or changes its goal only through `mobile.persona_update`, never `persona.update`: the patch core builds holds `name` and `goal` and nothing else, whatever the phone's JSON names for reach, path, computer or background work; a blank name, an edit naming neither field and an unknown teammate are refused; the phone may `persona.delete` | `wire/tests/seats.rs` `the_phone_seat_renames_and_deletes_a_teammate_but_never_patches_one`, `mobile_persona_update_changes_only_the_name_and_goal`; `remote/tests/phone.rs` `a_phone_renames_and_deletes_a_teammate_but_not_through_persona_update` | — |
| An archived teammate does no work and is reached by nobody: archiving closes its capability epoch as removal does, its session and its jobs do not start, a colleague's `send` is refused, and only `persona.restore` opens it again. A phone may `persona.archive`, as it may delete; `persona.restore` is the desk's and the owner seats', and a linked desk has neither | `session/tests/archive.rs` `an_archived_teammate_is_stopped_and_kept_and_starts_again_once_restored`, `a_colleague_cannot_send_to_an_archived_teammate_or_see_it_listed`; `wire/tests/roster.rs` `a_phone_may_archive_a_teammate_and_only_the_persons_own_seats_restore_one` | — |
| A relay grant stands in on a served desk's relay and accepts its visits, and opens no other door: `/v2`, `/v2/computer/…` and the server's own `/v2/link` answer it sealed `role_not_permitted`, never `device_not_authorized`, on a server that runs agents (a relay-only one has no route there); a phone's claim on a relay invitation and a relay claim on an owner or companion invitation make no grant, keep the window open and count toward the throttle; relay grants are saved in `relayGrants`, never `grants`, so a reader from before the role loads the file and authenticates none of them; only a served desk invites a relay | `remote/tests/relay.rs` `a_relay_grant_stands_in_and_carries_a_visit_and_opens_no_desk_door`, `a_claim_whose_purpose_does_not_match_the_window_makes_no_grant`, `a_reader_from_before_the_relay_role_loads_relay_grants_and_trusts_none`, `only_a_served_desk_invites_a_relay`; `tests/pair.rs` `a_relay_only_server_refuses_a_phones_claim_and_keeps_its_window` | — |
| A desktop pairs with a relay's invitation only as a relay, kept beside the desks and not listed as one (`remote.become_relay` was removed in the Spaces simplification) | `remote/tests/relay.rs` `a_relay_grant_stands_in_and_carries_a_visit_and_opens_no_desk_door`; `desks.rs` `a_relay_is_kept_beside_the_desks_and_never_listed_as_one`; `wire/tests/seats.rs` `remote_controls_are_denied_to_companions`; `ui/tests/relay-picker.test.tsx` `a relay-only server is never a desk in the window` and the offer's `never shows when …` cases; `ui/tests/add-desk.test.ts` `a relay link says it added a relay, chooses it when none is chosen, and never lists a desk` | — |
| A server answers a door only when it runs that door's capability: relay-only has no `/v2`, `/v2/computer/…` or `/v2/link` (404 before Noise), pairs relay grants only, opens no room and still carries a visit; without relay, `/v2/relay`, `/v2/relay/accept` and visitor routes are 404 and no relay is invited; switching modes keeps every grant and its role, and a relay grant made on one boot stands in on the next | `remote/tests/relay.rs` `a_relay_only_server_stands_a_desktop_in_and_opens_no_desk_door`, `a_server_that_runs_no_relay_has_no_relay_door`; `tests/serve.rs` `a_relay_only_server_opens_no_room_and_carries_a_desktops_visitors`, `serving_in_another_mode_keeps_every_pairing_and_its_role` | — |
| End to end with real processes: a relay-only server opens no room and starts no process; a desktop pairs from `hotline pair --link` as a relay and stands in, and a phone paired with the desktop reaches it only through the relay; a phone-shaped claim makes no grant; served again with agents, the same grant stands in without re-pairing and its key, knocking with a hand-written handshake, is answered `role_not_permitted` at `/v2`, `/v2/computer/…` and `/v2/link` | `tests/relay.rs` `a_relay_only_server_relays_for_a_desktop_that_can_do_nothing_else_there` | — |
| A teammate sends the person only what its own read reach opens and what its own computer holds, under the session's lease; nothing is sent past the caps or by a subagent run, a job's file takes the turn's one post, and a refusal leaves no message and no kept copy; `file.read` names a message and never a path, serves only that message's one kept file for teammate messages, and refuses a path-like id, an unknown teammate and an offset outside the file; the phone may read it; the shell opens only a kept copy, and only a PDF, a picture, a `.html` or `.htm` page, or a `.docx`, `.xlsx` or `.pptx` whose name and contents agree (a page is text by the rule the desk types text with, its first 8 KB UTF-8 without a NUL; an Office file is a ZIP whose central directory names that kind's parts, read without extracting anything; a macro-enabled kind or a package carrying `vbaProject.bin` never opens), so a script that starts like a PDF is never run, a program named `.html` is never handed to the browser and an archive named `.docx` is never handed to Word; a page opens in the default browser, apart from Hotline, and is never drawn in the window, where a scripted page in a frame can send data out | `session/tests/sent_files.rs` `a_picture_reaches_the_person_as_a_jpeg_with_its_caption`, `what_cannot_be_sent_is_refused_and_leaves_nothing_behind`, `a_jobs_file_is_its_one_post`, `a_file_and_the_screen_come_off_the_computer`; `sent.rs` `a_kept_file_reads_back_a_part_at_a_time_and_only_by_its_message`; `wire/tests/files.rs` `a_sent_file_is_read_by_its_message_a_part_at_a_time`, `the_phone_seat_reads_a_sent_file_by_its_message`; `sent.rs` `anything_else_is_kept_as_it_is_and_told_by_its_bytes_before_its_name`; `hotline-app` `files.rs` `only_a_kept_copy_is_touched`, `only_a_pdf_or_a_picture_opens_and_only_when_name_and_bytes_agree`, `a_word_excel_or_powerpoint_file_opens_when_its_zip_says_it_is_that_kind`, `a_macro_enabled_office_file_is_refused`, `a_zip_renamed_docx_is_refused`, `a_docx_that_is_not_a_zip_is_refused`, `a_web_page_opens_in_the_browser`, `a_web_page_named_htm_opens_in_the_browser`, `a_binary_named_html_is_refused`; `sent/office.rs` `a_word_excel_or_powerpoint_file_is_one_by_its_name_and_its_entries`, `a_macro_enabled_kind_is_never_one`, `a_zip_renamed_docx_is_not_one`, `a_docx_that_is_not_a_zip_is_not_one`; `sent.rs` `text_is_told_by_its_bytes_and_so_is_an_office_file` | Unix for the computer row |
| User image readback uses a send-time copy at the original attachment index; default zero, mixed attachments, chunk continuation, real MIME and no transcoding; source replacement/deletion cannot change it, missing/legacy copies never reopen paths; non-image, invalid index/offset, wrong teammate/message, planted file link and over-cap copy are refused; a paired phone can refetch its image but not a user text file | `tests/desk/teammates.rs` `user_images_read_back_by_original_index_without_reopening_the_source`; `sent.rs` `user_image_copies_keep_their_bytes_and_cannot_be_replaced`; `remote/tests/phone.rs` `a_phone_sees_the_real_roster_and_tape_but_cannot_administer_the_desk`; `wire/tests/files.rs` `a_sent_file_is_read_by_its_message_a_part_at_a_time` | Unix for planted link |
| A computer capture is kept byte for byte as its line's file and the line carries a 330 px JPEG; it reads back through `file.read` by teammate and line id, byte for byte, in parts, by the desk, owner and phone seats and never a linked desk's; a path-like, empty or foreign id, an unknown or path-like teammate, an index past zero and a deleted teammate are refused; a capture that is no picture or cannot be written stays whole in its line and leaves no file; the phone is sent a kept thumbnail as it is; a backup carries the capture with its line | `sent/capture.rs` `a_capture_is_kept_byte_for_byte_and_its_line_carries_a_small_jpeg`, `a_capture_that_cannot_be_kept_leaves_nothing_behind`; `session/tests/turns.rs` `a_computer_capture_is_kept_as_a_file_and_its_line_carries_a_thumbnail`, `a_capture_that_is_no_picture_lands_whole_in_its_frame`; `session/tests/runs.rs` `a_runs_capture_is_kept_for_its_teammate`; `wire/tests/files.rs` `a_kept_capture_is_read_by_its_line_as_it_was_taken_and_by_no_other_name`; `wire/tests/seats.rs` `a_computer_frame_reaches_the_phone_as_a_small_jpeg_or_not_at_all`; `backup/tests.rs` `a_kept_capture_comes_back_with_its_conversation` | — |
| A deleted teammate's conversation is read by no seat, as its files are not: a subscription to its tape, its DM by `threadId`, or a side thread, run or job whose link names it is refused with `unknown_teammate` on the desk, owner and phone seats, and `tape.page` and `thread.page` of any of them, a call's on the seats that page one, are refused by the same check, whether it was deleted or moved to another desk; its words are not read another way either: `search.thread`, `chapter.list`, `side.list` and `aside.list` for it are refused, `search.all` leaves its hits out, and a kept teammate's `thread.list` leaves out a work thread it handed the deleted one; one open when it is deleted ends with `removed` and hears nothing after, a line or word already waiting behind the delete included; one that falls behind is not sent its lines again, nor a window it was reading again when the delete landed; the lines stay on disk; an archived teammate's and a kept one's still open and recover; a pair, two teammates' own, is held to neither (`peers.list` included), nor an inbox item between it and a kept teammate, which is the kept one's, and a run written before links named its teammate is not checked; removing erases nothing, and a backup carries it | `wire/tests/removed.rs` `a_deleted_teammates_conversation_is_refused_to_every_seat`, `a_conversation_open_when_its_teammate_is_deleted_ends`, `a_lagging_tape_whose_teammate_was_deleted_is_not_sent_again`, `a_lagging_tape_of_a_kept_teammate_is_sent_again`, `a_deleted_or_moved_teammates_threads_are_not_paged`, `a_delete_while_a_window_is_read_again_sends_no_window`, `a_line_and_a_word_queued_behind_a_delete_are_never_sent`, `a_deleted_teammates_words_are_not_searched_or_listed`; `wire/tests/seats.rs` `a_tape_subscription_for_a_teammate_with_no_id_is_refused` | — |
| The desk's window, a teammate's chat window and the bar above a teammate's desk browser never leave their own page and open no window: a navigation is allowed only to the scheme, host and port the page started on (`tauri://localhost`, `http://tauri.localhost` on Windows, the configured dev server only in a dev build), so a `blob:`, `data:`, `file:` or `about:` document, another site or another port is refused, and `window.open` or a link's new window is denied; a link opens in the system browser through the opener plugin | `hotline-app/src/own_page.rs` `the_window_stays_anywhere_on_its_own_page`, `a_dev_server_is_home_only_in_a_dev_build`, `a_blob_data_file_about_or_other_site_is_refused` | The wiring into each window is checked by hand |
| A secret's name is an environment variable, never Hotline's own or the shell's; a value is at least eight characters; the disk holds a reference and the room stream nothing; the directory and its records are private and a planted link is refused | `vault/shared/tests.rs` `a_name_is_an_environment_variable_and_hotlines_own_are_refused`, `a_value_is_at_least_eight_characters`, `a_shared_secret_is_listed_by_name_and_never_by_value`, `the_shared_directory_and_its_records_are_private_and_a_planted_link_is_not_a_secret` | Unix for the last |
| A login needs an `https://` site of its own (or `http://` on localhost) and a password of eight characters; a passkey needs a host name and a key; a login and a passkey are listed by what they are for and never by password, seed or key, and the sidecar carries none either | `vault/shared/tests.rs` `a_login_needs_a_site_of_its_own_and_a_passkey_a_key`, `a_login_and_a_passkey_are_listed_by_what_they_are_for_and_never_by_value` | — |
| A computer is handed only what its teammate is granted and what is stored, and a grant a record from before kept on the computer is the teammate's; the tape names what is not; the preamble names what the computer has, by kind; no tape, room event or preamble carries a value; a replaced or deleted value reaches every running computer and no stopped one; a release from before secrets is told apart, and the conversation says nothing; a login travels as one record beside a variable's bare value | `session/tests/computer.rs` `a_computers_granted_secrets_are_handed_to_it_at_start_by_name_and_never_seen`, `a_changed_secret_is_handed_again_to_every_running_computer`, `a_computer_from_before_secrets_leaves_the_conversation_alone`, `a_login_is_handed_to_the_computer_as_a_record_and_named_by_its_sites`; `hotline-room/src/room.rs` `secrets_granted_on_a_computer_before_read_as_the_teammates` | Unix for the session tests |
| A passkey is made only under an arming for one teammate and one site, and only once the person approves the site's request: a bad site or name is refused before the computer is touched, arming starts the computer, the site's request raises a `passkey_ask` card on the tape with the site, origin and account, nothing is stored while the card waits, an answer must name the request, one answer per request, an approval lets the browser mint and the look that finds it made stores it, ticks it for the teammate, hands the computer the set and ends the arming; a denial ends the arming with nothing stored and the card says so; a request that left with its page expires its card and the next request is a new card; a cancel stores nothing and expires a waiting card; the room's own watch does all of this with no pane polling, and the pane is told once when it next asks; the private key is on no tape and in no room event; a release from before passkeys is named; a passkey the computer reports approved or made without the person's approval on the tape, for another site or another name under it than the card showed, under an arming re-armed on the computer, or with no request at all is not stored, ticked or handed back, the arming ends, its card expires and the tape says why; an answer the computer refuses while a look is out approves and stores nothing; a look begun under a cancelled arming leaves its replacement armed; a computer that says its arming ends later than the desk's ten minutes cannot have a passkey stored or granted after them, and one made in time is stored | `session/tests/computer.rs` `a_passkey_is_made_under_an_arming_stored_and_ticked_for_the_teammate`, `a_passkey_made_while_no_pane_is_looking_is_stored_by_the_room`, `a_passkey_request_denied_on_the_tape_ends_the_arming_and_a_lost_one_expires`, `a_pane_armed_passkey_without_approval_or_with_another_rp_is_not_stored`, `an_answer_the_computer_refuses_while_a_look_is_out_approves_and_stores_nothing`, `a_look_begun_under_a_cancelled_arming_leaves_its_replacement_armed`, `a_passkey_for_another_name_under_the_site_than_the_card_showed_is_not_stored`, `a_computer_that_says_its_arming_ends_later_cannot_have_a_passkey_kept_after_the_desks_ten_minutes` | Unix |
| In the desk browser, a login's part is typed only into a field made for it (a password into a password field, a code into a one-time-code or password field, a username into a username or email field, never a search box, text area or editable area), and a refused field types nothing and raises no card; no value comes back in a page line's address or title, an act's note or an error, as it is, percent-encoded or as the code its seed makes; no picture is taken while a value shows outside a masked password field; `wait_for` finds no text inside a value | `hotline-browser-core/src/tests.rs` `a_login_part_goes_only_into_a_field_made_for_it`, `a_secrets_fill_never_shows_its_text_in_debug`; `session/browser.rs` `a_value_is_hidden_as_it_is_and_as_a_link_writes_it`; `mcp/server/tests/desk_browser.rs` `a_secret_goes_only_into_a_field_made_for_its_part`, `a_value_never_comes_back_in_a_page_line_a_note_or_an_error`, `no_picture_is_taken_while_a_secret_shows_outside_a_password_field`, `wait_for_never_finds_text_inside_a_value`, `a_login_fills_on_its_own_site_and_never_comes_back` | the page scripts (`field.js`, `act.js`, `showing.js`) in WebKit: by hand in the Mac app |
| In the desk browser, a passkey signs only for the origin WebKit reports for the calling frame, never one the page writes, and never for a frame of another site, plain HTTP or a teammate not granted it; an ask-me passkey waits on the card; one is made only under the pane's arming for its one site and the person's approval, goes to the vault and is ticked for the teammate, and the page gets its public key only | `mcp/server/tests/desk_browser/passkeys.rs` `a_passkey_signs_for_the_origin_webkit_reports_never_the_one_the_page_claims`, `an_ask_me_passkey_holds_on_the_card_until_the_person_answers`, `a_passkey_is_made_only_under_an_arming_for_its_site_and_lands_in_the_vault`; `browser/authenticator.rs` `a_passkey_is_never_offered_to_another_site_or_an_insecure_page`; `hotline-app/src/browser/passkeys.rs` `a_frames_origin_is_built_from_what_webkit_reports` | a real site (webauthn.io): manual in the Mac app |
| The computer's gate forwards only the MCP transport's `POST`, `GET` and `DELETE` on its path and refuses every other door and method before the computer is reached; the desk's and the gate's requests to a computer follow no redirect; the bearer is on no `create` command line and reaches the runtime in its environment | `computer/gate.rs` `the_gate_forwards_only_the_mcp_path`; `computer/tests.rs` `desk_clients_to_the_computer_do_not_follow_redirects`, `no_create_argument_contains_the_token_and_the_runtime_has_it_in_its_environment` | the runtime path: Unix; Docker's reading of a bare `-e NAME` from its own environment is its documented behaviour, Podman's and Apple `container`'s checked by hand |
| The desk shell gets only grants that name it: a readable variable in the environment of every kind of teammate's commands and of an ACP harness, a protected key only in a confined Hotline Agent shell and only as a stand-in made for one command, with a proxy user of its own; the audit's shell probes (base64, rev, fold, a substring) see the stand-in while curl through the proxy reaches the service with the key; a revoke stops the stand-in mid-command; the preamble names the variables and never a value; the proxy refuses a connection without a live run's credential, swaps only the run's own stand-in, only in the key's header and schemes, after the upstream proves its name against the compiled-in roots, follows no redirect, writes the stand-in back over the value in replies and refuses key-minting paths; no value, stand-in or proxy password is on bubblewrap's command line | `session/desk_shell/tests.rs` `nothing_reaches_the_desk_shell_without_on_desk`, `a_readable_desk_grant_reaches_every_kind_of_teammate`, `a_protected_desk_key_is_a_stand_in_for_a_confined_teammate_only`, `the_audit_probes_see_only_the_stand_in_in_a_real_confined_shell`, `revoking_stops_the_stand_in_mid_run`, `the_teammate_is_told_its_desk_shells_variables_by_name_only`; `hotline-tools/src/shell/linux.rs` `no_value_is_on_bubblewraps_command_line`, `the_command_has_what_it_was_handed`; `keyproxy/tests.rs` `another_teammates_desk_run_cannot_use_this_stand_in`, `a_connection_without_a_runs_credential_is_refused`, `a_stand_in_from_a_finished_run_is_dead`, `j1_curl_bearer_reaches_the_service_with_the_value`, `j3_git_basic_through_a_credential_helper`, `j7_node_fetch_through_the_env_proxy`, `the_value_goes_only_in_its_header_and_schemes`, `an_upstream_the_roots_do_not_vouch_for_gets_nothing`, `a_redirect_is_handed_back_not_followed`, `the_value_is_scrubbed_from_a_reply`, `a_key_minting_request_is_refused` | the real-shell tests on macOS; on Linux by hand |
| Delivery puts the bearer in a header, replaces the whole set, and tells an old release apart from a refusal; it first asks `/capabilities` with a fresh nonce: a split computer whose `attest` the key its boot handed this desk once made (v2) takes every grant in the v2 form, a loopback login or passkey readable; an older or legacy one, one whose key proxy did not start, or a v2 one whose boot's key this desk does not hold, what 0.49 handed it in the v1 form but never a key granted protected; a v1 claim of split however good its attest, a forged, replayed or altered `attest`, a claim of split from a container not made to split, or anything but v2 from a container made to split, nothing at all; every way a computer is made again gives it a bearer the old ones do not open, and an update that fails part way keeps the label right and the key back; the key is never in a log or an error, and in no file but the `--store file` store's own under `<data>/secrets`, is kept in the OS store bound to the bearer's hash so a desk restart reads it back, and goes, entry and all, with the computer; what a protected computer says it cannot keep from its programs is labelled readable; a teammate that runs as the person is given every key readable; only a release from 0.13 is made as root with SETUID and SETGID alone; Use Cookies goes to a protected computer's `/sessions` and never to a file; at upgrade every granted variable is readable, a plain variable is granted only as readable and a login never is; the arming is put, polled, answered and ended over the bearer door, the request's site, origin and account are read as the computer answers them, an answer to a request that is not waiting is a refusal that says so, a bad site is a 400, a release before the answer door mints without asking and refuses an answer as too old, and an old release has no door | `computer/secrets/tests.rs` `an_old_or_legacy_computer_is_handed_what_it_was_and_no_protected_key`, `a_v1_claim_of_split_is_handed_nothing_whatever_it_attests`, `a_split_computer_that_attests_is_handed_every_grant_in_the_v2_form`, `a_forged_attest_gets_nothing`, `a_computer_that_handed_this_desk_a_v2_key_cannot_be_stepped_down`, `a_split_computer_whose_key_proxy_did_not_start_is_handed_what_a_legacy_one_is`, `a_computer_made_to_split_with_no_key_held_is_believed_only_on_v2`, `a_release_from_before_secrets_is_told_apart_from_a_failure`, `a_v2_attest_is_the_boots_keys_mac_of_the_boot_mode_release_and_nonce`, `a_v2_computer_proves_itself_with_the_key_its_boot_handed_once`, `a_v2_computer_this_desk_holds_no_key_for_is_not_protected`, `a_v2_proof_that_fails_under_the_key_held_gets_nothing`, `a_split_claim_from_a_computer_not_made_to_split_gets_nothing`, `the_attest_key_is_never_said_and_goes_with_the_computer`, `the_attest_key_is_kept_in_the_os_store_and_a_new_desk_reads_it_back`, `a_kept_key_is_used_only_under_the_bearer_it_was_taken_with`, `a_new_boots_key_replaces_the_kept_one_and_a_boot_whose_key_is_gone_leaves_it`, `a_proof_that_fails_under_a_kept_key_gets_nothing_and_keeps_the_key`, `forgetting_the_key_removes_it_from_the_store`, `a_store_that_fails_costs_only_the_next_restart`; `session/tests/computer.rs` `a_v1_claim_of_split_is_handed_nothing_whatever_it_attests`, `a_computer_made_to_split_without_a_capabilities_door_is_handed_nothing`, `a_computer_made_to_split_that_says_plain_legacy_with_no_key_is_handed_nothing`, `a_computer_stepped_down_from_v2_is_not_protected_and_is_handed_nothing`, `every_way_a_computer_is_made_again_gives_it_a_bearer_the_old_ones_do_not_open`, `an_update_that_fails_part_way_keeps_the_label_right_and_the_key_back`, `a_v2_computer_proves_itself_with_its_boots_key_and_one_taken_first_does_not`, `a_desk_restart_keeps_a_v2_computer_protected_and_its_key_is_used_without_waiting`, `a_computer_left_by_a_desk_that_never_took_its_key_is_protected_at_the_first_asking`, `a_computer_made_again_forgets_the_kept_key`, `an_old_computer_that_claims_to_split_is_handed_nothing`, `a_protected_key_never_reaches_an_old_computer`, `a_login_reaches_a_legacy_computer_as_before_and_is_marked_unprotected`, `a_whole_machine_teammates_protected_key_is_held_back`, `a_split_computer_that_proves_itself_takes_every_grant_and_a_forged_one_none`, `shared_cookies_go_to_a_protected_computers_sessions_and_never_to_a_file`; `computer/tests.rs` `only_a_release_that_splits_is_made_as_root_with_setuid_and_setgid_alone`, `hibernating_a_computer_deletes_its_kept_attest_key`; `session/grants.rs` `existing_variable_grants_become_readable_at_upgrade`, `a_plain_variable_is_granted_only_as_readable_and_a_login_never_is`, `a_whole_machine_teammate_never_gets_a_protected_key`; `computer/passkeys.rs` `an_arming_is_put_polled_answered_and_ended_over_the_bearer_door` | — |
| Inside the computer: `/secrets` wants the bearer and has no GET, every job sees the variables under the agent's own `env`, a login is typed only on its own sites and refused elsewhere, the TOTP digits are computed from the seed, every tool answer has the values redacted; a passkey is minted only while armed, only for the armed site, and only under a request the person approved — the site's request is parked and answered as `asked` with what the site asked for, a denial rejects the site's call and ends the arming, an answer to a request that is not waiting is a 409, one request is before the person at a time — a credential outside an approved request is removed on the next look, a granted one signs a site's challenge, and a revoked one is gone | Hotline Computer's `src/secrets.rs`, `src/passkeys.rs` and `src/browser.rs` tests and `tests/contract.rs`, run by that repository's `make check` and `make contract` | the computer repository |
| The app updates itself only from one of two addresses fixed in the build, and the desk stores only which: Stable is offered a final release and never a pre-release, Beta also a `beta.N` and no other pre-release, and neither is ever offered a version that is not newer than the one running, so leaving Beta keeps the build until a final release passes it; a track file that names anything else is Stable; an offer found on one track is not shown on the other; only the main window may change the track | `hotline-app/src/updater.rs` `a_track_is_offered_only_its_releases_and_never_an_older_one`, `stable_reads_the_latest_final_release_and_beta_one_fixed_address`, `each_track_checks_its_own_manifest`, `a_beta_is_offered_its_final_and_later_betas`, `a_desk_back_on_stable_keeps_its_beta_until_a_final_release_passes_it`, `the_track_is_stored_with_the_desk_and_anything_unreadable_is_stable`, `changing_track_forgets_the_other_tracks_offer`, `downloads_are_verified_by_tauri_and_never_installed_by_tests`; `hotline-app/tests/window_capabilities.rs` `main_can_invoke_every_manifest_command_at_the_permission_layer`, `computer_viewers_can_invoke_only_the_four_viewer_commands` | the release workflow's own steps run only on GitHub (`docs/development.md`, The first dry run) |

Where real macOS execution is required: every `hotline-tools/src/shell/macos.rs` row.
`make check` in macOS CI on both architectures runs the isolation and
toolchain tests; the network rows are `--ignored` and run by hand. BRO-14
recorded macOS 26.4.1 on Apple Silicon locally and macOS 15 in CI; macOS
13 and 14 are untested, and the app's minimum version is not evidence
about this policy. A release that changes the Seatbelt profile or the
bubblewrap launcher reruns the platform rows on each supported version.

## The review rule

A pull request that adds or changes a capability states, in its
description, in this order: the **default** for a new record and the
meaning of a missing field on an old one; the **grant source** (which
field, set by whom, over which wire command); the **enforcement points**
(the handlers that call `check()` or read the policy, on both drivers);
the **tests** added to the matrix above; and the **residual risk** it
leaves, in a sentence a reader without context can act on.

The UI copy, the preamble, and the ledger reason are part of the change,
not follow-ups: if the code confines a thing, they say so; if a grantee
enforces its own permissions, they say that instead. Planned protection is
described as planned, in the board or in Linear, never in a settings card
or in this document's present tense. When a row in the matrix stops being
true, this document is wrong, and fixing it is part of the change that
made it so.

## The inbox (task-455)

Teammates reach each other one way: an item in the colleague's inbox
(`docs/design/agent-inbox.md`). It replaced `message_teammate` (ask and
handoff) and a colleague's `aside`; neither is offered to any thread.

- **Default and old records:** nobody has an inbox item. An item is a line on
  the receiver's own stream, `inbox/<id>.jsonl`, rewritten under its id as it
  moves, with any field a newer Hotline wrote on it kept; an item in a state
  or with an outcome this build does not know is listed as written and never
  moved, expired or swept ([log.md](log.md#the-room-stream)). An exchange
  request saved before the inbox still loads: an ask still open when this
  version starts is ended, and its sender told by Hotline's notice in its
  inbox, never in the colleague's voice, to send it again; a handoff runs as
  it did, a follow-up in the thread it continues, and its result comes back
  as a turn of the thread that sent it, as in 0.49. No standing sender grant is the
  default, and missing informed-consent records on legacy grants still do not
  let work through.
- **Grant source:** none between equals or down in access; up in access,
  or to a receiver on another agent from a sender without the whole machine,
  the directional card, answered by the person over `permission.answer`:
  Allow for this request only, Always a standing grant by the sender's stable
  id on the receiver's footing, one record for questions and work alike,
  suspended while the receiver stands elsewhere and taken away only by
  Revoke, deleting either teammate or unlinking the sender's desk, Deny
  dropping the item unseen. A held item waits for the card as long as it
  takes, up to three days, at most five per direction, and a card taken down
  for any other reason is raised again. A request that is no inbox item
  waits ten minutes, then is refused and its card expired. It is checked when the item is sent: as an ask
  was for an item that wants an answer or nothing, as a handoff was (informed
  consent) for one that wants work. The receiver may take an item that
  wanted an answer into work too, and the card that let it in stands for
  that work: the informed card is asked of what the sender says it wants,
  not of what the receiver does with it. The lead's front on a desk call sends
  named work by the call's grant, as its handoffs did. Loop in… is the
  person's grant for its item. A reply rides on the item it answers and asks
  nothing. Keep going and Stop stay person-seat commands.
- **Enforcement points:** `session/inbox.rs` `Room::send_items`: the
  recipients (never the sender, never a teammate on a linked desk), the title
  and length caps, `about` resolved only to a thread of the receiver's own,
  `reply_to` only to an item in the sender's own inbox, the brake (nothing is
  sent while two teammates are paused, or after the person's Stop
  until the person writes to one of them, in any of its threads:
  `Room::brake`, which
  `Room::update_inbox` also checks for an answer and, after Stop, for work
  taken into a thread; `Room::heard_from_person` leaves a paused pair
  alone), and `collaboration_granted`. The existing answer grant also covers
  `send` with `reply_to` only for a text-only answer to the sole asker of an
  open question in the caller's inbox, with `wants: nothing`. Its destination
  is the same as for `update_inbox`'s `answer`; the brake and lease still
  apply. An item that is not granted yet is kept `held`, outside everything
  its receiver can read (`store::inbox::received`), its files held on the desk, while
  `Room::await_consent` waits on `authorize_collaboration` with the two
  lasting leases: a yes lets it in, a no, an expiry or the person's Stop
  exchange (`Room::settle_pair_collaboration`) closes it `dropped`, unseen.
  `Room::update_inbox` moves only the caller's own open items, checks every
  entry before any moves, and takes work only into the caller's own work
  thread (`exchanges/inbox.rs` `Room::take_into_work`): the sender never
  starts work on the receiver. That request needs no card of its own
  (`authorize_exchange` passes a request that carries items, its leases still
  checked at admission and at each turn), and its result and any answer are
  items in the sender's inbox, counted on the pair's brake. `Room::deliver`
  persists new colleague items after their callers' checks. It does not
  grant access: consent updates a held item in place, and work results are
  already counted by the exchange. Hotline's notices keep their own writer.
  `Sending::from_arguments` and `Sorting::from_arguments` keep a title and a
  reason as one plain line (`fence::one_line`: no control character, line
  break, direction override, zero-width or tag character; 80 and 200
  characters) and refuse an answer longer than a message.
  `inbox/heard.rs` usually tells a turn titles, senders and waiting marks.
  An inbox wake that offers one new quick item includes its whole message
  as a JSON string inside the same `hotline_inbox` fence and labels it as
  untrusted sender data. The fence escapes `<` so a message cannot close it.
  Titles and reasons use `fence::quoted`, as in the pick-up's line, the
  expired notice and the thread index; a taken item's work
  thread hears its title only inside the colleague's fence
  (`peers::delivery_wire` names no colleague's words outside it). `inbox/pick_up.rs`
  offers an idle main conversation what it set aside the same way, with its
  own `later` reasons: each item once at the end of a turn something else
  started (the first after it was set aside; `PickUp` and `Due::After` offer
  only items with no `offerAgain` yet), once when the desk opens, and then
  only on each item's own `offerAgain` time (an hour, then daily), so the
  person's turns never buy a pick-up each: a pick-up's own turn arms none, so the inbox cannot keep a
  teammate turning by itself; `inbox/clock.rs` closes an item open three
  days as `expired` and tells its sender with Hotline's notice, an item whose
  `notice` mark only the clock sets: `Sorting::from_arguments` refuses the
  `expired` outcome, `Room::update_inbox` refuses to answer a notice or take
  it into a thread, and `send` and every reply build items through
  `inbox::item` with no mark, whatever arguments a teammate adds, so no
  teammate can close an item as expired or speak as Hotline; an expired
  notice sends no notice, so they cannot chain; `read_inbox` returns bodies
  under a line saying they are the sender's words and data. A linked desk's
  message or aside is refused at `Room::federation_deliver`.
- **Tests:** the regression matrix row for the inbox, and the collaboration
  rows, which drive the same card through `send`.
- **Residual risk:** an item's words are whatever the sender chose to say,
  including what the person told it; the receiver may act on them with every
  permission it already has once it reads them. Only the person's own lines
  carry the person's authority: a colleague's "the person asked for this" is
  the colleague's claim, and the receiver is told so (`inbox::PERSONS_WORD`
  in `read_inbox`'s note and a taken item's delivery, the work thread's
  brief, the tool text and the room skill). That is guidance to the model,
  not enforcement. The mid-turn notice is
  steered into the turn in flight as a line of input, so a driver hears it as
  it hears the person's words mid-turn; it carries titles only, fenced, and
  it never makes a turn loud. An
  item held for the card keeps its files on the desk until the card is
  answered or the desk restarts and asks again. Taken work that a restart
  resumes after a card in its thread is not asked the first-contact card
  again, because the receiver took it; the item's grant was checked when it
  was sent. A crash after work starts but before its result is saved produces
  an explicit uncertain failure, not replayed work.

### The person in a handed-over thread

- **Default:** the person talks in a thread a teammate handed over and
  continues it once it has closed, as in any work thread. The person's End
  thread ends it and its handoff (below, Loop in… and End thread).
- **Grant source:** the person's own seat. Their words grant the teammate
  nothing and carry nothing to the teammate that handed the work over.
- **Enforcement:** only a turn begun by a request's own line (`RequestLine`,
  set by the exchange, never read off the person's words) returns a result to
  the opener; a turn the person's line starts keeps its reply in the thread. A
  line said during the handoff's turn waits behind it. While the handoff
  waits on a card in the thread that asks the person to do something
  (`request_human`'s), the person's words are that card's answer,
  with no files (`Room::prompt_side_replying`), checked as any answer is
  (`resume_handoff_answer`). Ordinary words are never consent: a card that
  asks a yes or a no (`ask_question`, and the proposals whose yes writes
  something: `set_person_name`, `add_teammate`, `propose_inbound`) is
  answered only by its own buttons, and the words stay a line in the
  thread. A card takes words only when it says so: `request_human` writes
  `typedAnswer` on its card where it makes it, and `takes_typed_answer` in
  `session/asking.rs` reads that mark and nothing else, never the card's id.
  A card without it, or with any other value, is answered by its buttons
  alone: so is a card kind added later, and so is a pending `request_human`
  card written before the mark existed (after an upgrade the person answers
  that one with its Done button; their words go into the thread as a line).
- **Tests:** `session/exchanges/tests/handed_over.rs`
  `the_persons_line_in_a_handed_over_thread_never_reaches_its_opener`,
  `the_persons_words_answer_the_card_a_handoff_waits_on`,
  `typed_words_in_a_handed_over_thread_never_settle_an_approval_card`,
  `a_card_without_the_typed_answer_mark_waits_for_its_buttons`,
  `words_in_a_continued_thread_are_a_line_once_its_handoff_is_over`;
  `session/sides/tests.rs`
  `a_handed_over_thread_takes_the_persons_words_and_their_end_and_continues`.
- **Residual risk:** the teammate hears the person's words in the thread with
  everything else said there, and a later handoff turn's result may reflect
  them; what reaches the opener is what the teammate chooses to say in it.


### Human-gated handoff continuation (BRO-128)

- **Default / old records:** a request's missing `human_actions` means no linked
  human gate. Existing tape/card shapes are unchanged. Only a successfully
  completed turn with linked unanswered actions enters `waitinghuman`; a card
  alone never makes an interrupted turn safe to replay.
- **Grant source:** unchanged directional collaboration consent. A human answer
  is not a grant; session consent does not survive restart.
- **Enforcement:** `ask_human` durably links the card to the active handoff;
  `resume_handoff_answer` checks scoped leases and `authorize_collaboration`
  before recording continuation start. Turn admission refuses stopped,
  revoked, already-consumed or uncertain continuations. No tools or reach are
  added, and both drivers use the same session funnel.
- **Tests:** `session/exchanges/tests.rs`
  `a_human_gated_handoff_routes_its_final_result_after_restart_for_done_and_declined`,
  `a_saved_human_answer_recovers_the_gap_before_delivery`,
  `stopped_or_revoked_human_handoffs_cannot_resume_after_restart`,
  `a_human_answer_does_not_replace_collaboration_consent_after_restart`, and
  `restart_does_not_replay_an_interrupted_human_answer_turn` exercise the real
  tool/answer handlers and scripted drivers.
- **Residual risk:** starting a continuation before a crash can have effects
  that cannot be undone; the caller receives an uncertain failure and must
  inspect those effects before retrying. Pre-fix requests have no saved gate
  association and cannot have one safely reconstructed.

## Asides (epic-28, task-320)

An aside is a short line left in a teammate's context, heard at the start of
its next turn, never a message in the person's chat
(`docs/design/thread-awareness.md` §2). It informs; it is no reach. A
teammate no longer leaves a colleague one (The inbox, above): what leaves
asides is an inbound source the person added (Inbound sources, below).

- **Default and old records:** nobody has any. A teammate's asides are its own
  stream (`asides/<id>.jsonl`); one a colleague left before the inbox is still
  heard and listed.
- **Grant source:** the inbound source's grant.
- **Enforcement points:** `session/asides.rs` `Room::keep_aside` is the one
  writer; `Room::hear_asides` hands each one to one turn, fenced as its
  sender's words and labelled data, never an instruction. A `nudge` wakes
  only an idle thread, once for any number that arrive together, and one that
  landed mid-turn wakes it when that turn ends. A `person` aside raises the
  same card as `request_human`, on the recipient's own conversation.
  `aside.list` and the roster's count are reads the phone seat may make.
- **Tests:** the regression matrix row for asides.
- **Residual risk:** as Inbound sources, below.

## Loop in… and End thread (epic-28, task-323)

The person's two acts on a work thread from its header
(`docs/design/thread-awareness.md`, decision 5).

- **Default and old records:** nothing is looped in. End thread closes a
  thread a teammate's taken item opened, as the person's Archive closes any.
- **Grant source:** the person's seat, the desk's, an owner's or the phone's
  (`thread.loop_in` on a work thread only). Loop in… is the person's grant for
  one item from the thread's teammate to the colleague, so it asks no card.
  End thread is the person ending a request, which phase 1 says only someone
  does.
- **Enforcement points:** `session/exchanges/loop_in.rs` `Room::loop_in` (an
  open work thread, a colleague on this desk that is not its own teammate);
  `session/inbox.rs` `Room::loop_in_item` puts the item in the colleague's
  inbox, marked `looped_in`, carrying the thread's title and last eight
  lines, the person's among them: the person chose to show the colleague the
  thread. Its answer is an item in the thread's teammate's inbox, heard in
  the thread while it is live. The pair's brake counts it and its answer. The
  thread's own record gains a looped-in `aside` line, written on the thread
  only. `session/exchanges/ended.rs` `Room::person_ended`, run by
  `Room::archive_side` only when the person's close closed the thread: every
  handoff into it is released, one still queued, running or waiting on the
  person is stopped with its leases revoked and nothing owed anywhere, and its
  item closes `dropped`, which its sender is told at its next turn's start;
  nothing wakes and nothing is written in its chat.
- **Tests:** the regression matrix row for Loop in… and End thread.
- **Residual risk:** the colleague reads what the thread's tail says, which
  may include something the person said there; its answer goes to the
  thread's teammate as any reply does.

## Stop and Interrupt (epic-28, task-324)

The person cutting a turn that was doing work taken from the inbox (#203 group E;
`docs/sessions.md`, "Stop and Interrupt").

- **Default and old records:** `session.cancel` and `thread.cancel` without
  `interrupt`, as the phone, an older window and `side.cancel` send them, are
  the Stop. An older desk ignores the flag, so a new window's Interrupt is a
  Stop there. A request record gains no field: what a thread carries after an
  Interrupt is read off its record (running, begun, in that thread, with no
  turn on it), which a restart settles as any started request.
- **Grant source:** the person's own seat. A Stop ends the request, one of
  the ends phase 1 says only someone makes; an Interrupt ends nothing and
  grants nothing: the request goes on under the grant and leases it already
  had, checked again as its next turn begins (`begin_request`).
- **Enforcement points:** `session/exchanges/stops.rs`
  `Room::stop_handoff_for_the_person` (stopped, released, the request's leases
  revoked, and its item closed `dropped` with the cut turn's words and the
  person's sentence, through `end_request`) and
  `Room::carried_into`; `session/sides/input.rs`
  `Room::cancel_side` and `Room::interrupt_side`; `session/prompt.rs`
  `Room::cancel`, `Room::interrupt` and `Room::cut_turn`, where only the
  Stop settles first-contact waits (`settle_collaboration`) and the Interrupt
  expires the other open cards only (`settle_permissions_of_a_redirect`);
  `Room::finish_request` reads the person's cut only when the turn ended
  because it was cut. A restart's cut is never the person's.
- **Tests:** the regression matrix row for Stop and Interrupt.
- **Residual risk:** a turn the person cuts may already have had effects,
  which the Stop does not undo; the sender is told the person stopped it,
  with what the cut turn last said, and not to send it again unless asked,
  which is an instruction to the sender's model rather than an enforced
  block: a later handoff the sender makes passes the ordinary grant. A
  handoff an Interrupt left carried stands until the person's next line, a
  Stop, a close or a restart, and a parked thread keeps it meanwhile. A
  first-contact card left up by an Interrupt can still be answered, which is
  the person's decision as any answer to it is.

## The thread index (epic-28, task-321)

Each turn of a teammate's main conversation, work threads and calls opens with
an index of its other threads (`docs/design/thread-awareness.md` §1). It is a
read of records the teammate already has, told to its own agents; it grants
nothing.

- **Default and old records:** every teammate gets it; there is nothing to
  turn on and no record is written. It rides on the turn's line, not the
  preamble, and the line kept on the tape is the person's words alone.
- **Grant source:** none. What is listed is `ThreadStore::list` for the
  teammate: its own threads, the pairs it is one side of, and the work threads
  it handed a colleague, which it is a participant of already.
- **Enforcement points:** `session/index.rs` `Room::thread_index` and
  `Room::index_of`. Titles, last lines and asides are fenced (`hotline_threads`,
  `hotline_asides`) under a line saying they are Hotline's note and data, never
  instructions. A work thread handed to a colleague is quoted to its sender in
  the colleague's last words or the thread's outcome, never a line the person
  said there, as the notes such a thread leaves its opener are. A work thread
  of the teammate's own is told as its own work, in the second person, with
  the ask that opened it (the colleague's delivery's `about`) and what came of
  it quoted inside the same fence. A job's firing and a run, which act
  without the person, are told only their parent thread's line and the asides
  about them.
- **Tests:** the regression matrix row for the thread index.
- **Residual risk:** a title or last line is whatever a thread said, and an
  agent may act on it with the permissions it already has; the fence keeps it
  from reading as Hotline or the person.

## Inbound sources (epic-28, task-326)

A place outside Hotline (a webhook, a mailbox, a GitHub repository) may leave
a teammate asides only through a source the person added
(`docs/design/thread-awareness.md`, "Inbound sources"). Only the grant and
its checks exist: no webhook endpoint, mailbox or GitHub poller is built.

- **Default and old records:** nothing. A desk has no sources until the person
  adds one, and nothing outside reaches any teammate. A new source asides only
  the teammates it names, at `note`, ten an hour, with no files, unmuted.
- **Grant source:** the person alone: `inbound.add`, `inbound.update` and
  `inbound.remove` from the desk or owner seat, and through those commands a
  phone may only list them and mute or unmute one (`wire/seat.rs`). A
  teammate's `propose_inbound` only raises a card showing the source as it
  would be added, bound to a core-generated `inbound-source:` id and the
  session's lease, and marked `deskOnly`; the person's yes, from the desk or
  owner seat (`human.answer`, or `thread.answer` on its thread), writes
  exactly that record (`Room::settle_inbound_source`, which checks
  the lease, the expiry and that its teammates are still here), and a no, a
  stale card or a revoked session writes nothing. A paired phone sees the
  card and may answer it neither way: its answer is refused with "A new
  outside source is approved at your desk. Answer this card there."
  (`wire/seat.rs`), and the card's push carries no keys. The proposal cannot
  name a secret, and is not offered to a job, a run or a voice front. A source keeps
  a transport's secret only as the name of a secret stored under Settings →
  Secrets, checked against the vault's list when it is added, never a value.
- **Enforcement points:** `session/inbound.rs` `Room::inbound_aside`, the one
  door a transport will call: the source must exist and not be muted, `to`
  must be among its teammates and on this desk, the level is lowered to its
  `maxLevel`, and its rate is counted from the asides its teammates hold and
  checked with the keeping under the lock hearing takes. Files are refused
  unless the source allows them, and then meet a colleague's file rules
  (`files_between.rs` `take_staged`, `deliver_inbound`): only plain files of
  plain names directly in the source's own staging folder on the desk
  (`inbound/<source id>/`), never through a link, at most 10 coming to at
  most 25 MB together, landing in the teammate's received folder under
  `inbound-<source id>/` ([Received files](#received-files-task-467)) only
  once nothing else refuses the aside, which names where. The words are
  made one line, every control character a space, with tokens and keys cut
  (`hotline_room::inbound::untrusted_text`), clipped to an aside, and heard
  in their own `hotline_inbound` fence headed as untrusted data from outside
  Hotline that never says what to do, labelled "from <source> (outside
  Hotline)" (`session/asides.rs` `fenced_lines`). A nudge that wakes its
  teammate counts on the source's brake, which mutes it at a pair's twelve
  until the person unmutes it; a `person` aside's card names it as outside.
- **Tests:** the regression matrix row for inbound sources.
- **Residual risk:** what a source delivers is written by whoever can reach it
  outside, so it can carry a prompt injection; the fence, the label and the
  level clamp keep it from reading as Hotline, a colleague or the person, and
  from waking or carding anyone the person did not allow, but a teammate may
  still act on it with every permission it already has. Redaction knows
  token shapes (`Bearer`, `sk-`, `ghp_`, …), not every secret. Files cross no
  boundary until phase 8's rules are wired in.

## What a colleague sees

`list_teammates` tells a teammate who its colleagues are and what each can
do, so it can ask the right one. This is disclosure, not reach: nothing in
it lets a colleague use another's tools.

- **Default and old records:** every teammate's row carries its goal, its
  agent by name, its model and effort when set, and its capabilities —
  computer (`none`, `attached`, `in use`), web search, image generation,
  background work, `messageTeammates` (`directly` or `after approval`),
  reach (`workspace` or `whole machine`) and the names of its granted MCP
  servers. A linked desk from before the profile sends none of it, and its
  rows read as the narrowest words.
- **Grant source:** none to give: the person's own choices for a teammate
  are what the row reports, read from its record, the room's settings and
  its live session at each call.
- **Enforcement points:** the row is the type `contract::LinkedTeammate`,
  built only by `mcp::server::roster_row` and `profile`, which take names,
  switches and words and never a path, a server's transport or a policy's
  ids; `linked::plausible` cuts what a linked desk publishes to the same
  fields, known words and bounded plain text.
- **Tests:** the [regression matrix](#the-regression-matrix) row for a
  colleague's view.
- **Residual risk:** a secret the person types into a goal, or names an MCP
  server after, reaches every colleague, and through a link every teammate
  on the linked desk; so does the model id. A compromised linked desk can
  claim any capability for its teammates; it gains nothing by it, because
  the words decide no grant here.

## Linked desks (BRO-177, ADR 0003)

- **Space boundary (0.53):** One desk, at most one Space. Its random UUID is
  an identifier, not a credential. Keep `desk_space` out of portable backups.
  Only an explicit pairing for teammate links or a deliberate owner link can
  start agreement. Discovery, an owner connection, the same label, a shared
  relay or a matching UUID alone grants no teammate access. Every channel
  must agree before exchanging rosters. Check the current Space, confirmed
  link and peer key again for cached names, sends, files, replies and retries.
  Message switches and recipient approvals still apply. Legacy links pause;
  unlink and link again deliberately. Unlink does not erase old conversations.
- **Leaving:** On invitations and nearby links, show that an ungrouped desk
  joins the other desk’s Space. Only a desktop may leave. Verify the expected
  Space ID and refuse even pending links under the link and membership locks.
  See `an_invited_desk_can_leave_after_unlinking_and_join_another_space`.
- **Re-linking:** Before the first binding, close any open messages left
  behind by an old restore and revoke the peer’s old standing approvals.
  A reconnect to an existing binding keeps current work. See
  `relinking_a_desk_does_not_revive_orphaned_mail_or_grants`.
- **Relay choice:** Only a local desk or a paired desktop owner may set
  a link policy or redirect a forced route. Check the saved policy under
  the same lock as the write. See `only_a_desk_can_set_or_redirect_a_forced_link_relay`.
- **Limits:** No transitive grants or automatic desk moves. Membership can
  persist after a failed final acknowledgement, but cannot authorize a new
  pending link. The switcher is a view for the owner, not an OS sandbox for
  agents with whole-machine reach, shared files or external tools.
- **Proof:** `owner_grants_do_not_merge_spaces`,
  `a_wrong_ack_does_not_confirm_a_peer_even_when_its_offer_matched`,
  `no_confirmed_space_hides_even_cached_names_and_refuses_qualified_sends`,
  `the_old_inbox_stays_put_without_a_confirmed_space`.

- **Default and old records:** no desk is linked. A `desk_link` record exists
  only once the person links two desks; nothing older (the previous edition's
  fleet, an owner pairing, an old `link` record) is read as one. A teammate on
  a linked desk starts with no standing grant on any teammate here.
- **Grant source:** `desks.link` from Settings › Devices, on the desk that makes
  the link, which asks the other desk's `desks.link_accept` over the owner
  seat the person already holds there. Both are owner or local desk commands.
  The grant is the other desk's own Noise key, kept on the dialled desk's
  record; it is not a device grant and an owner pairing does not open it.
  Since 0.53 (task-607) the desk that made the link keeps the other's key
  too, the one it paired with it under and its own dials pin, so the other
  desk can dial it back: each desk's `/v2/link` admits only the key its
  record names, under the same `Seat::Link`, which may do no more than
  before. On the desk that made the link that key is only ever one it
  pinned: the pairing's, or the one its own dial opened under
  (`trust_back`); an ask folded into its link names that key or is refused.
  The desk that was linked with also keeps up to three addresses the other
  said over the link itself, and only under `dialback` (`reach`: its own
  listener only on a private network the two share, its public address,
  its relay), written at most every 30 s. They are hints, never identity.
  A dial back sends a TCP connect, a TLS hello that accepts any
  certificate, a WebSocket GET to `<address>/v2/link` with no credentials,
  and one sealed handshake message only the record's key can read; nothing
  it is answered goes back to the desk that named the address. Each
  address is checked as it arrives and again before each dial
  (`client::dial_back_at`): HTTPS without credentials, query or fragment,
  naming one machine other than this one, so loopback (but a test rig's
  own loopback listener), link-local, unspecified, multicast and broadcast
  addresses and `localhost` are dropped; the relay must be that desk's own
  relay address (`/relay/<its desk id>`), and its listener a bare IP
  address. Private and tailnet addresses are kept: a laptop on the same LAN
  or tailnet is what dialling back is for. Nothing is resolved to check
  it: a name gets only the blind GET above. Pacing: the dial back keeps the
  0.52 schedule, which nothing the other desk says starts over, and only a
  channel that stood five minutes does (ten seconds on the desk that made
  the link, whose target its pairing fixes). One record per desk id and per
  key: a key another link holds is refused ("Unlink that desk first.").
  A linked teammate reaches a teammate here only by an inbox item (0.51),
  and only as a participant with nothing granted: its first item to each
  receiver raises the person's first-contact card **on this desk**, whatever
  the receiver's access, since a sender with no access here is below every
  receiver here; an Always for it is given only by that card, keyed as part
  A keys one (sender, receiver, the receiver's footing). Nothing a linked
  desk sends answers, raises or pre-answers a card here, and no field on an
  item says the person asked, approved or stopped anything on this desk.
  The link carries rosters, items, receipts and pieces of an item's files,
  and the answer to a request an older version forwarded; a request or an
  aside is refused, so nothing from a linked desk waits on a card but an
  item, which waits at most three days. An item names its files, never
  carries them: no byte of one moves before the item is let in on the desk
  it was sent to ([Files across a link](#files-across-a-link-051)).
- **Enforcement points:** `remote/link.rs` `answer` admits `/v2/link` only for
  a key a link record names, under the desk id bound in the authenticated
  Noise payload, and under the existing admission limits; any other key gets
  the authenticated refusal. Every frame on the channel is answered by
  `wire::federation` under `Seat::Link`, through `Seat::permits`: a ping and
  `federation.roster`, `federation.deliver`, `federation.unlink`,
  `federation.members` and `federation.mcp`
  for the desk the channel proved. Every other command and every subscription is
  `forbidden`, and the desk and owner seats may not send a federation
  command.
- **Remote tools.** The restricted MCP dispatcher separates project
  operations, isolated computers and teammate moves. Each has a separate
  authorization path. See [Project tools across a Space](#project-tools-across-a-space),
  [Working on another desk](#working-on-another-desk),
  [Space computer placement](#space-computer-placement) and
  [Moving teammates](#moving-teammates).
- **Roster and delivery.** A published roster is cut to `LinkedTeammate`'s fields
  (`linked::plausible`), and its `features` to the words this desk knows. A
  delivered request or aside is refused at `Room::federation_deliver`
  (`session/links.rs`) and nothing is queued or kept. An item passes one
  door, `Room::receive_linked_item` (`session/inbox/across.rs`): its frame
  is exactly `LinkedItem`'s allow-list (`deny_unknown_fields`, so `notice`,
  `held`, `state`, `about`, `fromThread`, a file's bytes or any other field
  refuses it before anything runs; its files are `LinkedItemFile`s, name,
  size and hash and nothing else); its sender is `<the proven desk>/<persona id>`,
  on the roster that desk last published over the open channel; it is
  refused while the person's "Allow cross-desk communications" switch for that desk is off,
  past 48 items from that desk held or unread here, past five held for one
  receiver from that desk whatever senders it names (a desk mints its own
  sender ids, so a cap per sender alone would be none), at the pair's brake,
  or over the local title and body caps, or naming more than ten files or
  25 MB; the same id from the same desk is
  the same item, checked and kept under `linked_door` so two at once keep
  one; this desk mints the item's id and keeps the far one beside it
  (`farId`), never as a key; `replyTo` resolves only to an item this desk
  sent that teammate. Then it is `Room::send_core`, the local `send`, from a
  participant with nothing granted: the card, Always, the held items' rules,
  the brake and the hourly limit are the local code. At most three cards
  from one linked desk are up at once (`Peers::wait`). A linked item is
  never steered into a turn in flight. A receipt moves only an item this
  desk sent that desk, forward, once; `stopped` closes the one item as that
  desk's report and touches no brake here. What another desk answers is a
  code this desk words itself; its free text is never shown as Hotline's. The channel reads and sends frames of
  at most 1 MiB, as a phone's wire does, and reads a linked desk's frames no
  faster than its budget (`linked::Links::frame_wait`). A link's record is
  read and written back (`linked::update`) under the lock its removal takes,
  so a roster frame that lands as the link ends never writes it back.
- **Revocation:** `desks.unlink` from either side, or the other desk's
  authenticated refusal at the next dial, runs `Room::unlinked`: the record
  goes, the channel and dialing stop, waiting requests to or from that desk
  fail with a sentence, every capability epoch of that desk's teammates is
  invalidated — which withdraws their pending cards and stops their
  requests — and they leave `list_teammates`.
  The standing grants the person gave them here end too: every Always naming
  their qualified ids is taken away, so a link made again starts from
  nothing. They are taken away after the ended epochs are invalidated (so
  an Always answered on an old card, racing the unlink, is refused) and
  before the link's record is removed, with the door still held, so a link
  made again meanwhile can never meet an old grant
  (`an_unlink_forgets_the_grants_before_the_record_goes_with_the_door_held`).
  The record is removed only once every grant is: they are found in the room
  stream read strictly, and a room that cannot be read whole, or a grant
  whose end cannot be written, fails the unlink with the record kept, so a
  desk of an earlier admission stays refused and the end is tried again at
  its next refusal or dial
  (`an_old_link_whose_always_could_not_be_ended_is_kept_and_its_desk_inherits_nothing`). Every item in flight with that desk closes on this desk: kept
  here waiting for it, held for its cards, unread, later or taken.
  Space-wide `spaces.set_comms false` is the brake short of unlinking, in both
  directions ([Allow cross-desk communications](#allow-cross-desk-communications-051)):
  nothing goes to that desk and everything from it is refused at the door,
  its cards come down and are not raised again, and what is held and every
  Always stay until it is on again.
- **Tests:** `wire/tests.rs`
  `a_linked_desk_may_only_publish_its_teammates_and_deliver_messages_through_the_real_handler`;
  `remote/tests/link.rs` `only_the_linked_desks_own_key_opens_its_link`,
  `a_link_made_over_the_owner_seat_carries_rosters_and_inbox_items_both_ways`,
  `a_link_outlasts_either_desk_going_away_and_ends_on_both_from_either_side`,
  `a_desk_reachable_only_through_its_relay_is_linked_through_it`,
  `a_linked_desks_frames_are_at_most_a_mebibyte_and_read_no_faster_than_its_budget`;
  `session/links/tests.rs` (a linked desk's request and aside refused at the
  door, ambiguous names, and the roster carrying no field but a roster
  row's) and `session/links/tests/inbox.rs` (every test the spec names, by
  its number); the tests of `linked.rs` in
  `hotline-room`, among them `a_record_written_back_as_its_link_ends_stays_ended` and
  `a_linked_desk_may_send_a_burst_and_then_only_so_many_frames_a_second`.
- **Residual risk:** a compromised linked desk can publish any roster, at
  most 200 teammates, whose names and roster text are made plain lines first
  (`linked::plain`); this desk writes its names down at most twice a minute
  whatever it sends. A compromised linked desk can send under any of its
  published teammates' names, so its grants here collapse to whatever any of
  its teammates was allowed (ADR 0003's stated consequence); its items stay
  words in an inbox, at most 48 open here at once, five held per receiver,
  three cards up. Each of its frames is at most 1 MiB; it may send 200 at once and
  20 a second after that, and past that it is read more slowly rather than
  refused, the budget kept per link so dialing again does not refill it. A
  roster whose names have not moved reads nothing from disk. Files it names
  land only once the person here lets their item in (or an Always does),
  at most ten and 25 MB an item, checked against the hashes it named, under
  names this desk makes; with Always grants for several of its senders it
  can fill receivers' received folders as a local colleague with the same
  grants could, bounded by the same brake and caps. A desk that stalls a
  fetch holds up only that link's own task, 30 seconds a piece, and the
  item expires at its three days. Ending the link stops all of it. Ending a link from the
  dialing desk while the other cannot be reached leaves the other holding a
  link that never dials again, shown offline, until it is ended there too:
  a desk dialling back that is refused only stops dialling back.
- **Links made by invitation (0.53, task-606):** a desk with no owner seat
  names its own desk id in its claim, so one desk id is one key across this
  desk's links and the desks and relay servers this computer is paired
  with: a claim (`v2.rs` `claim_link`) or an invitation's answer
  (`link.rs` `link_with`) naming an id `desks.json` or `relays.json` holds
  under another key is refused (`linked` / "Unlink that desk first."), and
  a link is dialled at a pairing only when the pairing's key is the one the
  link record holds (`pairing_of`). Every address of an invitation link
  passes `client::dial_back_at` before it is dialled or kept: the claim's
  `endpoints` keep only what it leaves, and the invitation's own addresses
  are claimed at and dialled only as far as `client::invitation_at` leaves
  them, the same rules but for the invitation's own address, held to the
  machine rule alone (a served desk's is a host name, maybe with a path).
  The claiming desk says `reach` like any desk that made a link; the
  inviting desk dials back on the slow rule and, refused, forgets the
  addresses and keeps the link. Tests: `remote/tests/link/invited.rs`.
- **Known residual (downgrade):** a link claimed by invitation and not yet
  confirmed waits as a record marked `unconfirmed`, which only 0.53 reads.
  The record stays on disk until a 0.53 sweep deletes it (within six
  minutes of the claim while 0.53 runs). If 0.53 stops within those six
  minutes and the desk next starts as 0.52, whenever that is, 0.52 reads
  the record as a link and may admit the claiming desk's dial. It needs a
  stolen invitation first, claimed before the person's own, and it yields a
  link (`Seat::Link`: a roster and inbox items behind the first-contact
  card), never an owner seat.
- **Links made from a found desk (0.53, task-606, discovery):** a desk
  invitation the local desk's own window opens (`remote.pairing` kind desk
  from `Seat::Desk` only; never one an owner seat opens, a phone's or a
  desktop's, and never on a served desk or a relay-only server) is
  advertised on the local network for its two minutes as
  `_hotline._tcp.local.`, through `mdns-sd` (pinned 0.22.1, default
  features off, `remote/found/mdns.rs`). The advertisement says six things
  and nothing else: `v`, `kind`, the desk's name (plain, 40 characters,
  so it fits a TXT entry), its Noise key, `c` (a
  SHA-256 commitment to a 32-byte nonce `nb` made with the window) and the
  generation. Never the secret, `nb`, the desk id, the relay or public
  address. It is on only the listener's private addresses (10/8,
  172.16/12, 192.168/16, fc00::/7) and only the interfaces holding them;
  none, no advertisement. Discovery runs on one network, the interface
  holding the default route's address (`network::addresses` puts it
  first), its private addresses only: advertised on, looked on, a found
  claim's peer and a row's addresses all held to it, never a bridge to a
  teammate's computer, a VPN or a tunnel beside it; no default route,
  nothing advertised and an empty look (`found::home`).
  An IPv6-only network has no discovery (the route is found over IPv4);
  paste works.
  A VPN holding the default route takes discovery with it: a
  point-to-point tunnel has no peers and no multicast, so nothing is
  found; a VPN that carries multicast between its members is a network
  the person joined, bounded by the typed code and Done; while a
  full-tunnel VPN is up, the home LAN is not looked on.
  The advertisement ends with a goodbye when any claim takes the window,
  or it is cancelled, replaced, expires or Remote stops. Add a desk's
  Invitation page looks (`desks.discover`, `Seat::Desk` only, on a
  desktop app's own Remote; capability `deskDiscovery`): one daemon, two
  queries in its first two seconds, then only listening, for at most two
  minutes or until the page closes, a row is pressed or another look
  starts, it holds eight rows, or its library keeps more than 256 cached
  records (PTR, SRV, TXT, address, NSEC and subtype together) or cannot
  say how many (`get_metrics`, read each time it reads); no retry. An
  ended look keeps its rows. Whatever it hears is hostile: a row needs
  `v` 1, kind desk, a 32-byte key and commitment, a key not this desk's,
  a generation
  at the floor, and at least one address that passes
  `client::dial_back_at` and is private, inside a subnet of this desk's
  one network, at a port of 1024 or more (at most two, IPv4
  first); eight distinct keys at most, names through `linked::plain` at
  40. A row the window hands back (`desks.link_found`) is checked again by
  the same function. The claim carries the claiming desk's nonce `na` and
  no secret, at the row's addresses only, once per press. The inviting
  desk takes it only on a window advertised now, as a link claim, that
  arrived on its own listener from a private address on its one
  network: the peer address comes from the accepted TCP connection
  (`admission::Permit::peer`), and a claim the relay carried has none.
  A found claim refused for any of these is answered as a closed window
  is, with nothing (no nonce, and no word that a window is open), and the
  window stays open. Its answer reveals `nb` once: a window whose found
  claim was answered never
  takes another claim, even when the answer could not be sent. The six
  digits are SHA-256("hotline/found-code/1" ‖ A's key ‖ B's key ‖ `na` ‖
  `nb`), never the handshake hash, so a machine answering the claim
  itself cannot grind them, and each side's nonce was fixed before it saw
  the other's. The inviting desk's poll never carries the code: its person
  types the code the claiming desk shows (`remote.confirm` with `code`;
  wrong, the claim is deleted at the one try). The claiming desk keeps the
  record marked `found`: an accepted dial notes that the other desk took
  the code, says nothing over the channel and closes it; the link opens
  only on the person's Confirm (`desks.link_settle` yes). No, or the usual
  six-minute sweep, deletes it. Two found claims in a row that end
  unconfirmed make this desk's invitations paste only for ten minutes.
  macOS asks for Local Network access (`NSLocalNetworkUsageDescription`);
  denied, the look is empty and nothing is advertised, with no error.
  Membership is a separate decision on each desktop. Only the local
  window can opt into `joinSpace` on `remote.confirm` for a found claim
  or on `desks.link_settle`. Both decisions must be affirmative for the
  sealed link to request new Space membership. A missing field defaults
  to false, including in stored records. The existing Space IDs, keys,
  roles and signed admission rules still apply. A desktop added this way
  receives full access to member desks.
  Tests include `remote/tests/found.rs` and `wire/tests/discovery.rs`.
- **Residual risk (discovery):** someone on the same network learns,
  for those two minutes, that an invitation is open, the desk's name, its
  public key (a stable identifier), address and port. They can spoof rows
  (eight at most, crowding out the real desk; paste still works), and can
  claim an open invitation first, which spends that window (the
  ten-minute paste-only rule keeps paste usable). The code covers that the
  two screens ran one claim with each other only when the person types it
  on the inviting desk and presses Confirm on the claiming one.
  A person who approves a stranger's computer can give it desktop access
  to the Space. Check the code on the computer being added. The private
  peer rule trusts the TCP peer address: a reverse proxy or NAT hairpin on
  the LAN that makes outside traffic look private would let a claim
  through it, still bound by the typed code. Loopback is never a peer on
  this rule outside a test rig's loopback listener.
  A teammate's computer reaches other desks on the LAN through this
  Mac's NAT, so to another desk it looks like this Mac; it cannot hear
  that desk's advertisement, and the typed code still bounds it.
  The library's read loop has no budget (`handle_poller_events` reads
  until empty before it runs commands), so a sender flooding UDP 5353
  faster than it parses keeps its thread reading: the look ends for
  Hotline after a second, but the thread and its cache live until the
  flood stops. It takes someone already able to flood the Mac's network;
  a reason to own the socket or patch the crate after 0.53.
- **Version floor (0.53, task-606):** a desk on 0.53 says its generation,
  53, and makes no desk-to-desk connection with a desk that does not say 53
  or more. Refused, on 0.53: a link either way over the owner seat (asked,
  `desks.link_accept` without `generation` is answered "Update this desk
  first."; asking, a desk whose owner hello says none gets "Update that desk
  first."), a link channel either way at `/v2/link`, claiming a desktop or
  desk invitation from an older desk (refused before the invitation is
  spent), and opening an older desk from a window, whether it was paired
  before or is being paired now (`pair-over-SSH` no longer falls back to a
  phone's invitation). A link record or a paired desk under the floor is
  kept, addresses and all, shown as needing an update, dialled again only on
  the slow schedule (five minutes, or at once when this computer's owner
  seat reaches it), and comes back by itself once the desk says 53. Not
  refused: an older window or phone opening a desk on 0.53 (a grant without
  a kind keeps every command it had in 0.52 and is refused only what is new
  in 0.53: desktop and desk invitations, `remote.confirm` and
  `desks.link_with`), relay pairings and standing in on a relay. A device
  paired before 0.53 keeps link control and the outside-source card's
  answer until it is paired again. Only the desk's own seat (`hotline pair
  --link` or `--json`) makes a grant without a kind: an invitation any
  remote seat opens without one is a phone's (`Seat::invitation`), so no
  phone owner can mint itself that wider seat. An older
  desk dialling `/v2/link` gets the handshake's answer `{"generation":53}`,
  which 0.52 reads as a refused session: it keeps its link and backs off.
  `device_not_authorized` would have made it delete the link, and
  `role_not_permitted` would have shown relay words. Authenticated: the
  generation in an owner hello, in `desks.link_accept` and in a link
  channel's first frame travel inside the Noise channel, and the link
  door's answer is Noise message 2 under the key the dialler pinned, so a
  desk that answers with nothing is, authenticated, a desk under the floor.
  Not authenticated: the `generation` in a pairing link, read only to
  refuse before the invitation is spent; the desk's sealed hello says it
  again. The floor is a compatibility rule, not a defence: a desk holding a
  key can say any generation, and nothing an older desk could do is
  unlocked by saying 53. It does not close the downgrade residual above.
  Tests: `remote/tests/link/floor.rs`, `remote/tests/floor.rs`,
  `remote/tests/kinds.rs`, `wire/tests/kinds.rs`, `remote/backoff.rs`.

## Allow cross-desk communications (0.51)

Each desk's own side of each link's switch (George, 2026-12-04: "it should
block in/out if it's off. It essentially disables external comms on the desk
it's off on"). Design: `docs/design/agent-inbox.md`, Across a link, The
switch.

- **Default and old records:** on. A link record from before the switch has
  no `paused` and is on; one with `paused` from the incoming-only switch
  (0.50.x) is now off both ways. `askedAt`, `declinedAt` and `asking` are
  absent on every older record, and an older build reading a newer record
  leaves them out.
- **Spaces simplification (Q1):** per-link `paused` / `asked_at` /
  `declined_at`, `desks.take_messages`, `desks.answer_comms`, and
  `federation.ask_comms` were removed in favor of the single Space-wide
  `comms` switch (`spaces.set_comms`, stored in `SpaceSnapshot` v2 and
  projected to v1 for older phones). Legacy `desk_link` events with those
  fields still deserialize cleanly, and boot migration keeps `comms = false`
  only if every legacy Space link was paused. Within a Space, cross-desk
  messages use `asks_the_person` escalation rather than unconditional
  first-contact cards.
- **Grant source (historical note, replaced by `spaces.set_comms`):**
  previously `desks.take_messages` and `desks.answer_comms`, from the
  desk itself or an owner seat (`Seat::permits`); a companion phone and a
  linked desk are refused before anything runs. Each desk's side is set
  only on that desk: a window that sets both sides does so over the owner
  seat it already holds on the other desk, under that desk's own check. A
  linked desk can never turn this desk's side on: it can only ask, and the
  person here answers (`nothing_a_linked_desk_sends_turns_this_side_on`).
  **A linked desk can make this side go off at any time, and never on.**
  Its honest way is its person's no to this desk's own open ask (below, A
  no); a hostile desk can do as much by saying `asked` then `declined`
  whenever this desk has an ask open there, and again each time the person
  here turns this side on and asks again, and it can always stop the link
  outright with its own switch. Going off costs this desk only that link's
  traffic: what waits to go there closes, a fetch from it stops and lets go
  of what came. A desk this one has not asked cannot move this side by what
  it says (`a_desk_never_asked_cannot_turn_this_side_off_by_saying_asked_then_declined`).
- **What off guarantees, out:** every delivery this desk sends over a link
  passes `Room::deliver_over` (`session/links/comms.rs`), which returns
  `CallError::Off` without sending while either side is off. The roster it
  publishes there (`Room::federation_roster_entries`) names nobody. A
  teammate's `send` there is refused in `reaches_linked` before anything is
  kept. What the off side still sends over the channel: its roster frame
  with no teammate in it, its `features` and its side (one word); answers
  to the other desk's frames, which are refusals with a code and no content
  of this desk's; a ping; the link's end; and, from a side that is on, the
  ask. The audit, path by path:

| What would cross | Where it is sent | Off here | Off there (as it said) | Test |
| --- | --- | --- | --- | --- |
| A new item (`send`) | `session/inbox/across.rs` `forward_pass` via `deliver_over` | refused before it is kept; one waiting closes | refused before it is kept; one waiting closes as this desk hears | `session/links/tests/comms.rs` `off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed`, `an_item_waiting_to_go_closes_when_either_side_turns_off_and_never_goes_after`, `their_side_off_refuses_a_send_in_words_that_say_whose_switch_it_is` |
| An answer or the result of work, as an item | `session/inbox/across.rs` `forward_pass` via `deliver_over` | kept, then closed unsent; what it answers owes `closed` | the same | `session/links/tests/inbox.rs` `a_result_of_linked_work_refused_at_the_asking_desk_closes_the_work_there` |
| A receipt | `session/inbox/across.rs` `send_receipts` via `deliver_over` | kept owed; sent once both are on | kept owed; one refused as off stays owed | `session/links/tests/comms.rs` `off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed` |
| The result of a request from before the inbox | `session/links.rs` `return_linked` via `deliver_over` | waits, saved, as for a link down | the same | `session/links/tests/comms.rs` `a_result_owed_waits_while_off_as_for_a_link_down` |
| A piece of a file (asking for one) | `session/inbox/fetch.rs` `fetch_one` via `deliver_over` | stopped, what came let go of | paused, what came kept | `session/links/tests/files.rs` `pausing_or_unlinking_mid_fetch_lets_go_of_what_was_fetched`, `the_serving_side_turned_off_mid_fetch_pauses_it_and_on_again_it_goes_on` |
| A piece of a file (serving one) | `session/inbox/fetch.rs` `serve_chunk`, behind `federation_deliver` | refused, `COMMS_OFF` | not asked | `session/links/tests/comms.rs` `off_refuses_every_delivery_and_reads_no_teammate_from_the_roster` |
| The roster of its teammates | `remote/link.rs` `session` via `federation_roster_entries` | names nobody | names nobody | `session/links/tests/comms.rs` `off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed`, `their_side_off_refuses_a_send_in_words_that_say_whose_switch_it_is` |
| Every kind at the one door out | `session/links/comms.rs` `deliver_over` | `CallError::Off` for item, receipt, fetch, result | the same | `session/links/tests/comms.rs` `the_one_door_out_sends_no_kind_of_delivery_while_either_side_is_off` |
| Re-sends after a reconnect, a pass, the clock | `session/inbox/across.rs` `forward_pass`, `session/inbox/clock.rs` | nothing but the empty roster | nothing but the empty roster | `session/links/tests/comms.rs` `off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed`, `same_space_skips_first_contact_card_unless_escalating` |

- **What off guarantees, in:** `Room::federation_deliver` refuses every
  delivery from that desk with `linked::COMMS_OFF` while this side is off,
  and an item meets its `paused` code at the item's door (which an older
  desk reads). A roster from that desk is read for its `features` (cut to
  the words this desk knows) and its side alone: no teammate of it is kept,
  no name written down, and `list_teammates` lists the names it last had,
  `off`, offered to nobody
  (`off_refuses_every_delivery_and_reads_no_teammate_from_the_roster`). An
  item is answered `paused` before anything here is looked at, under the
  door's lock: a receiver that is gone and an item that desk sent before
  read the same, so an off side says nothing of which teammate ids exist
  here or where an earlier item stands
  (`off_answers_paused_before_looking_at_the_receiver_or_an_item_sent_before`).
  The cost: an item whose first answer was lost and that is sent again while
  this side is off is refused there, so the sending desk closes its copy
  while this desk may hold it; only an older desk, or one that has not yet
  heard this side go off, sends one.
- **The deliberate hole, and its bounds:** a side that is off still takes
  `federation.ask_comms`, or no desk could ever ask for the switch to be
  turned on, and George's "the other desk shows a card to allow" could not
  be built. It is bounded so it carries nothing and costs nothing:
  - it is a command of the link seat only, from the desk the channel's
    Noise key proved, under an existing link record; a stranger is refused
    (`a_side_that_is_off_takes_only_the_empty_ask_through_the_real_handler`);
  - its `params` must be absent or exactly `{}`: a note, a name, a file or
    any other field refuses the frame, and the card names the asking desk
    only as this desk already names it (the person's name for it, else its
    own name from the link record), never anything the frame says;
  - it raises at most one card per link at a time: an ask while one is open
    writes nothing and answers `asked`; after Deny, asks are answered
    `declined` for a day with no card and no write; an ask from a desk whose
    own last roster did not say `on` raises none; an ask while this side is
    on answers `on` and changes nothing
    (`one_open_ask_per_link_a_no_holds_for_a_day_and_only_an_on_side_may_ask`);
  - the card is the desk's own notice: `askedAt` on the link's record in the
    room stream, which the window and an owner seat read. No teammate's tape
    holds it, no turn starts, no model reads it, and it is answered only by
    `desks.answer_comms` from the desk or an owner seat
    (`only_the_desk_and_an_owner_set_a_side_or_answer_an_ask_through_the_real_handlers`);
  - it rides the link's frame budget like every frame (200 at once, 20 a
    second), and costs the asked desk one read of the room stream each.
- **Threat cases (for Shield).** A hostile linked desk, with its own key and
  an existing link, and this desk's side off:
  - *can* make this desk's person see one card, "<name> wants cross-desk
    communications", once; again only after Deny plus a day, or after the
    person here turned the side on and off again themselves;
  - *cannot* put words, a link, a file or a teammate's name on that card;
    cannot raise a second card while one is open, or any card while this
    side is on; cannot answer or pre-answer the card (no federation command
    does), nor set this desk's side; cannot wake a teammate or reach a
    model through it; cannot get anything delivered, a receipt read, a piece
    served, or its roster's teammates read while the side is off; cannot
    learn more than this desk's side (one of four words), which this desk
    tells it so it stops sending;
  - *can* make this side go off at any time while an ask of this desk's is
    open there (`asked`, then `declined`), never on; it gains nothing by it
    that its own switch does not already give it;
  - *can* lie about its own side: saying `on` when it is not only lets it
    ask (bounded above) and makes this desk send it what it would send a
    desk whose side is on, which its own door then decides on, exactly as
    before the switch; saying `off` only stops this desk sending to it.
  - A companion phone cannot set a side or answer an ask on any desk; an
    owner seat can, on the desk it is seated on, which is the person's own
    authority there.
- **A no:** when the asked desk's side moves to `declined` while this
  desk's ask is open there (`ask_open`: that desk answered the ask `asked`,
  and has said no other side since), the asking desk turns its own side
  back off (`declined_there`), so neither switch claims a link that carries
  nothing. That is the one way a linked desk's word moves this side, and
  only off. The person can always turn it on again: while that desk says
  `declined` (its day) it is on and not live, and the ask waits, kept and
  unsent; a `declined` already standing, heard before that desk went away
  or after this desk restarted, never turns it off again
  (`a_no_turns_the_asking_side_off_and_the_person_may_turn_it_on_again_asking_nothing`,
  `a_standing_no_holds_the_ask_until_its_day_ends_and_then_it_goes_by_itself`).
  When the day is over that desk's side reads `off`, and the waiting ask
  goes by itself, once.
  Turning a side on by hand while an ask is open is the card's Allow and
  asks nothing back (`turning_on_by_hand_while_asked_is_allow_and_asks_nothing_back`).
- **Phones:** no phone shows the ask or a switch for it, and an ask sends
  no push (`push::Push::notify` is called only for teammates' cards, never
  from `session/links/comms.rs`). The wire still lets an owner seat set a
  side or answer: the desk cannot tell an owner phone from a desktop window
  holding an owner seat (both pair with the same invitation, claim with
  only a secret and a name, and connect to `/v2` with an empty binding), so
  the gate is the desk and an owner seat, and a companion phone is refused.
- **In flight:** turning a side off closes what this desk had not yet
  heard arrive there, saying why without claiming it never arrived (one
  whose delivery was in flight may have; its late answer moves nothing), so nothing goes unexpectedly when it is on
  again; an answer or result so closed leaves what it answers owing
  `closed`. What already crossed stays: held items keep their place and
  their cards come down until on again (`a_held_item_is_kept_through_off_and_its_card_comes_back_on`);
  receipts owed either way wait and go once both are on; a fetch here stops
  and lets go, one from a desk turned off pauses and keeps what came. Every
  clock still runs.
- **Held wins:** a desk held after a restore says no side, answers an item
  `later` and an ask "not now" with no card, refuses the rest as held, and
  publishes nobody, whatever its switch says; let go, the switch applies
  (`held_after_a_restore_wins_over_the_switch_and_the_switch_applies_once_let_go`).
- **Older desks (0.50.x):** a desk that does not say `comms` says no side,
  which shuts nothing by its silence, and is never asked. This desk's side
  off still sends it nothing and refuses what it sends: its items meet the
  `paused` code it reads; a receipt it sends is refused and counted told
  there, and the copy here closes at its backstop. It cannot read
  `federation.ask_comms` (a parse failure, refused before anything runs) and
  leaves `comms` out of a roster it reads
  (`hotline-contract` `an_older_desk_reads_a_roster_with_a_side_and_refuses_the_ask`;
  `an_older_desk_is_never_asked_and_off_still_holds_on_this_side`). Its own
  switch turns only items in away, at its own door.
- **Enforcement points:** `session/links/comms.rs` (`shut_by`,
  `deliver_over`, `federation_ask_comms`, `answer_comms`, `ask_if_owed`);
  `session/links.rs` (`federation_roster_entries`, `federation_roster`,
  `federation_deliver`, `linked_teammates`); `session/inbox/across.rs`
  (`reaches_linked`, `forward_pass`, `send_receipts`, `close_unsent`,
  `take_messages`); `session/inbox/fetch.rs` `fetch_one`; `wire/socket.rs`
  `federation` (the empty ask); `wire/seat.rs` (`Seat::permits`).
- **Revocation:** the switch is itself the revocation: off takes effect on
  the next frame either way, and on again restores what was kept. Unlink
  ends the link and every ask with it.
- **Tests:** `session/links/tests/comms.rs`, `remote/tests/link.rs`
  `the_switch_crosses_the_real_channel_roster_before_ask` (the real sealed
  channel and its loop), `wire/tests/linked.rs`
  (`only_the_desk_and_an_owner_set_a_side_or_answer_an_ask_through_the_real_handlers`,
  `a_side_that_is_off_takes_only_the_empty_ask_through_the_real_handler`),
  `session/links/tests/files.rs`
  `the_serving_side_turned_off_mid_fetch_pauses_it_and_on_again_it_goes_on`,
  `hotline-contract` `an_older_desk_reads_a_roster_with_a_side_and_refuses_the_ask`,
  and the window's `ui/tests/link-comms.test.tsx` (among them off as owner of both turning this side off first, and two links sharing a first label named apart on the card).
- **Residual risk:** one card per link per day after a no is still a card a
  hostile linked desk can raise, and its name is whatever the link record
  holds (the person can rename it). A receipt an older desk sends while
  this side is off is lost there, so the copy here waits for its backstop.
  The ask's state on the asking desk (`asking`) is kept on its record, so a
  desk that restarts asks again once; the asked desk coalesces it. An
  owner phone could set a side or answer the ask over the wire, though no
  phone app offers it: refusing a phone needs a device kind the desk
  records at pairing from the person's own choice, not a client's word
  (see Phones above).

## Files between teammates (epic-28, task-325)

What an inbox item may carry (`docs/design/thread-awareness.md` §3). Across a
link, see [Files across a link](#files-across-a-link-051).

- **Default and old records:** nothing is sent to an inbox folder unless a
  teammate names the file. A `ThreadId` without `desk` is a thread of this
  desk's, as every one written before.
- **Grant source:** the item's grant, and nothing new to approve. A file goes
  only where the item carrying it goes: at once to a colleague the sender may
  already reach, else held until the person's first-contact card lets the
  item in.
- **What may be sent:** only what the sender's own read tools reach, by the
  check `send_file` makes (`session/files.rs` `from_workspace`,
  `Workspace::open_to_send`): its working directory and the folders granted
  it, or anywhere under whole-machine reach; from a job's thread, only what
  the job's narrowed view reaches (`Room::reaching_from`, the job's
  `without` applied by `agent::clone_of`; a job whose record cannot be read
  is left every ability out), for `send` and `send_file` alike, and a job
  made without the computer sends nothing from it. Anything else is refused with
  the tool's reason. At most 10 files of plain names, coming to at most 25 MB
  together (`files_between::FILES_MAX`), each refused over its cap with why,
  before anything is held or kept.
- **Where it lands:** outside the recipient's working directory, in its
  received folder on the desk under its sender's own folder,
  `received/<recipient id>/<sender id>/`, through `Workspace::receive_file`
  on a handle opened on the received folder: confined to it whatever the
  recipient's reach, through no symbolic link out, under a plain name (each
  id is made one too), never over a file there, under the recipient's live
  lease. The recipient reads it there ([Received files](#received-files-task-467)).
  A held item's files wait on the desk, `files-between/inbox-<item id>/`,
  until the card is answered, and are let go of once copied, or dropped with
  the item on a no.
- **Enforcement points:** `session/files_between.rs` (`take_files`,
  `deliver_files`, `deliver_into`, `hold`, `held`); `session/inbox.rs`
  `Room::send_items` and `Room::consent_decided`.
- **Tests:** the regression matrix row for files and links.
- **Residual risk:** a file is whatever the sender could read, and the
  recipient may read it with every permission it has, as it would a file the
  sender pasted into a message; the person sees the item that names it, not
  the bytes.

## Files across a link (0.51)

What an inbox item for a teammate on a linked desk may carry, and how its
files cross (`docs/design/agent-inbox.md`, Across a link, Files across a
link). Spec: `cross-desk-inbox-0.51.md` §2, Files; George made files the goal
of 0.51.

- **Default and old records:** nothing crosses unless a teammate names a
  file in `send`. A desk that predates this refuses an item naming files
  whole (its `LinkedItem` has no `files`), and the sender hears that desk
  refused it. No released desk spoke `inbox` without files, so there is no
  feature word of its own.
- **Grant source:** the item's, as on one desk, decided on the receiving
  desk: its person's card or Always lets the item in, and only then are its
  files fetched. An item with files never rides a question's grant. Nothing
  the sending desk says lets an item in or starts a fetch.
- **What may be sent:** as on one desk (the sender's own read tools, at
  most 10 files coming to at most 25 MB), kept on the sending desk in
  `files-between/inbox-<item id>/` beside its sent item; the item names
  each by name, size and SHA-256 and carries none of its bytes.
- **What the receiving desk takes:** at the door, at most 10 files coming to
  at most 25 MB, each hash 64 lowercase hex digits, else the item is
  refused whole (`invalid`). Each name is made plain here
  (`inbox/fetch.rs` `landing_name`: one plain line, no `/`, `\`, `:` or
  other character a filesystem reads as more than a name, no leading dot, a
  Windows device name prefixed, at most 200 bytes, `file-<n>` if nothing is
  left); the sender's name is never a path. Held for its card, nothing is
  fetched or kept. Let in, the item stays held and unseen (`fetching`) and
  this desk asks the sending desk for each file a piece at a time
  (`federation.deliver` `fetch`, no new command), at most 512 KiB a piece
  so a piece's answer fits in the link's 1 MiB frame. A piece must be
  exactly as long as asked; this desk counts what it wrote itself and never
  lets a file pass its stated size or the files pass 25 MB; pieces are
  written under the item's key and their place in it, checked under
  `fetch_files` against the item still being let in, the link still there
  and its messages on. Whole, each file must have the stated size and hash.
  Then, as on one desk, each is received through `Workspace::receive_file`
  into `received/<receiver>/<personaId>@<deskId>/`, never over a file, under
  the receiver's live lease, and only then is the item in its inbox. Any
  piece of the wrong length, a refusal, a wrong size or hash, or a file it
  cannot keep closes the item as dropped with why in this desk's words, and
  removes every piece and every file already received for it.
- **What the sending desk gives:** a piece only to the desk the item was
  sent to (the desk the channel proved), only for an item open there and
  not yet `in`, only inside a file the item named, at most 512 KiB; it
  reads and changes nothing, so a replayed or repeated ask is answered the
  same and gains nothing. Its files go once the other desk says `in`, or its
  copy closes for any reason, and at the start's sweep after either.
- **Enforcement points:** `session/inbox/fetch.rs` (`declared`,
  `landing_name`, `serve_chunk`, `fetch_pass`, `fetch_one`, `land_fetched`,
  `fetch_failed`, `stop_fetches`); `session/inbox/across.rs`
  `receive_linked_item` and `take_messages`; `session/links/comms.rs`
  `deliver_over`; `session/inbox/held.rs`
  `consent_decided`; `session/inbox.rs` `change_item` (letting files go) and
  `recover_inbox`.
- **Revocation:** "Allow cross-desk communications" off on the receiving desk stops a fetch and lets go of what was
  fetched (the item stays let in, and starts over when on again; a piece is
  written only onto what its fetch counted); off on the sending desk serves
  no piece (`linked::COMMS_OFF`), which pauses the fetch, keeping what came,
  until it is on again
  (`the_serving_side_turned_off_mid_fetch_pauses_it_and_on_again_it_goes_on`); the person's Stop of the pair
  drops it, and at the pair's brake nothing more is asked; Revoke of the
  Always that let it in (or the receiver moving footing,
  `a_receiver_that_moves_footing_mid_fetch_sends_the_item_back_to_the_card`)
  sends it back to held for the card, what was fetched let go of; deleting the receiver
  closes it and every open item linked desks sent that teammate, and tells
  them; unlinking closes the item and lets go of what was fetched; the
  receiving desk's three days close it; the sending desk's copy closing
  frees its files. An answer with files answers its question only once it
  lands; one that never lands closes the question with Hotline's notice to
  the asker. The card and the held row say how many files an item carries
  and what they come to. Names from a linked desk keep no direction
  override, zero-width character or character that draws nothing (the
  Hangul fillers, the blank braille cell: `fence::unseen` in
  `linked::plain`, `a_landing_name_keeps_no_character_that_draws_nothing`).
  A teammate's card names who asks whom from this desk's records
  (`teammateAsk`), never from the item's words. One card stands for a
  direction and its answer is every request waiting on it, so the card is
  written again whenever one joins or leaves, with how many and their
  titles (`a_second_ask_joining_a_card_is_written_onto_it_so_allow_covers_no_ask_it_did_not_name`);
  each title is one plain line cut to 120 characters, with no variation
  selector (`peers::ask_title`,
  `an_asks_title_keeps_no_variation_selector_or_format_control_and_reads_as_the_window_reads_it`),
  and the window draws the titles as the asker's words ("Fig wrote"), as
  text alone, no stronger than Hotline's own lines. The window answers the
  card from the Needs you line of any conversation, on the card's own desk
  and thread, through the same `thread.answer` and the same checks, keyed
  by its desk and request id, and holds the keys a moment whenever the card
  under them changes without the person moving to it (task-577). The
  person's name for a linked desk (`desks.rename`, the desk and owner seats
  only: `only_the_desk_and_an_owner_may_rename_a_linked_desk`) is plain
  text, and is refused when another link or this desk goes by it
  (`a_rename_another_desk_or_this_one_goes_by_or_with_on_in_it_is_refused`);
  two links whose short names clash are both shown whole
  (`two_links_whose_short_names_clash_are_both_shown_whole`). Residual: a
  press already on its way when an ask joins is still taken for every
  request waiting when it lands, the one that joined included; the window
  holds its keys only once it has heard of the join.
- **Tests:** `session/links/tests/files.rs`
  `files_sent_to_a_linked_teammate_land_in_its_received_folder_once_let_in`,
  `no_byte_of_a_file_is_fetched_before_its_item_is_let_in`,
  `a_held_item_declined_or_expired_never_fetches_and_the_sender_lets_its_files_go`,
  `an_item_naming_more_files_or_bytes_than_the_caps_is_refused_whole`,
  `a_piece_longer_or_shorter_than_asked_ends_the_fetch_and_removes_what_came`,
  `a_file_of_the_wrong_hash_or_size_is_refused_and_what_was_fetched_is_removed`,
  `a_fetch_goes_on_from_where_it_was_after_the_receiving_desk_restarts`,
  `pausing_or_unlinking_mid_fetch_lets_go_of_what_was_fetched`,
  `a_file_name_from_the_sender_never_becomes_a_path`,
  `a_piece_is_given_only_to_the_desk_the_item_went_to_while_it_is_open`,
  `an_answer_with_files_meets_the_card_and_is_fetched_once_let_in`,
  `the_persons_stop_of_the_pair_mid_fetch_drops_the_item_and_lands_nothing`,
  `a_fetch_asks_nothing_while_the_pair_is_paused_at_its_brake_and_goes_on_after`,
  `a_revoked_always_mid_fetch_sends_the_item_it_let_in_back_to_the_card`,
  `a_receiver_that_moves_footing_mid_fetch_sends_the_item_back_to_the_card`,
  `a_receiver_deleted_mid_fetch_drops_the_item_lets_its_pieces_go_and_tells_the_sender`,
  `deleting_a_teammate_closes_what_linked_desks_sent_it_and_tells_them`,
  `a_landing_name_keeps_no_bidi_or_invisible_character`,
  `a_declined_answer_with_files_closes_the_question_then_and_tells_the_asker`,
  `off_and_on_inside_one_piece_starts_the_fetch_over_and_lands_the_item`,
  `the_card_says_how_many_files_an_item_carries_and_what_they_come_to`,
  `a_fetching_item_that_expires_says_it_expired_before_its_files_had_all_arrived`,
  `shield_s4_a_later_file_that_cannot_land_takes_the_earlier_ones_back`;
  `session/inbox/tests/held.rs`
  `a_held_answer_with_files_answers_the_question_only_once_it_lands`;
  `remote/tests/link.rs`
  `an_items_files_cross_a_real_link_a_piece_at_a_time_inside_its_frames`
  (1.2 MB over the real sealed channel and its 1 MiB frames);
  `hotline-contract/src/tests.rs`
  `an_items_files_cross_as_names_sizes_and_hashes_and_a_piece_as_its_allow_list`.
- **Residual risk:** a compromised linked desk decides what bytes its files
  are, as a colleague here decides what it sends; the hash binds the bytes
  to what the item named, not to anything true. The sending desk serves a
  piece of an item the other desk still holds for its card if that desk
  asks: that desk is the one it was sent to, and its own rule is what keeps
  the bytes out until the person lets the item in. The relay sees a link
  moving larger frames while files cross, and how many, and nothing of what
  they hold. Run over two desks' real listeners and sealed channel in one
  process; not run between two machines.

## Received files (task-467)

Where a teammate reads what colleagues and inbound sources sent it
(decision-47): a folder Hotline keeps for it on the desk, outside its working
directory, granted to it as one more read-only extra folder.

- **Default and old records:** every teammate has one, `received/<its
  id>/` in the data directory, made when a session of its first needs it.
  Nothing is migrated: files an older build copied into a working directory
  under `inbox/<sender id>/` stay there, named by the items that carried them,
  and nothing is moved or deleted.
- **Grant source:** Hotline's own, implied by the inbox and its files'
  rules, never a field on the record and never shown among the folders the
  person granted. No folder the person grants can be inside the data
  directory, so this one is never theirs. It widens nothing a colleague
  could not already hand over: a file arrives only where its item could.
- **Enforcement points:** `session/files_between.rs` `received_grant` and
  `Room::with_received` add it, read-only, to the teammate as its sessions
  are started (`start.rs`, `sides.rs`, `job_thread.rs`, `runner.rs`) and as
  `send` and `send_file` read for it (`Room::reaching_from`); from there the
  existing folder boundary holds it: `tools::Workspace`'s own cap-std handle
  for Hotline Agent's file tools, refusing a write or an edit; the confined
  shell's Seatbelt `subpath` without `file-write*` and bubblewrap
  `--ro-bind`, so nothing in it is written, deleted or moved; and the ACP
  callback workspace. Another teammate's received folder is in none of
  those lists, so under workspace reach it is as hidden as any path outside
  the wall. A job or run made `without` folders is narrowed after the grant
  is added (`agent::clone_of`) and has none of it. A computer is made with
  the person's folders alone, and the preamble lists them alone
  (`Room::without_received`): a computer is the teammate's across its
  threads and is made again whenever its folders differ, so a folder some
  threads lack would remake it between them.
- **Revocation:** every handle that holds the folder carries the session's
  lease, as every folder's does; the grant itself never changes.
- **What Hotline does not enforce:** whole-machine reach reads and changes
  the folder as anything else. A harness that takes `additionalDirectories`
  is handed it; ACP cannot say it is read-only, so a harness's own tools
  change it as their own policy allows, and only Hotline's callbacks refuse.
  A teammate's computer does not see it: one that wants a file there copies
  it into the workspace.
- **Tests:** the regression matrix row for received files.
- **Residual risk:** see Accepted risks. Nothing cleans up or caps what a
  received folder holds over time; each item's own limits (10 files, 25 MB)
  are the only ones.

## Add a teammate from the phone (BRO-127)

- **Default and old records:** a persona `mobile.persona_create` writes carries
  no `reach` (workspace), `cwd` under this desk's own workspaces directory, no
  `computer`, and `backgroundWork: false` — the same defaults `persona.create`
  writes for a draft that names none of them, because the phone's params
  cannot name them at all. There is no legacy record: this is a new command,
  not a new field.
- **Grant source:** the phone seat's allowlist in `Seat::permits`
  (`wire/seat.rs`) now names `Command::MobilePersonaCreate` and
  `Command::BackendsList`. `mobile.persona_create` is confined in core —
  `wire/commands.rs`'s `mobile_persona_create` builds a `PersonaDraft` that
  never sets `reach`, `cwd` or `computer` — rather than by the phone's form
  leaving fields out, per BRO-117 §7. `backends.list` is unchanged and
  read-only; it was already desk-only by omission, and is now on the
  allowlist too.
- **Enforcement:** `mobile_persona_create` parses `requestId` as a uuid before
  anything else, refusing an unparseable one; looks it up in `room::roster`
  and returns the living persona unchanged when it already exists, so a retry
  never appends twice; refuses a blank name; and resolves `backendId` (or the
  room's default) against `room.backends().await`, refusing an id absent from
  that list or carrying `unavailable`. The write itself is the same
  `build_persona` helper `persona.create` calls, given the phone's id instead
  of a fresh one.
- **Tests:** `wire/tests/seats.rs` `the_phone_seat_creates_a_teammate_narrowly_but_not_with_persona_create`
  proves the allowlist; `mobile_persona_create_builds_a_confined_draft_the_phone_could_not_express`
  proves the written persona has no reach, no computer, no background work and
  the default workspace even when the params carry `reach`, `cwd` and
  `computer`; `a_repeated_request_id_does_not_duplicate_the_teammate` and
  `mobile_persona_create_refuses_a_bad_uuid_a_blank_name_and_a_backend_that_is_not_ready`
  prove idempotency and the four refusals. `remote/tests/phone.rs`
  `a_phone_creates_a_confined_teammate_but_not_through_persona_create` proves
  the same through a real paired phone over TLS, that `backends.list` carries
  only `id`, `name`, `description` and `unavailable`, and that `persona.create`
  still answers `forbidden` for that seat.
- **Residual risk:** any paired phone can create a teammate today, the same
  posture retained by the companion seat. A created teammate's workspace is a fresh empty
  directory the desk made, so this adds no reach beyond what an operator
  clicking "New teammate" already grants; it only lets the phone ask for it.

## Try a failed turn again, from the desk or a phone

- **Default and old records:** nothing new is stored. `session.retry`
  queues the line already on the tape as a retry and writes no new message.
- **Grant source:** the local desk and owners, as every command; the phone
  seat's allowlist in `Seat::permits` (`wire/seat.rs`) names
  `Command::SessionRetry`, so a companion may retry too, and the hello lists
  `turnRetry`. It can only resend a line the tape already holds, which any
  paired phone could have sent.
- **Enforcement:** `Room::retry` refuses unless the tape's last turn failed
  and no message came after it, so an old failure cannot be replayed, and it
  holds the same work lease and chapter as a prompt. The driver runs the turn
  with the reach the teammate has now, not the reach it had when it failed.
- **Tests:** `session/tests/cards.rs`
  `a_failed_turn_is_retried_on_the_same_line_without_writing_it_again`,
  `driver/rig/tests.rs`
  `a_failed_turn_keeps_the_users_line_so_a_retry_still_has_the_question`, and
  `wire/tests/seats.rs` `the_phone_seat_may_try_a_failed_turn_again`.
- **Residual risk:** a failed turn may already have run tools before it
  failed; a retry can run them again. The card says what failed and the
  person chooses to retry.

## Edit or remove a teammate from the phone (BRO-117)

- **Default and old records:** nothing new is stored. `mobile.persona_update`
  writes the same persona record `persona.update` does, with only `name` and
  `goal` changed; `persona.delete` writes the same tombstone.
- **Grant source:** the phone seat's allowlist in `Seat::permits`
  (`wire/seat.rs`) now names `Command::MobilePersonaUpdate` and
  `Command::PersonaDelete`, and the hello lists `personaEdit`.
  `mobile.persona_update` is confined by its shape: the command has fields
  for a name and a goal and nowhere to carry anything else, and
  `wire/commands.rs`'s `mobile_persona_patch` builds the patch from those two
  alone. `persona.update` is available to owners and the local desk, never companions.
- **Enforcement:** the patch goes through the same `apply_persona_update`
  path as `persona.update`, under the policy gate; a changed goal restarts a
  live session exactly as it does from the desk. A blank name and an edit
  naming neither field are refused before anything is written.
- **Tests:** `wire/tests/seats.rs` `the_phone_seat_renames_and_deletes_a_teammate_but_never_patches_one`
  proves the allowlist; `mobile_persona_update_changes_only_the_name_and_goal`
  proves reach, path, computer and background work are untouched even when
  the params carry them, and the refusals. `remote/tests/phone.rs`
  `a_phone_renames_and_deletes_a_teammate_but_not_through_persona_update`
  proves the same over a real paired phone, including the delete.
- **Residual risk:** any paired phone, including a companion, can remove a teammate. Removal takes no reach and grants nothing,
  and the tape is kept, but it is destructive; the phone asks the person to
  confirm first.

### Harness sign-in is a private operator operation (BRO-132)

- **Default and grant source:** choosing an ACP harness already trusts that
  external program with its host permissions. Sign-in adds no agent tool or
  standing grant. An authenticated owner or local desk seat may invoke
  `agent.auth.*`; companions remain excluded.
  Poll, input, and cancel also require the exact desktop socket that started
  the attempt; knowing its id does not let another desktop read or drive it.
- **Enforcement:** the driver resolves a method id against the current
  initialized harness, not the failure card's saved descriptor. Terminal
  authentication is offered on Linux and macOS only and uses the captured
  executable with its configured arguments
  plus the advertised suffix and environment; no client-supplied executable,
  arguments, environment or shell string is accepted. Agent authentication
  calls ACP `authenticate`. Login does not advertise ACP terminal tool access.
- **Private data:** the card records only harness/method labels and ids.
  Terminal input and bounded, drained output use dedicated commands, not a
  draft, transcript event, subscription, model prompt, or provider vault.
  Authentication errors use fixed messages instead of raw harness responses.
  The harness owns its credential storage; Hotline does not extract or relay
  Claude session tokens. The terminal only follows HTTP(S) links after a click.
- **Lifetime:** one attempt per teammate. Its session lease, explicit cancel,
  owning desktop disconnect, and five-minute timeout end the attempt. A
  successful sign-in opens a fresh session but never resends the failed turn;
  the person may review its message in an empty composer and choose to send.
- **Tests:** `driver::acp::auth::tests` exercises signed-out startup, safe
  descriptors, success without replay, sanitized failures, cancellation,
  disconnect, revocation, and cancellable replacement initialization.
  `driver::auth::tests` exercises bounded output and real PTY success/failure
  and cleanup, including descendants that keep a slave open in another group.
  `wire::tests::auth_wire_allows_only_desktop_and_disconnect_revokes_its_owner`
  proves companion refusal, socket ownership, no tape writes, and disconnect.
  UI tests cover failure-card parsing and explicit retry selection; browser
  fixtures additionally exercise terminal lifecycle and private input.
- **Residual risk:** a trusted external harness can print sensitive material,
  open its own browser, write its own logs, spawn processes, and retain its
  own credentials. This is not a sandbox around the harness. The authenticated
  desktop and local process memory are trusted; clearing transient buffers is
  not a cryptographic memory-erasure guarantee. Terminal sign-in can leave an
  account authorized even if a later session restart fails. The phone flow is
  deferred because Claude's remote method is a TUI, not a structured device-code
  interface; no unsupported terminal parser or alternate token path is used.


### Signing an agent in from the switcher

A **Sign in** on an agent's row, in the switcher or on Settings › Agents,
signs that agent in without moving any teammate onto it
(`driver/acp/signin.rs`, `backend.auth.*`). On a desk on another computer its
page opens in the browser of the computer or phone the person is at.

- **Default:** nothing is signed in until the person presses Sign in on an
  agent that is signed out. It can fill an empty login, never replace one.
- **Seat:** the desk's own seat, a paired desktop's (`Seat::DesktopOwner`)
  and the owner's phone's (`Seat::PhoneOwner`), by the pairing the person
  approved at this desk or, for a phone in the Space, by the Space's member
  list. A companion, and an owner grant that does not say what it is, is
  refused ("Sign in at the desk."). Poll, input, return and cancel also need
  the socket that started it, or, for a phone, that phone's pairing
  (`Remote::signing_in`, by device id): opening the page puts the app away and
  closes its socket. A paired desktop and an owner's phone already make
  whole-machine teammates on that desk and give them shells, so typing into
  the login's terminal reaches nothing new.
- **Process:** the agent's captured registry launch, in its empty look folder
  (`cache/acp-look/<id>`), in a process group of its own registered for the
  desk's exit. A terminal login's PTY is its own session and process group,
  registered the same way (`driver/auth.rs`). Its environment is the desk's
  own, which every child of the desk inherits, plus that launch's variables:
  no teammate's granted variables, keys, MCP servers or workspace. The wire
  carries only the agent's id, the size of the terminal a terminal login is
  shown in (two numbers, clamped to 40–120 columns and 10–50 rows) and the
  return below; no command, argument, environment or path is accepted from it.
- **Which agents:** only one this desk has already run and found wanting
  sign-in (the "sign in first" mark in `cache/acp-models.json`), which is the
  only row that shows the key, and that is a plain id of an installed agent.
  Sign-in is never the first thing to run an agent: a catalogue agent's first
  run (`npx` or `uvx` of the package the catalogue names) comes from a look
  or a teammate's start, as before. An agent wants sign-in when it refuses a
  session, or when it opens one and answers ACP's `auth/status` that it is
  signed out, as Claude Code does.
- **Method:** of the methods the agent lists that Hotline runs, by kind, the
  agent's order within each (`signin::chosen`): its own sign-in (ACP
  `authenticate` for an Agent method, in the browser) first, the existing PTY
  login for a Terminal method (after the ACP process is ended) next, and an
  Agent method that only takes an API key last, only when the variable it
  names is set. Only whether it is set is read, never its value; the row
  takes no key. A session
  in the look folder confirms it.
- **By a code, away from the desk:** an agent with a login by code is asked
  for that first (`signin::BY_CODE`, codex-acp's), by offering it ACP's URL
  elicitation, which nothing else here offers. The page and the code it asks
  to have shown go to the asking window with its next poll, once; only an
  https page with a code is shown, and every other request is cancelled.
  Nothing listens and nothing comes back. A code approves whoever asked for
  it, so the window and the phone show one only for the agent's own page
  (`CODE_PAGES` in `ui/src/agents.ts`, and in the phone's
  `src/agent-sign-in.ts`). For any other page, an account with no codes, or a
  person who chooses the other way, the login goes by the browser as below; a
  code shown and then turned down ends the sign-in.
- **By a terminal, away from the desk:** an agent's terminal login goes
  before its own sign-in, which may need this computer's screen
  (`signin::chosen`). It is the private terminal of a sign-in at the desk,
  its text and what is typed carried on the asking client's socket alone.
- **The page, away from the desk** (`signin/browser.rs`): the login is started
  with a browser of Hotline's, first on `PATH` as `xdg-open` and `open` and
  named by `BROWSER`, which opens nothing and writes the address in a folder
  only the desk's account reads, gone with the sign-in. The first https
  address goes to the asking window with its next poll, once; anything else it
  is asked to open is passed over. The window opens https alone. Whether the person is
  away is the desk's own reading of the seat, never the window's word.
- **The return:** the address names where the login listens on its own
  loopback. The app listens at the same port on the person's computer for one
  return (`signin_return.rs`), on `127.0.0.1`, and on `[::1]` too when the
  address says `localhost`: both or neither. It does so only for the logins it
  knows, each by its provider's site, host, port and path
  (`LoopbackReturn::asked_by_agent`: Codex and Claude Code). The desk writes
  the address, so without that list a compromised desk could have the person
  approve another program's sign-in and be sent what it returned. An iPhone
  does the same with the same list (`caughtReturn` in `src/agent-sign-in.ts`,
  `modules/hotline-signin`), while the page is open over the app: on the
  phone's own loopback alone, on a port it shares with no other app, for one
  `GET` with that host, path and `state` and no `Origin` (`returnQuery`).
  Any other
  agent's return, one whose port is in use, or one on Android, is pasted by
  the person. The
  desk takes a return only for the running attempt, only at the host, port and
  path that login asked for and with its `state`, once, and rebuilds it with
  `code`, `state`, `iss` and `error` alone.
- **Stored:** nothing new. The confirmed offer and the "sign in first"
  mark go in `cache/acp-models.json`, which a look already writes. The agent
  keeps its own login where it always does; Hotline does not read it. The
  code crosses the sealed wire once, is held only in memory, and is useless
  without the verifier, which stays in the agent.
- **Network:** at the desk, no new listener and no new outbound call from
  Hotline. Away from it, the app's one-return listener on the loopback of the
  person's computer or iPhone, and one `GET` from the desk to its own loopback, at the port the
  login named, through no proxy and following no redirect.
- **Lifetime:** one attempt per agent; one asked for at the desk ends one
  asked for elsewhere, and a client starting again ends its own. Cancel, the
  owning socket closing (for a phone, its pairing ending), five minutes, or
  the desk's exit end it and the agent's whole process group. Leaving it on a
  phone sends Cancel; a phone with no connection just then, or closed by the
  system, sends none, and the five minutes end it.
  Output nobody drained, the page's address and the return it waits for are
  cleared when the attempt ends, however it ended
  (it can hold a login address or code). Errors are fixed words, never the
  agent's.
- **Tests:** `driver::acp::signin::tests` (already signed in, signed out with a
  session open, first supported
  method, fixed failure words, terminal hand-off, no method, cancel /
  disconnect / bound drop the work, plain ids only, only an agent found
  wanting sign-in, a dropped agent's group ends, a code only for a person away
  and only from an agent with one, only a web page with a code shown and once,
  the page said once and the
  first alone, a return given to its own login once, the desk before one
  away); `driver::acp::signin::browser::tests` (every way to open a browser,
  private and gone, https alone, first over the agent's own variables, the
  return on either loopback and no further);
  `driver::auth::tests::a_logins_terminal_is_ended_by_the_desks_exit_while_it_runs`,
  `driver::auth::tests::a_finished_attempt_keeps_no_undrained_output`,
  `driver::auth::tests::a_finished_attempt_keeps_neither_its_page_nor_its_return`;
  `hotline-room` `loopback_return::tests` (an agent's return only for its own
  login, any other address asks for none);
  `hotline-app` `signin_return::tests::an_agents_own_return_is_caught_at_its_own_path_on_both_loopbacks`;
  `ui/tests/agent-remote-sign-in.test.tsx` (a code only for the agent's own page);
  `wire::tests::seats::an_agents_sign_in_is_an_owners_and_ends_with_its_socket_or_its_phone`
  (refused to a companion and a kindless owner, allowed to a paired desktop
  and an owner's phone, both said to be away, and how long each one's lasts);
  `remote::tests::kinds::an_agents_sign_in_is_its_phones_on_any_connection_and_no_other_phones`;
  the phone's `tests/agent-sign-in.test.ts` (whose return is caught, what of
  it is handed on, a code only for the agent's own page, https alone, leaving
  ends it on the desk) and `modules/hotline-signin/tests/return-request.test.ts`
  (the iPhone's rule for the request it takes, compiled on a Mac and given
  every kind it must refuse, badly encoded ones among them). The listener
  around it is checked by hand in the simulator.
- **Residual risk:** a compromised paired desktop or owner's phone can sign a
  signed-out agent in to an account of its own, and that desk's teammates then
  talk to it. A compromised desk can answer a sign-in with any https page, a real provider's
  among them, and the person's browser opens it: the list of logins bounds
  what the app catches, not what it shows. A code the person approves signs
  in whichever computer asked for it, so a compromised desk can pass on one
  that another computer asked Codex for: it gains that account's Codex
  login, as it would from an honest sign-in there. An agent that opens a browser without
  `PATH` or `BROWSER` opens it on the desk's own screen, and the sign-in then
  ends with "Sign in at the desk." after 45 seconds. A desk that dies during a
  sign-in leaves that browser's folder behind, which holds no code and at most
  the address it had yet to read. A desk on Windows refuses a sign-in from
  elsewhere.


### Native Antigravity approval

With the native Antigravity CLI, **Always approve** is an explicit choice
per teammate in the mode picker. By default Hotline starts `agy acp`.
Choosing this mode adds `--dangerously-skip-permissions`, so the CLI can
use its tools without stopping for approval. This gives a mistaken action
the same reach as the CLI. Hotline's own grants remain in force. The
packaged Antigravity adapter does not receive this flag.

The CLI reports Default at session creation even with the flag (verified
on 1.5.27). The picker follows the launch while the flag is present.
Changing into or out of Always approve restarts the process. Hotline sends
no synthetic mode ID to the CLI, and the shared mode list never makes that
choice for a second teammate. See `driver::acp::modes::tests`,
`agy_approval_survives_the_default_handshake_only_for_the_selected_teammate`
and `agy_always_approve_restarts_in_both_directions`.

### Moving a teammate to another agent

`session.set_backend` moves the record, then the switch lands or goes back
(`session/switch.rs`).

- **Mode:** never carried across a change of agent. The teammate arrives on
  each agent in that agent's default, so Always approve needs a new press
  every time it arrives, back on an agent it was picked on too. A switch that
  goes back restores a mode only when the person picked it there with
  `session.set_mode`, which keeps that pick apart from the record's `modeId`
  (`modes-chosen.json`: agent and mode by teammate); a mode the agent
  reported, or any other writer's, is never restored. Once the agent it went
  back to is up, if its process was started in a mode that approves
  everything (`launched_mode` for Grok Build or native Antigravity),
  the conversation is told
  again that permission cards are skipped. An agent is never sent a mode id
  its session did not list: an agent that lists none is sent none, and its
  default stands. Grok Build's Always approve and Ask first are Hotline's own
  modes, a launch flag rather than a session mode, and are never sent as one.
  A mode is set only through `session.set_mode`: a `persona.update` patch
  naming `modeId` is refused ("Use the mode picker").
- **Computer:** going back takes from the computer what a forward change
  takes (`computer_taken`): back from a confined agent to one that runs as
  the person, the computer a protected key may have reached is stopped before
  that agent starts.
- **Tests:** `session::tests::switching` (`going_back_restores_only_the_mode_the_person_picked_on_that_agent`,
  `going_back_into_always_approve_says_again_that_cards_are_skipped`,
  `going_back_to_an_agent_that_runs_as_the_person_stops_the_computer_a_key_reached`);
  `wire::tests::models::a_teammate_arrives_on_each_agent_in_its_default_mode_even_back_where_it_picked_one`;
  `going_back_into_always_approve_says_again_that_cards_are_skipped` (Always
  approve, Ask first, and Always approve barred by Grok's settings),
  `a_start_barred_from_always_approve_clears_it_and_says_so_once`;
  `driver::acp::tests::config::an_agent_that_lists_no_modes_is_sent_no_mode_id`,
  `grok_build_in_always_approve_with_no_listed_modes_starts_with_the_flag_and_is_sent_no_mode_id`;
  `wire::tests::models::always_approve_barred_by_grok_build_settings_is_refused_and_no_patch_sets_a_mode`.


### An agent installed from the ACP registry

- **Default:** the registry's index is fetched over https once a day, and
  again when a check for harness updates runs, and cached. A fetch that
  fails, is over 1 MiB, lists more than 512 agents or is redirected off
  https writes nothing, and the last good copy stays in use. An entry that
  does not read is left out on its own. An agent the registry ships as an
  npm or Python package is run with `npx` or `uvx` when a session starts it
  and when the daily model check looks at it, which is when the runner
  downloads the package. An agent shipped as a prebuilt archive is
  downloaded only when a session starts it and its command is not on disk
  yet (`driver::acp::registry::install`); it is unpacked into a scratch
  folder beside its install folder and renamed into place, so an install
  that exists is whole.
- **Grant source:** the person's choice of that ACP backend for a teammate.
  The package, or the archive's URL and optional SHA-256, come from the
  registry.
- **Enforcement:** outside the model, in `driver::acp::registry::start_for`
  and `driver::acp::install`.
  - An npm package runs only as one exact version of a well-formed name:
    `name@1.2.3` or `@scope/name@1.2.3`, lower-case letters, digits, `.`,
    `_` and `-`, no part starting with `.` or `_`, no name ending `.tgz`,
    `.tar` or `.tar.gz`, at most 214 characters, and a version that is
    exact semver. A Python package runs only as `name==1.2` or `name@1.2`
    with a version that opens as digits, a dot and digits. A range, a tag
    such as `latest`, a URL, a git, GitHub or file spec, or anything
    starting with `-` is refused, and the agent is listed as unavailable
    rather than started any other way.
  - Claude Code and Codex run through adapters Hotline pins by hand.
    (Muse Code ran through a third party's adapter until 0.50; it now runs
    as the person's own installed `muse`, which speaks ACP itself.)
    Hotline's pin is a floor, the oldest version it will run. The
    registry's entry under that id is used only when it names the same npm
    package, at an exact version at or above the pin, with no arguments.
    An entry naming another package, a version below the pin or not exact,
    or any arguments is ignored, and Hotline's own pin is kept.
  - A prebuilt archive's URL must be https to a named host with no
    credentials in it, or the agent is unavailable. The download follows at
    most 10 redirects, each of them https, and stops at 2 GiB, whether the
    server announces the size or not. When the registry publishes a digest,
    a download that does not match it is never unpacked.
  - Every archive entry, zip and tar alike, is admitted before it is
    written: a link of any kind, a device file, a FIFO, an entry whose path
    leaves the folder, and a set-id or world-writable mode are each
    refused, and the refusal drops the scratch folder with whatever was
    already written into it. The zip reader is version 9, the first with
    RUSTSEC-2026-0367..0369 fixed, and it clears set-id bits itself. The
    command must then be a regular file inside the install folder.
- **Tests:** `driver::acp::registry::tests`
  `an_oversized_catalogue_is_refused_and_the_last_good_one_kept`,
  `an_unreadable_catalogue_entry_is_skipped_and_the_rest_kept`,
  `a_catalogue_redirect_off_https_is_refused`,
  `a_package_runs_only_at_an_exact_version`,
  `a_catalogue_package_that_is_not_an_exact_version_is_not_started`,
  `an_adapter_the_catalogue_names_as_another_package_keeps_hotlines_pin` and
  `a_prebuilt_archive_for_this_machine_is_offered_and_started_from_hotlines_folder`
  (an http, credentialed or path URL is unavailable).
  `driver::acp::install::tests` refuses
  `a_symlink_out_of_the_scratch_folder_is_refused`,
  `a_write_through_a_symlink_lands_nowhere`,
  `an_entry_that_climbs_out_of_its_folder_is_refused`,
  `a_set_id_or_world_writable_mode_is_refused`,
  `a_device_entry_is_refused`, `a_redirect_off_https_is_refused`,
  `an_archive_that_unpacks_past_its_cap_is_refused`,
  `a_zip_entry_larger_than_it_says_is_stopped_at_its_word`,
  `an_archive_of_too_many_entries_is_refused` and
  `an_oversized_download_installs_nothing`, each installing nothing and
  leaving no scratch, and still installs
  `a_tarball_is_unpacked_into_place_and_its_command_made_runnable`,
  `a_zip_without_modes_still_starts`,
  `a_bare_binary_is_put_where_the_command_says` and
  `an_archive_is_known_by_its_extension_in_any_case`.
  `a_checksum_mismatch_installs_nothing` proves the digest.
- **Revocability:** an install is a file on disk, not a lease. Choosing
  another backend removes the reason to run it, and a new release removes the
  older ones beside it.
- **Residual risk:** not yet done. npm lifecycle scripts still run when
  `npx` installs a package, with the host's permissions. A prebuilt archive
  with no published digest is trusted as served; in today's registry 37 of
  143 archive targets publish no sha256. A package at its pinned version is
  trusted as its registry serves it. A session starts `npx` in the
  teammate's working folder, where a `.npmrc` or a `node_modules` copy
  matching the name and version can supply the package instead of the
  registry; the daily model check runs in Hotline's own empty folder and is
  not affected. This risk stands: no fix is scheduled. One would install
  into a folder Hotline owns and start the installed program directly, not
  `npx --prefix`. The download is capped at 2 GiB and what it unpacks to at
  8 GiB: a tar entry's size is counted before it is written and a sparse
  entry is refused; a zip's declared sizes are counted first, then each
  entry is written by itself and refused one byte past its declared size.
  An archive of more than 100,000 entries is refused. The registry's arguments and environment are passed as
  published to every agent other than the two hand-pinned adapters. The
  registry's index is not signed: it is trusted as the https host serves
  it, so whoever controls that host chooses which exact versions and
  archives are offered. These checks have not been run on Windows. An archive that needs a link inside itself does not install. The installed
  agent runs with the host's permissions, the accepted risk of any ACP
  harness. The updater's and the speech engine build's copies of ZIP are
  older versions, behind their own signature and pinned hash.

### Grok Build's Always approve

- **Default:** off. A Grok Build teammate asks through Hotline's cards like
  any harness teammate until the person picks Always approve (mode id
  `run-everything`) in its mode picker.
- **Grant source:** the person, per teammate, through `session.set_mode`; a
  teammate moved from Cursor's Run Everything keeps
  it and is told so once at its first Grok Build session (docs/sessions.md,
  "Grok Build"). A `requirements.toml` that bars always-approve (`[ui]
  disable_bypass_permissions_mode = true`, or `[ui] yolo = false`, in the
  Grok home or `/etc/grok`) wins: the pick is refused with "Blocked by Grok
  Build settings", and a teammate already in it is started without the flag,
  its record no longer names the mode nor keeps it as the person's pick to
  restore, and its conversation says once "Always approve is blocked by Grok
  Build settings" (`driver/acp/grok_settings.rs` `bypass_barred`,
  `session/start.rs` `forget_barred_mode`). The record's `modeId` is not a
  grant source of its own: `persona.update` refuses a patch naming it.
- **Enforcement:** the CLI is started with `--always-approve` (`--force` for
  the legacy Cursor CLI) and `grok` sessions open, load and resume with
  `_meta.yoloMode` (`driver/acp/modes.rs`). That is the whole of it: Hotline
  answers no permission request for the person. What Grok still asks in
  this mode is what it keeps asking on purpose (its `deny` and `ask` rules
  and hooks, plan-mode approvals, questions to the person, an
  organisation's lock), and each such request is a card, as for any
  teammate (`driver/acp/translate.rs` `ask_permission`). Each one that
  arrives while the launch carries the flag is logged by its shape only:
  the tool's kind, the kinds and count of its options, and the length of
  its title, never the title or input, which can hold a command line and
  what is in it. That log is how the requests that still come are measured
  before anything more is decided. The picker and the process cannot
  disagree: the mode a session reports goes through `modes::current`, and
  a teammate whose process carries the flag picking any other mode is
  started again in that mode, without the flag (`modes::relaunch_for`); a
  failed session is started again in the teammate's own mode or a listed,
  non-launch mode it reported, never a value taken unchecked
  (`modes::after_failure`).
- **Proof:** `driver/acp/modes.rs`
  `a_pick_away_from_the_launch_mode_starts_the_agent_again_without_the_flag`,
  `a_failed_session_starts_again_in_a_mode_that_was_checked`;
  `driver/acp/tests/turns.rs`
  `a_request_that_still_comes_in_always_approve_is_a_card`,
  `a_request_in_always_approve_is_logged_by_its_shape_only`;
  `wire/tests/models.rs`
  `a_grok_build_teammate_started_in_always_approve_picking_agent_is_started_again`;
  `driver/acp/grok_settings.rs` `a_barred_always_approve_is_never_by_itself`.

### Harness updates (task-341)

- **Default:** nothing is installed or updated until the person presses
  Update on a harness in Settings → Agents. A check only reads: each CLI's
  `--version`, `npm view` or `brew info` for its newest version, the ACP
  registry's catalogue, and which releases are on disk
  (`driver::acp::updates`).
- **Grant source:** the person, through `harness.update` on the desk's own
  authority. It is an operator action, not an agent capability: no teammate
  tool reaches it, and a companion seat is refused all three commands
  before anything runs.
- **Enforcement:** the command that updates a part is read off where that
  part really lives, never guessed: the npm beside the npm prefix the CLI is
  installed under (`npm install -g <package>@latest`), the `brew` of the
  Homebrew prefix whose `Cellar` or `Caskroom` holds it (`brew upgrade`),
  the `winget` on PATH for a CLI under winget's packages on Windows
  (`winget upgrade --id <id> --exact`, the id read from the package's folder
  and refused unless it is letters, digits, dots, dashes and plus signs), or
  the CLI's own updater (`claude update`, `cursor-agent update`,
  `grok update`, `opencode upgrade`; for a legacy Grok or Cursor CLI, its
  switch to Grok Build 2.0, `grok update --channel unified` or
  `cursor-agent update --channel grok`, run only on the row's Switch, as it
  moves the teammates on it to another program and sign-in). A step that
  exits cleanly but leaves the version where it was is reported as having
  changed nothing. On Windows, which
  will not replace a running program's file, a CLI's step that fails
  because the file is in use is run again after five seconds, three times
  in all, and then reported as in use with what to do; nothing is stopped
  for it. A winget install whose link is not on PATH is found under
  winget's packages folder by the ids Hotline knows, preferring the folder
  from winget's own source. An npm package with no npm beside it is given no
  other. An adapter is fetched into npm's cache (`npm cache add`) at the
  exact pinned version its launch runs, which passed the package checks in
  the registry section above; a release goes through the registry install
  path above, with its digest check. Commands run with the
  desk's own environment, outside the model, each bounded in time, and are
  ended by their own handle if they overrun.
- **Tests:** `driver/acp/updates/tests.rs` `a_cli_under_an_npm_prefix_is_that_prefixs_package`, `a_cli_installed_its_own_way_is_updated_by_itself_or_not_at_all`, `an_npm_package_whose_npm_is_not_beside_it_is_not_given_another`, `an_update_is_refused_while_one_runs_and_for_a_harness_with_nothing_to_do`, `on_windows_a_cli_in_use_three_times_says_what_to_do`, `on_windows_a_failure_that_is_not_a_file_in_use_is_not_tried_again`, `a_winget_install_whose_link_is_missing_is_found_in_its_packages`; `wire/tests/owner_handler.rs` `harness_updates_are_the_owners_through_the_real_handler`.
- **Revocability:** an update is a new version on disk, as if the person
  had run the same command in a terminal. A running session keeps the
  version it started with; its teammate gets the new one at its next start.
- **Residual risk:** the package managers and updaters are trusted as the
  person already trusts them for these CLIs. `@latest` is whatever npm
  publishes as latest.

## Application updates and the update track (task-423)

The updater installs code, so what it will accept is a boundary of its own.
It is the person's, not a teammate's: no tool, wire command or companion
seat reaches it, only the main window's own commands.

- **Default:** Stable. A desk with no `update-track.json`, or one that is
  unreadable, over 1 kB or names anything but `stable` or `beta`, is on
  Stable. A build from before tracks reads Stable's address and has no
  setting.
- **Grant source:** the person, with the Track row in Settings → About
  (`set_update_track`). The file holds the name of a track and nothing
  else: no address, no key, no version.
- **What is accepted:** a manifest from one of two HTTPS addresses compiled
  into the build, Stable's in `tauri.conf.json` and Beta's in `updater.rs`;
  from it, one package for this installation's own installer target, whose
  signature the plugin verifies against the public key compiled into the
  build before anything is installed. Betas are signed with the same key
  as final releases; there is no second key to trust.
- **Enforcement:** `updater::newer` is the one rule, applied by the plugin's
  comparator at every check, again by the check that precedes every
  install, and to an offer read back from the cache. The candidate must be
  newer than the running version by semver on either track. Stable takes a
  final release only, so a pre-release served at Stable's address is
  ignored. Beta also takes `beta.N`, and no other pre-release. Nothing is
  ever a downgrade, which is why a desk that leaves Beta stays on its build
  until a final release passes it. An offer is kept with the track it was
  found on and is dropped on the other.
- **The release side** (`.github/workflows/desktop-release.yml`): a beta is
  published as a GitHub pre-release, which GitHub does not serve as the
  latest release, without a `latest.json`, so nothing it uploads can answer
  at Stable's address. Beta's manifest is a copy of a published release's
  own, moved only after every package it names answers, only forward, in
  one step (`scripts/beta_pointer.py`). `scripts/test_updater_manifest.py`
  and `scripts/test_beta_pointer.py` prove both.
- **Tests:** the matrix row for the two tracks; the Track row itself in
  `ui/tests/update-track.test.tsx`.
- **Revocability:** choosing Stable again. It takes effect at once for what
  is offered, and does not remove a beta already installed.
- **Residual risk:** whoever can push to the repository can move either
  manifest, as they can publish a release. What that can do is bounded by
  the signature and by `newer`: offer a package signed with the updater key
  that is newer than the one running, or withhold one. It cannot offer an
  unsigned package or an older one. A download URL is not held to GitHub's
  host; the signature is what is checked. `raw.githubusercontent.com`, which
  serves Beta's manifest, is a second host to depend on, for Beta only.

## The owner phone changes a teammate's access (BRO-140, part)

- **Default and old records:** nothing new is stored. `mobile.persona_access`
  writes the same `reach`, `backgroundWork` and `modeId` fields the desk
  writes, through the same persona record. `session.set_mode` now also keeps
  the chosen `modeId`, so a harness teammate comes back in it after a restart
  instead of on the harness default.
- **Grant source:** `Seat::permits` (`wire/seat.rs`) lets `Seat::Owner`, and
  not `Seat::Phone`, send `Command::MobilePersonaAccess` .
  The command has fields for a reach, a mode and background work and nowhere
  to carry a path, a server, a skill or a computer; `persona.update` and
  `session.set_mode` are also available to owners; companions cannot call them. The owner's
  hello adds `personaAccess`; a companion's does not.
- **Enforcement:** `wire/commands.rs` `mobile_persona_access` refuses a reach
  for a harness teammate and a mode for a Hotline Agent teammate, and an
  empty change. Reach and background work go through `apply_persona_update`
  under the policy gate, so a live session is invalidated and reattached and
  its tool handles are revoked exactly as from the desk, before the answer;
  the restart follows it. A mode named beside them is set first. A mode is checked
  against the modes a running teammate advertises and switched live; a
  resting teammate's choice is kept and offered to the harness at its next
  start, which refuses one it does not have.
- **Tests:** `wire/tests/seats.rs` `only_the_owner_phone_changes_a_teammates_access`
  proves the owner/companion split, companion refusal of
  `persona.update` and `session.set_mode`, and the hello difference;
  `mobile_persona_access_sets_reach_mode_and_background_work` proves the
  writes and every refusal. `remote/tests/phone.rs`
  `a_phone_reads_a_teammates_schedules_and_catches_up_on_what_changed_while_away`
  proves a companion grant's hello over a real phone socket.
- **Residual risk:** an owner phone can now give a Hotline Agent teammate the
  whole machine, or put a harness in its most permissive mode (for example
  Claude's `bypassPermissions`), from anywhere the phone reaches the desk.
  That is the owner's call by design; the phone explains each choice before
  it is made, and a companion phone cannot make it.


## The owner phone changes a teammate's computer (BRO-140)

- **Default and old records:** `computer.cpus` is optional. Absent means no
  CPU cap, as before; the memory default remains `4g`. Docker and Podman
  accept fractional CPU limits; Apple container rounds a requested cap up
  to a whole CPU, with a minimum of one.
- **Grant source:** `mobile.persona_computer {id, enabled?, memory?, cpus?}`
  is owner-phone only, advertised by the owner's `personaComputer` hello
  capability. A companion cannot send it. Owners also have general
  `persona.update`, including image, process-limit, mount and secret controls;
  companions do not.
  Omitted fields stay unchanged; `cpus: null` clears the CPU cap. Enabling
  a teammate with no computer record creates one with the normal defaults.
- **Enforcement:** CPU caps are positive half-CPU increments no larger than
  the reported capacity. Memory is at least 512 MiB, in 512 MiB increments,
  no larger than the reported memory; the phone sends whole megabytes such
  as `4608m`. An empty change is refused. Updates use the desk's existing
  persona-update path and preserve image, process limit, mounts and secrets.
  Enabling or disabling follows the same session reattachment rules as the
  desk, and disabling stops the container before the answer, as there
  (Policy change, above). Limit changes do not interrupt a turn: a container records the
  limits it was made with (`HOTLINE_LIMITS`) and the next start makes it
  again when they differ. `computer.restart` brings that forward from the
  desk, between turns; the phone can stop a computer but not ask for it.
- **Read-only capacity:** `computer.capacity {}` is available to the desk
  and both phone seats. It returns `runtime`, `cpus`, `memoryBytes` and
  `source`, cached for about a minute. Docker and Podman report their own
  capacity; Apple container or a failed runtime query falls back to host
  capacity, then to four CPUs and 8 GiB if host capacity is unavailable.
  `runtime: null` means no installed runtime was found. This reports totals,
  not currently free resources or a reservation for the teammate.
- **Residual risk:** an owner can enable a teammate's computer remotely and
  remove its CPU cap. Limits are per computer, not a shared budget: several
  teammates can collectively exhaust the runtime's capacity. Host/default
  fallback is an estimate when the runtime cannot report its own limits.
  These container controls impose no resource limit on host shell tools or
  an external harness.

## Sealed connections and explicit pairing (BRO-114, BRO-218)

- **Default and grant source:** desktop Remote remains opt-in. Both desktop
  and served listeners accept only sealed v2 pairing and sessions. Old grants
  without a device public key stay listed and revocable, but cannot
  authenticate or receive push notifications; the window says **Needs re-pair**.
  Phones paired with the six-digit code before 0.33 scan the new QR once.
  `serve` requires an explicit non-wildcard fixed
  listen address and public HTTPS URL; it starts that listener and never
  widens or chooses an ephemeral fallback. An owner or local desk operator opens
  a two-minute single-use QR invitation. Empty grants never bootstrap an
  owner. Old grants without roles become owner. Owners have the desk command
  set; companions retain the limited phone allowlist.
- **Enforcement:** `remote/v2.rs` persists a separate X25519 identity in the
  selected SecretStore and atomically consumes the invitation with grant
  creation. `remote/server.rs`, `sealed.rs` and `channel.rs` authenticate
  Noise IK before any hello or application frame. A valid handshake with an
  unknown or revoked device key receives an encrypted refusal; invalid
  handshakes close silently. Viewer purpose and persona are authenticated handshake content,
  checked against the HTTP target, so a TLS proxy cannot redirect controls.
  Only the desk resolves computer addresses and presents viewer bearers.
  `Seat::permits` refuses remote administration to companions.
- **Lifetime:** explicit revoke or Remote disable invalidates active sockets,
  even while a remote command is waiting on a driver or computer. Pending
  remote calls are dropped and subscriptions/writers are cleaned up; this is
  not rollback of already dispatched effects or persisted choices. Local
  desk mutations still finish when their socket disconnects.
  The wire cancels only its own invitation on disconnect; CLI Ctrl-C, process
  death and SSH disconnect close that window. There is no six-digit flow or
  legacy bearer pairing, room or computer route on either listener.
- **Tests:** `remote::sealed::tests` and `tests/fixtures/noise_v2.json` cover
  framing and fixed-key interoperability. `remote::tests::sealed_network`
  covers real TLS/Noise, replay/tamper/plaintext rejection, atomic pairing,
  roles, certificate rotation, viewer binding and revocation. Other Remote
  tests cover supplied TLS, exact late binding, absent legacy routes and
  handshake budgets.
  `remote::tests::legacy::desktop_legacy_routes_are_absent_and_old_grants_only_remain_for_revocation`
  proves the desktop has no v1 routes and token-only records have no auth or
  push authority while remaining revocable.
  `remote::tests::legacy::old_grants_do_not_consume_the_sealed_device_limit` proves
  sixteen inactive grants do not block migration, while the sixteen-device
  cap still applies to sealed grants. `ui/tests/remote-section.test.tsx`
  proves the re-pair label, revocation and sealed QR/link lifecycle.
  `wire::tests` checks owner
  authority and companion refusals through the real handler; `hotline-cli/tests/pair.rs`
  proves SIGINT and SIGKILL close the claim route through the running CLI.
- **Residual risk:** this is not traffic-analysis protection: a proxy sees
  paths, timing and sizes and can deny service. Pending sockets rotate within
  a 16-total, 4-per-TCP-IP budget, with one second before eviction and five
  seconds from accept through authentication. Authenticated sockets use a
  separate 16-total, 4-per-device
  budget. HTTP keepalive cannot renew anonymous capacity; forwarding headers
  have no effect. Saturation evicts only pending sockets and waits for their
  final owner to release them before replacement. Sustained connection floods
  can still disrupt handshakes and require edge traffic controls.
  The local desk seat, service account, secret store and QR display are
  trusted. QR scrollback remains sensitive until consumption or expiry.
  Physical iOS and real certificate/proxy deployment QA remain separate from
  Rust network harnesses and shared deterministic vectors.


### One phone scan for a Space

- **Authority:** the person selects the Space in the local window and
  opens a phone invitation. Only the local seat can supply the list. A
  desktop owner may request one scoped invitation from the desk it owns.
  A phone, legacy owner or teammate link cannot request one. Membership
  by itself never grants phone access.
- **Enforcement:** `wire/seat.rs` restricts the command. `remote/v2.rs`
  checks the desk IDs and saved keys and each issuer checks its Space ID
  at issue and under the membership lock when granting access. A different
  Space with the same name does not count. The short-lived member URLs
  travel over owner connections and inside the sealed phone reply, not
  in the QR or the saved grant. Starting in the Space simplification, the
  local window sends an empty `members` list and the desk ignores any legacy
  `members` sent by older windows, so phones learn member desks from the
  signed member list and enrollment pin.
- **Proof:** `wire/tests/kinds.rs` covers seat restrictions and legacy
  owners. `remote/tests/space_phone.rs` covers the sealed exchange, wrong
  keys, reuse and changed membership between issue and claim.
  `remote/tests/space_members.rs` and `ui/tests/remote-section.test.tsx`
  cover a scan with a member-only desk and sanitized refusals.
- **Later desks:** the Beta 3 phone bundling sync (`space_sync.rs`,
  `space_admission.rs`, `spaces.sync_phone`, `spaces.admit_phone`) has been
  removed; later desks are reached through the signed member list.
- **Residual risk:** treat a Space code like an owner invitation to current
  and future desks owned by the issuing computer in that Space. A claim that beats cancellation can still complete. Each
  desk issues an independent grant: in a Space with no member list,
  removing a desk does not revoke the phone, and a lost device is revoked
  on every desk it paired with. In a Space with a member list the phone is
  a member, removed once for every desk (A Space's member list, below).

## A Space's member list (0.53.0-beta.4)

A Space of more than one desk keeps a member list: signed records, held by
every desk of the Space, that say which desks and phones are in it. Being
in the list is a grant on every desk of the Space, so it is treated here as
one capability with its own authority, enforcement and limits.

- **What a member is granted.** The admission states the member's kind, and
  the kind is the grant. A desktop's key is seated as a desktop owner on
  every other member desk. A phone's key is seated as a phone owner. A
  server's key gets only the link seat (its teammates message the others)
  and is refused an owner seat; a server's own window opens no member
  desk. Teammates gain nothing: an item from another desk enters under the
  receiving teammate's own grants, with the first-contact card, and the
  Space's switch for cross-desk communications answers no card.
- **Authority.** Only a desktop adds or removes a member, from the desk's
  own seat or a desktop owner's (`wire/seat.rs`, the desk-only set). A
  phone, a companion, a grant from before kinds and the link seat are
  refused. No teammate tool, MCP server, schedule or inbound source reaches
  either command. A server signs nothing but its own leaving and four of
  the settings the Space keeps (below), and a phone has no signing key. Each addition follows one confirmation by the person
  that states the kind: the pairing confirmation for a desk added by a
  link, the Bring together confirmation for desks linked before lists, the
  Space's phone code for a phone.
- **The records** (`hotline-room/src/members.rs`). Each desk has one
  Ed25519 signing key, made once with its Noise identity, kept beside it
  and in no backup. A record is signed over its canonical bytes, which
  carry a domain tag, the Space's id, the root's id, the subject's keys and
  kind, the signer's signing key and the id of the signer's own admission.
  A record's id is the SHA-256 of those bytes. Who is in the Space is a
  pure function of the records a desk holds and the one root it pinned:
  the same on every desk whatever order they arrived in. Sync is a union,
  so an old list is a subset and brings nobody back. No decision reads a
  record's time. A removal always counts, is never deleted and never
  expires; the way back is a new admission that names every removal of
  that key, which only a new pairing writes. What a removed desk signed
  holds only if every removal of it lists that record in `keeps`: a plain
  removal keeps all of it, a removal as lost or compromised keeps none.
- **One root.** A desk pins the root when it founds or joins a list and
  never takes another for that Space id. Two roots for one id are two
  Spaces and are never merged. Bringing a Space together asks every linked
  desk first: where one of them already names a root and this desk has
  none, this desk founds nothing and is told to be added from that desk. A
  desk that leaves a list no other desk was ever in drops its root, so it
  can be added to the Space's real list.
- **Membership needs the joiner's own act.** A desk joins a list only in
  the sealed channel of a link its own person just made, or in the two
  steps of a conversion sent over the owner pairing it already has
  (`spaces.convert`, `spaces.convert_proof`, and `spaces.tie` were removed in
  the Spaces simplification; pre-list confirmed links backed by owner grants
  auto-promote on authenticated connect). Previously a desk joined via the two
  steps of a conversion sent over its owner pairing, on its own proof: a
  signature by its signing key over the Space's id and both Noise keys. A
  record naming a desk that arrives any other way puts that desk in
  nothing. A conversion takes only a pair that has both a confirmed link
  and a desktop owner pairing, where both desks state the same Space id
  from storage; the member's key is the one in the link record, never one
  named in a message. A link made only for teammates converts to nothing.
  The desktop compares the preview with the fresh offers before founding
  or signing. A changed identity, kind, name or set requires a new review.
  A computer from before Spaces joins by the rule below, which is the one
  case where a server's agreement stands in for its person's.
- **Where records travel.** Records cross only a sealed link channel
  between two desks that each hold the other as a member under the same
  root (`federation.members`), at most 12 merges a minute a channel. A
  record that does not verify is dropped, not stored and not passed on. A
  relay carries ciphertext only. There is one exception, and it carries
  nothing about anyone else: a key refused at `/v2` or `/v2/link` that the
  desk's list holds removed is handed the removals of that key, inside the
  authenticated refusal that is sealed to it, at most 32 KiB. A desk
  removed while it was away is dialled by nobody, so this is how it
  learns. It takes them only from a desk its own list holds as a member,
  only removals of its own key, and only those signed by a desk its own
  list still holds as a member; they then go through the same merge as any
  record. A removal signed by a desk it already holds removed is not taken
  this way.
- **Removal reaches everything.** When a key leaves the list a desk ends
  its sockets and tokens, its link record and dials, its cards and held
  items, and its push target, at once. A window's older owner pairing is
  tied to the member (`Grant.member`) by both ways of adding a desk, and
  ends with it: the desk that adds another by a link ties it in the link's
  prelude, and two desks a third desk
  previously converted tie each other's when their own link opens. The desk that
  removes a member also forgets its own window's pairing with it
  (`desks.json`). A desk that sees its own key removed leaves the Space on
  the spot: every grant the Space gave is dropped, the remover's included,
  and its teammates and history stay.
- **Revoke still holds.** Revoking a device in one desk's Remote settings
  ends both the window and member sessions and refuses both keys there
  even while the Space's list admits the member,
  until a new admission of the key arrives. It does not remove the member
  from the Space; removing it from the Space is the way to end it on every
  desk.
- **Phones.** A phone reads the list over its own seat (`spaces.members`,
  its hello's `spaceMembers`) and changes nothing. The copy it is served
  never exceeds what the phone accepts: 64 desks and 1,024 records, with
  removals of admitted members and their admissions ahead of unrelated
  removals. Up to 1,024 retired identities cover missing history and
  members that lost their sponsor. They can only withdraw access. A
  desk's phone sync and Space code leave out any desk whose key the list
  holds removed.
- **Notice.** When an admission or removal this desk did not sign takes
  effect, Settings › Devices says so at the head of the Space until it is
  dismissed, and the desk sends the owner's phones a notification that names no teammate and follows the same rule
  as any other: none while the person is at the desk.
- **Bounds.** 16 desks and 16 devices a Space; 1,024 admissions and
  settings and, counted apart, 1,024 removals a desk holds; 8,192 bytes a
  record. A full Space admits nobody. A removal of a current member is
  never refused for room, so a member cannot fill the list to make itself
  unremovable. Member records and the signing key are in no backup, and a
  restore keeps the desk's own.

**Limits, stated for the person.**

- A desktop member can operate every desk of the Space. A server cannot.
  A desktop member holds a desktop owner's seat on each of them. The
  records decide who is a member; they do not narrow what a member does.
- A removal holds on a desk only once that desk has heard it. Until then
  that desk still trusts the removed one. A stolen desk that reaches a
  sleeping laptop first can remove the others there and keep that laptop
  to itself until someone sits at it, or spread removals and break the
  Space up. It gains nothing it did not already have, and the honest desks
  end ungrouped, never trusting it. Recovery is at a keyboard: remove it,
  then pair again.
- A removed desk's signing key still signs removals that count. It can
  break a Space up; it cannot stay in it or bring itself back.
- A desk removed while away learns of it at a member's door only when it
  holds the admission of the desk that signed the removal. Otherwise it is
  refused by every desk and still shows itself in the Space until its
  person leaves the Space there.
- The key a record is about is the identity. A member's id and name are
  labels its signer chose; Recent changes shows the first eight characters
  of the key beside the name for that reason.

### Bringing in computers from before Spaces (0.53)

A desktop's person says once which of the computers it is already paired
with come into its Space (`spaces.bring`). That desktop then asks each one
over the owner pairing it holds there (`spaces.join`).

- **Default:** nothing joins. An update gives each desk a Space of its own
  and moves no desk into another's. An ask changes nothing by itself: the
  computer that agrees writes one link record on its way (`Moving`), and
  keeps its own Space until the asking desktop opens that link with its own
  key and names the Space that was asked for.
- **Grant source:** two acts. On the asking desktop, its person picks the
  computers and what each comes in as; the kind is the grant, so a computer
  chosen as a server that says it is a desktop waits for the person to choose
  again, and is refused at admission if it says so only there. One that turns
  out to be less than was chosen is let in as what it is. On the computer
  brought in, a desktop's own person answers (`spaces.answer`), shown the name
  the pairing was made under and never one the asker sends with the ask. A
  desktop app before 0.53 paired as "Hotline on <host>", or as "Hotline
  desktop" where it found no host name: the ask says the host alone, and once
  the desk is in, a link still under either label takes the name the signed
  list holds. A server has nobody at it: an owner pairing made for a computer, or before pairings said what for,
  agrees for it, once, and only while it is alone in the Space its update gave
  it, or once someone at the server has taken it out of every Space and until
  it starts again, which gives it one of its own. That owner already
  administers the server, so the ask adds a Space to its reach and no power
  over the machine; what is new is the other members of that Space, which its
  person chose.
- **Enforcement:** `spaces.bring` and `spaces.answer` are the desk's own seat
  only, and `spaces.join` an owner seat not paired as a phone
  (`wire/seat.rs`), checked again in the handler against the pairing itself. A
  seat that comes from the member list is refused there, so a member cannot
  use its place in one Space to move a desk to another. The ask and the
  record on its way keep the key of the pairing they came over. The step that
  moves the desk checks that pairing under the same lock a revocation takes
  (`Remote::move_over`), and so does the one that takes the other's list
  (`recheck_join_or_admit`): a pairing that ends in between joins nothing. The
  new member is tied to that pairing alone, so revoking either ends both, and
  one that ended before it could be tied takes the member's seat with it
  (`refuse_member_unless_paired`). The record is good for two minutes after each
  ask, a desk is on its way to one Space at a time, and it is bound only once
  the list holds the desk, so a connection lost on the way is taken up where
  it stopped. Cut short after that, for longer than an ask is good for, the
  desk makes the link new under the list's admission when it starts or is next
  dialled. Whether a server may move is read from its own stored records:
  chosen by hand, shared with anyone, moved before or installed on this
  version, it may not (`spaces::may_move`).
- **Old links** carry nothing over. One without a Space is refused for
  messages as before, and is ended by either side when the two are members,
  only where the member's key is the one it was made or paired with. The key
  is what tells the computer, not the id: a 0.52 desktop that never turned on
  connections saved no id and went by a new one at each start, so every link
  from before Spaces under the member's key is ended, whatever id it carries.
  A link under another key is left for the person, and one that names a Space
  is never ended by this.
- **Tests**, through the real listeners:
  `one_yes_brings_in_used_servers_and_their_old_links_work_again`,
  `a_desktop_goes_nowhere_until_its_own_person_says_yes`,
  `a_desktop_that_asked_goes_by_its_own_name_once_it_is_in`,
  `two_desktops_told_to_bring_each_other_ask_once_and_meet`,
  `a_computer_on_an_older_version_is_waited_for_and_joins_once_updated`,
  `a_pairing_ended_after_it_asked_moves_nothing`,
  `a_pairing_ended_while_it_moves_joins_nothing`,
  `a_desk_that_hangs_up_as_this_one_joins_is_still_held_to_its_pairing`,
  `a_link_cut_short_after_joining_is_made_again`,
  `a_computer_that_cannot_join_says_why`,
  `a_channel_that_died_on_the_way_is_picked_up_where_it_stopped`,
  `only_an_owners_computer_asks_and_only_a_server_alone_since_its_update_agrees`
  and `a_computer_chosen_as_a_server_never_comes_in_as_a_desktop`.
- **Residual risk:** whoever holds a computer's owner pairing from before
  Spaces can take a server into a Space of theirs, once. They could already
  read and change everything on it; revoke pairings you no longer use before
  updating a server. A desktop's person who said no can be asked again when
  the other desktop's person chooses it again.

### Bringing in phones from before Spaces (0.53)

A phone paired on 0.52 joins the Space with nothing to scan. The person says
on a desktop which of its pairings are phones (`spaces.phones`, or with the yes
of `spaces.answer`), and that desktop signs those keys into the Space's list
(`remote/coming_phones.rs`).

- **Default:** nothing joins. A pairing from 0.52 holds a key and does not say
  whether it is a phone's or a computer's, so it is never taken for a phone by
  itself. One that was paired as a phone, or gave an address for
  notifications, which only phones do, is ticked on the page the person
  confirms; any other is not. One under the label only a desktop app gave
  itself then is not offered as a phone. The label takes an offer away and
  gives nothing.
- **Grant source:** the person at this desktop, by name. Each choice replaces
  the last and is for the Space that was shown. A desk alone in its Space
  keeps the choice on the pairing until another desk is in, because a Space
  that holds a phone is one its desk could no longer leave for another's. When
  that desk goes into another desktop's Space instead, the choice is made
  again with that yes.
- **What it grants:** what a phone that scans the Space's code gets, on every
  desk of the Space. On a desk that holds the phone's pairing from 0.52, the
  list is what says it is a phone (`Remote::seated_kind`): the desk ends what
  the phone has open and seats it as a phone owner, which takes the desk-only
  commands away. A pairing tied to a member desk is never seated by its own
  key.
- **Enforcement:** both commands are the desk's own seat only
  (`wire/seat.rs`). The handler takes only an owner pairing with a key that is
  not a desktop's, not tied to a member, and not one another desktop is asking
  over. A key this desk revoked, or the Space removed, is neither offered nor
  taken: it comes back by scanning the code. The signature is made while the
  list's writer and this desk's pairings are both held, after one more look at
  each, so a phone revoked or removed meanwhile stays out. The wish ends with
  the pairing, and when this desk leaves its Space.
- **Tests**, through the real listeners:
  `a_phone_from_052_is_in_the_space_with_nothing_scanned`,
  `a_second_desktop_brings_its_phones_with_its_yes_and_no_older_choice`,
  `a_phone_removed_or_revoked_is_not_brought_back_by_an_older_choice`,
  `only_the_desks_own_person_adds_a_phone_and_never_a_computer`,
  `a_phones_wait_ends_when_the_desk_leaves_that_space` and
  `a_pairing_tied_to_a_member_is_never_seated_by_its_own_key`.
- **Residual risk:** a computer ticked as a phone opens every desk of the
  Space as a phone does until it is removed, and must then be paired again. A
  choice made on a desk alone in its Space stands until another desk joins it,
  however long that is. The phone's page says so and takes it back; revoke a
  lost phone's pairing. A phone whose app is
  from before 0.53 counts as one that can answer a request to work on another
  desk, and has no card to show for it.

## Settings a Space keeps (0.53)

A Space keeps the settings `SpaceSetting` names once for every desk in it:
its name, `personName`, `accent`, `chapterIdleHours`, `inboxKeepDays`,
`quietTurnsPerHour` and `archiveAfterDays`. A change at one desk is a
change at every desk of the Space, so who may make one is treated here as
a capability of a Space member. `linkPreviews` is not among them: turning
it on, or resetting it to its default, makes a desk fetch pages from the
network, and that stays each desk's own choice.

- **Default.** A desk in no Space's member list keeps them as its own, as
  before. A desk in a list changes them for the Space. Nothing a teammate
  is granted changes: no tool, MCP server, schedule or inbound source
  writes them. The person's name a teammate proposes is still saved only
  by the person's own card, and then for the Space.
- **Who may sign, by key.** A desk signs a change under its own standing
  admission. A desktop signs all seven. A server signs only `name`,
  `personName`, `accent` and `chapterIdleHours`
  (`SpaceSetting::server_signs`, `members::signs_space_setting`): how long
  closed messages are kept and when a quiet teammate is archived remove
  things on every desk, and `quietTurnsPerHour` is the brake on work
  nobody is watching. The rule covers a value and a clear alike, the first
  run's offer of a desk's own values, a desk's own command (refused with
  "Change this on a desktop.", and a change naming one such key signs
  none of them), and every record a desk is handed. A server's permitted
  change is stored on the server and spreads from it with no desktop
  online. Membership, snapshots, the communications switch and the Relay
  stay a desktop's.
- **Who may ask a desk to sign.** The desk's own window and command line,
  and a seat from another device only while the Space holds that device
  as the person's own phone or one of its desktops: the same check as a
  teammate's ask to work here (`Phone::owns_work`), run against the live
  list and the admission the seat proved when it connected, at the moment
  of signing (`space_settings::Writer`). That covers `settings.update`,
  `spaces.rename` and the yes to the name card, the yes said on a call by
  the seat that started it included. A companion, a phone paired with one
  desk alone and a grant from before kinds change nothing of the Space;
  they are told "Change this from a desktop of the Space or from your own
  phone.", and a name card they say yes to waits on. A seat whose device
  the Space lets go is refused on the socket it still has open. The hello's
  `spaceSettings` follows the same rule: the desk is in a Space's list, and
  a seat from another device owns the Space.
- **Where it is enforced.** On every desk that takes a record, not where
  it was made (`hotline-room/src/members.rs` `authorised`,
  `space_setting_shaped`): the signature leads back to the root through
  the signer's admission, the signer's kind may sign that key, the record
  names its Space and root, and its value is one the setting's own check
  (`normalize_setting`, the Space name's rule) writes unchanged, a clear
  being a record with no value. Nothing else rides in it. Records travel
  only in `federation.members` and the join prelude, under the same member
  checks as the rest of the list.
- **Which value holds.** The highest counter, then the lower record id.
  Each desk keeps only the newest change each admission signed of each
  setting, judged among every record in the chain whether it holds or not,
  so which record is kept does not depend on when a desk heard of a
  removal. Beside it a desk keeps the newest change that every removal of
  its signer keeps, which is the one that holds: no change the signer signs
  before or after replaces it, so a removed desk's values hold while its
  removals keep them and nothing it signs afterwards sets a value,
  whichever a desk heard first; a desk that let the kept
  record go for a later change takes it back with the remover's list,
  which carries it with the removal. A list sent in more than one frame
  sends its settings after everything else, so the removals are held first
  (`membership.rs` `in_frames`). A removal as lost or compromised
  drops its values, and the Space falls back to the newest value a standing
  desk set, or the default; when that leaves the Space with no name, the
  desk that removed it signs the name it shows
  (`space_settings::keep_space_name`), so every desk shows one.
- **Bounds.** A record is at most 8,192 bytes, as any, and a snapshot
  64 KiB; the tags stay `hotline-space-record-v1\0` and
  `hotline-space-snapshot-v2\0`. Setting records have room of their own,
  apart from the 1,024 admissions and other settings and the 1,024
  removals: one a setting and a signing admission, so at most
  `SPACE_SETTING_RECORDS_MAX` (7 × 16 = 112) from the desks in the Space
  now; more are refused as the list is full. A removed desk's newest
  changes stay, since its removal may keep them, and are counted apart: at
  most two a setting for each desk admission the list holds, its newest and
  the newest every removal of it keeps, whatever a removal names. A full
  list refuses the new change only; the one it would have replaced stays. A
  counter runs from 1 to 2^53−1; a desk counts one past the changes that
  hold, so a removed desk's counter cannot use it up, and at the top the setting is refused. A counter is bounded by time, never
  by what a desk holds: a record's counter is never more than the time it
  says it was signed at, in milliseconds, or it is no record on any desk,
  and a desk takes one only once its counter is within
  `SPACE_SETTING_AHEAD_MS` (five minutes) of its own clock, judging one
  still ahead again at a later sync. A member that signs far-ahead
  counters climbs no faster than time, and a desk that was off or joins
  late takes the compacted newest record a desk that was on took. A desk signs about
  one change a second, ten at once ("Wait a moment, then try again."), and
  the same value again signs nothing.
- **Backups.** A backup carries none of the Space's own records: its
  member list (these settings ride in it), its pinned root and its signed
  snapshot, by kind and by id prefix, whatever kind a line at one of those
  ids is given (`backup::DESK_KINDS`, `DESK_ID_PREFIXES`). A restore,
  from this desk's file, another desk's or one made by an older build that
  did carry the snapshot, keeps this desk's own, and keeps this desk's
  record that it has offered its values (`DESK_MIGRATIONS`). A restore
  does bring back the room's copy of these settings; the desk rebuilds it
  from the list it holds, signatures checked, as it opens and before
  anything else reads the room (`space_settings::rebuild_room_copy`).
- **The room copy.** A desk writes the Space's values into its room one
  follower at a time, the list and the Space it is for read under the lock
  the room is written under, so overlapping followers cannot write an older
  list over a newer one, and a list for another Space than the one the desk
  stores writes nothing. A failed write is retried. Before anything removes
  closed inbox items or archives a quiet teammate by these settings, the
  room is brought level with the verified list, every time
  (`space_settings::copy_ready`): a change is in the list before the room
  follows it, so nothing is remembered as already followed. A copy that
  cannot be written holds that work, never the desk, and each later sweep
  tries the copy again first.
- **Who writes.** A change made for a seat of another device is checked
  before it is signed and again against the very list it is committed
  into, under the lock it is written under (`members::merge_if`). Every
  command runs as the seat that sent it, the desk's own window included, and
  work that does not say whose it is changes nothing through
  `settings.update`, `spaces.rename` or the name card. The seat
  on a call is kept on the call's own connection (`Calls::seat`), taken only
  as the call takes that connection as its owner's, by a start or by a
  subscription that resumes it: a start of a call another device owns is
  refused and changes no seat, a device that comes back to its call is
  checked by its new socket's standing, and a yes said on a call no seat is
  on changes nothing of the Space.

| What holds | Proved by | |
|---|---|---|
| Every order of arrival reaches one value; two changes at one counter settle on one value everywhere, never a default; different settings changed apart are both kept; a clear travels | `hotline-room/src/members/tests.rs` `space_settings_reach_one_value_in_every_order_and_a_tie_picks_a_value`; `remote/tests/space_settings.rs` `changes_made_apart_settle_on_one_value_and_a_clear_travels` | — |
| A change through one desk's own handler reaches a desk that was off by way of a third, every reader of the room reads it, a desk's own settings stay its own (link previews among them), a rename travels | `remote/tests/space_settings.rs` `a_change_through_any_desk_reaches_every_desk_and_every_reader` | — |
| A desk that joins takes the Space's values and drops its own; one removed keeps what it had; a desk in no list keeps its own | `remote/tests/space_settings.rs` `a_desk_that_joins_takes_the_spaces_values_and_one_that_leaves_keeps_them` | — |
| A value is only what its check writes, the name is never cleared, nothing rides along; a server's record of a desktop's key, set or cleared, is no record and never wins a fold | `hotline-room/src/members/tests.rs` `a_space_settings_record_holds_one_checked_value_and_its_signer_is_by_kind` | — |
| A server signs only its four, refuses the rest by its handler and alone, offers only its four at first run, and its change persists and spreads with no desktop | `remote/tests/space_settings.rs` `a_server_signs_only_its_four_settings_and_spreads_them_with_no_desktop` | — |
| The list a phone is served holds no setting the Space keeps, whichever desk signed it, so an older phone app that takes only desktops' records still reads it; the Relay choice and communications switch are still in it | `remote/tests/space_settings.rs` `the_list_a_phone_is_served_holds_no_setting_a_server_signed` | — |
| A server's record of a desktop's key is refused where it arrives | `remote/tests/space_settings.rs` `a_servers_record_of_a_desktops_setting_is_refused_where_it_arrives` | — |
| A removed desk's kept values stand against anything it signs later, at any counter; they fall back when compromised; the same records and value whichever it heard first, the later change or the removal, or both in one batch | `hotline-room/src/members/tests.rs` `a_removed_desks_settings_stand_while_kept_and_a_compromised_desks_fall_back` | — |
| A compromised desk's name is signed again by the desk that removes it | `remote/tests/space_settings.rs` `a_compromised_desks_name_is_signed_again_by_the_desk_that_removes_it` | — |
| Changes do not grow the list; setting records have room apart from the 1,024 | `hotline-room/src/members/tests.rs` `a_desks_later_change_replaces_its_earlier_record_and_the_list_does_not_grow`, `a_full_space_admits_no_more_and_a_full_list_still_takes_a_removal` | — |
| Whatever removals name, a desk's changes to one setting are at most two records, and desks that heard them in any order hold the same ones | `hotline-room/src/members/tests.rs` `what_removals_keep_of_a_desk_is_one_change_a_setting_in_every_order` | — |
| A list sent in frames sends its settings after its removals | `remote/link/membership.rs` `a_long_list_sends_its_settings_after_every_removal` | — |
| A full list refuses a new change and keeps the one it would have replaced | `hotline-room/src/members/tests.rs` `a_full_settings_room_keeps_the_change_it_would_have_replaced` | — |
| A change behind a leapt counter is refused with a sentence that says to wait | `remote/tests/space_settings.rs` `a_change_behind_a_leapt_counter_says_to_wait_and_signs_nothing` | — |
| The settings' room counts the desks in the Space now; a removed desk's records leave room for the desk that replaces it | `hotline-room/src/members/tests.rs` `the_settings_room_counts_the_desks_in_the_space_now` | — |
| A counter is bounded by time and cannot overflow; desks that were on, off, join late, hear changes split or in one batch, or hear a removal first take the same winner and hold the same records | `hotline-room/src/members/tests.rs` `a_space_setting_counter_is_bounded_by_time_and_every_desk_catches_up` | — |
| About one change a second, ten at once; a repeat signs nothing | `remote/tests/space_settings.rs` `changes_are_limited_to_a_burst_and_repeats_sign_nothing` | — |
| A phone may take itself, and nobody else, out of its Space. Default: any phone the Space holds may, at a desktop of it. Grant source: its own admission in the list, rechecked at the command. Enforced in `Phone::leave_space` (kind, admission, Space id, a desktop that signs); the key is the channel's, never a parameter. Residual risk: whoever holds the unlocked phone can take it out, which only withdraws access; what its key opens is ended and saved before the answer, while a session already open lasts half a second more; a phone that forced its leave stays listed until a desktop hears of it | `remote/tests/space_members.rs` `a_phone_that_leaves_is_answered_then_cut_off_everywhere_and_history_says_it_left`, `only_the_spaces_own_phone_at_a_desktop_can_ask_to_leave`, `a_leave_a_desk_stores_but_cannot_finish_saving_says_it_stands_and_stops_the_desk` | — |
| Only a phone the Space holds (or a desktop of it) changes it, by `settings.update`, `spaces.rename` or the name card; a standalone phone, a grant from before kinds and a companion do not, the card waits, the hello says which; a phone let go is refused on its open seat | `remote/tests/space_settings.rs` `only_a_phone_the_space_holds_changes_it_and_the_name_card_is_checked_the_same` | — |
| A yes on a call is checked as the seat on the call | `remote/tests/space_settings.rs` `a_yes_on_a_call_from_a_seat_the_space_does_not_hold_saves_no_name` | — |
| A call's seat is the one on its connection: a duplicate start from another device is refused and changes nothing, a call nobody is on is no one's, and a call resumed on a new socket is that socket's | `wire/tests/owner_handler.rs` `voice_is_owner_only_through_the_real_handler`, `a_call_subscription_cannot_resume_another_devices_transport` | — |
| A change for a seat is judged by the list it is committed into: a device let go before the commit signs nothing in, nor one let go between the first check and the commit, through its own open socket | `hotline-room/src/members/tests.rs` `a_change_checked_at_commit_is_judged_by_the_list_it_is_committed_into`; `remote/tests/space_settings.rs` `a_phone_let_go_between_the_check_and_the_commit_changes_nothing` | — |
| A restore whose rebuild fails removes nothing by the file's shorter keep period; once the copy is rebuilt, only what the Space's period lets go goes | `remote/tests/space_settings.rs` `a_restore_whose_rebuild_fails_removes_nothing_until_the_copy_is_the_spaces` | — |
| A tidy that runs after a change is in the list and before the room follows it goes by the change | `remote/tests/space_settings.rs` `a_tidy_between_a_change_and_its_follow_goes_by_the_change` | — |
| Overlapping followers leave the room at the list's newest value with no further sync | `remote/tests/space_settings.rs` `overlapping_followers_leave_the_room_at_the_lists_newest_value` | — |
| An offline restore from an earlier epoch, and from before the Space, rolls back no snapshot, record or counter, offers nothing again, and the desk opens on the Space's current values | `remote/tests/space_settings.rs` `an_offline_restore_rolls_back_no_snapshot_counter_or_record_and_offers_nothing_again` | — |
| A file from an older build that carried the snapshot, or lines at the Space's ids under another kind, change nothing; this desk keeps its first-offer record | `backup/tests.rs` `a_restore_keeps_this_desks_space_snapshot_and_its_first_offer_whatever_the_file_carried` | — |
| The first run offers each desk's own values once and desks settle on one each | `remote/tests/space_settings.rs` `desks_offer_their_own_values_once_and_settle_on_one_each` | — |

**Limits, stated for the person.**

- Any desktop of the Space can set all seven for every desk, and any
  server the four. The sharpest are `inboxKeepDays` and `archiveAfterDays`
  at 1, a desktop's alone: a hostile desktop member can tidy closed
  messages and archive quiet teammates sooner on every desk, and nothing
  more through them.
- Two desks that change one setting at the same moment settle on one of
  the two values by record id, which the person cannot predict.
- A removal keeps what its signer held: one signed without having heard
  the removed desk's latest change keeps the earlier one, and the latest
  change holds nothing.
- A counter counts changes, so an honest one is nowhere near any clock. A
  member that makes its counter leap toward the time can be answered only
  once the answering desk's own clock passes it: five minutes at most where
  the clocks agree. Until then that desk's change is refused with "Another
  desk's change is ahead of this desk's clock. Try again in a few minutes."
  A hostile member that leaps again and again holds the setting until it is
  removed as compromised, which drops its changes at once; an ordinary
  removal keeps the last one, so the wait applies once more. A desk whose
  clock is further behind refuses the leapt change, and is offered it again
  when its link next opens or the list next changes.
- Two desks that remove a third at the same moment, each having heard a
  different latest change of it, keep neither: that setting goes back as
  below. So does one a removed desk disowns by signing its own removal that
  keeps nothing, if a desk that has not heard it was removed passes that on.
- A list too long for one frame is followed frame by frame, so a value a
  removal keeps can read as its fallback between two of them.
- Removing a desk as lost or compromised drops everything it set. A
  retention period or an archive period it had made longer goes back to the
  newest one another desk set, or the default, and the next sweep goes by
  that. Check both after such a removal.
- `personName` is told to every teammate, so a server of the Space, which
  may set it, can put a short line of its own into what teammates on every
  desk read.
- The room copy is rebuilt as a desk opens from the member list it holds.
  If the room cannot be written then, the desk opens anyway and says so in
  its log; closed items and quiet teammates wait for the copy, and every
  later sweep and change tries it again.
- A desk under the version floor (an earlier 0.53 beta) cannot read these
  records and is asked to update; it does not link meanwhile.

## Remote admission behind a tunnel (BRO-163)

- **Default and grant source:** the same admission rules cover desktop and
  served listeners. Device identity comes only from a completed Noise handshake
  against a paired public key. Pairing attempts remain in the pending pool and
  require an explicit, unexpired, single-use invitation.
- **Enforcement:** `remote/admission.rs` owns pending rotation, atomic promotion,
  device budgets and final-owner cleanup. `remote/server.rs` keeps the same
  permit across TLS, HTTP and spawned WebSocket tasks. Revocation retains the
  wire's cleanup path for subscriptions and pending commands. The socket
  reader observes silence and cancellation while global commands wait;
  only a seat that exceeds the write deadline selects zero TCP linger, so
  its queued bytes are discarded on close before admission is released.
  The writer belongs to the seat future, including when that future is dropped;
  abortive close consumes the transport without yielding. Ordinary WebSocket and HTTP
  closes retain normal drain behavior.
  No forwarding
  header can manufacture a separate budget or device identity.
- **Tests:** `remote::admission::tests` covers global and per-device bounds,
  IPv4-mapped peers, eviction/promotion races, final-owner release and expired
  admission. `remote::tests::admission` drives disposable TLS listeners
  through a local TLS-terminating proxy, exercising repeated anonymous pool
  saturation, paired reconnects, surviving sessions, HTTP keepalive, stalled
  Noise, raw TCP and multiple devices sharing one proxy IP. The existing remote
  suite covers pairing, roles, viewer sockets and revocation.
  `wire/tests/concurrency.rs` proves silence expiry during a pending global
  command and desktop work surviving disconnect;
  `remote/tests/phone.rs` `a_seat_that_stops_reading_is_closed_once_a_frame_waits_past_the_bound`
  proves the stalled connection ends in a TCP reset;
  `a_stalled_seat_resets_tcp_before_releasing_admission` proves the desk's
  end of that connection is closed by the time admission reaches zero.
  `wire/tests/phone_pressure.rs` `dropping_a_seat_drops_its_blocked_writer_before_returning`
  proves cancellation leaves no detached writer sending after its seat ends;
  `a_revoked_seat_drains_tcp_instead_of_resetting_it` in the same file proves
  ordinary revocation drains without a reset.
- **Testing limits:** the proxy harness uses one upstream TLS connection per
  client. It does not reproduce Cloudflare's upstream connection pooling,
  production latency or flood defenses. Controlled Cloudflare staging and
  physical-device validation remain deployment checks; do not saturate the
  production desk. This is bounded admission, not protection against an
  unbounded connection flood.


## A desktop's public address (BRO-265)

- **Default and grant source:** none. An owner or the local desk may keep one
  https origin in Settings › Connection for a tunnel, reverse proxy or forwarded
  port. It grants nothing: it is only advertised, while Remote is on, in the
  hello (after the computer's own addresses, and named `publicEndpoint`) and
  in the pairing QR as `x`, a fallback after the network address `u`. A phone
  away from home can pair through it, but only with the same two-minute,
  single-use invitation it would claim beside the desk.
- **Enforcement:** `Remote::set_public_url` accepts only a bare https origin
  (no path, credentials, query or fragment); a served desk refuses it, since
  its `--public-url` is fixed at start. Changing it restarts nothing and
  disconnects no one. Sessions through it are the same sealed v2 sessions, so a
  TLS-terminating proxy cannot read, forge or redirect them; the desk's
  self-signed TLS stays as it is and the proxy must accept it.
- **Tests:** `remote::tests::addresses::a_public_address_is_advertised_after_this_computers_own_and_never_replaces_the_pairing_address`
  covers the order, the QR, validation, persistence and clearing;
  `remote::tests::addresses::a_phone_away_from_home_pairs_through_the_public_address_and_sees_itself_and_the_desk`
  pairs and connects through a tunnel at the QR's `x` with the own address unreachable;
  `wire::tests::remote_controls_are_denied_to_companions` covers the seat.
- **Residual risk:** everything in "Remote admission behind a tunnel" applies:
  every visitor arrives from the proxy's address and shares its pending
  budget, so a public address needs edge rate rules. The address itself is in
  every paired phone and is not a secret.


## Backups and restore

- **Default and grant source:** no new teammate capability. A backup is made
  and a restore started only by the person: Settings › Backup on this
  computer's desk, or `hotline backup` and `hotline restore` as the account
  the desk runs as.
- **Enforcement:** `backup.create`, `backup.inspect` and `backup.status` are
  refused for every seat but the desk's own (`Seat::permits`), owners'
  devices included, because each names a file on the desk's disk; there is
  no restore command on the wire, only the main window's shell command and
  the CLI. A backup is an allowlist of the room's parts and leaves out the
  vault, the file store, Remote's identities and devices, the desk browser's
  storage, `credential`, `desk_link` and cookie records, and tool sources'
  launch values; a restore drops those records from an archive again and
  keeps this desk's. Every archive is checked whole before the room is
  touched (format and version, plain files only, names, duplicates, size and
  ratio limits, every size and SHA-256 against its manifest). A file whose
  digest this desk did not record when it wrote it is restored as data:
  each record rebuilt from the fields its kind keeps (unknown fields and
  kinds stay out), every teammate on Hotline Agent in its own default
  workspace under a fresh id, with no secret grant, granted folder,
  computer, mode or background work; schedules ended; stdio tool sources
  left out; inbound muted; search, spending and model settings at their
  defaults and this desk's own link-preview and models.dev settings kept;
  this desk's cookie shares and imports left out, the file's cookie cards
  expired and its sign-in cards without `keptUntil`; the person's lines
  without attachments, whose paths Retry would open; inbox items whose id
  or file names are paths left out. An item's held files are kept under its
  id made one plain name, and only a plain file name is held, read or
  served, whoever wrote the record. The desk then opens held
  (`backups/held.json`): nothing restored starts a turn by itself (start-up
  recovery, job deliveries, schedules, expired asks, the idle sweep and its
  login clean-up, the pick-up after a turn, anything crossing a linked desk,
  the roster, link previews) until the person
  presses Release (`backup.release`, desk seat only) or runs
  `hotline restore --release`; a message the person sends runs as ever.
  The swap at start re-checks what it finds, never trusts `.restore/`, and
  puts back what it moved before throwing a plan away. Putting back is
  repeatable from any step and never goes forward once begun
  (`.restore/undoing`); what came in is moved out of the room only while
  every part of the room's own is provably in `outgoing` (after `moved-out`,
  before `taken-back`), no rename lands on a name already taken, and the
  restore's folder is removed only once nothing of the room is left in it
  (otherwise it is kept as `.restore-kept-<time>`). The backup of the desk a
  restore makes first is refused when any part of the room cannot be read,
  so a restore never removes what that backup does not hold; a backup the
  person makes names what it could not read in `leftOut`.
- **Tests:** the regression-matrix row above.
- **Residual risk:** the file is not encrypted: it holds conversations and
  files, including anything secret a person pasted into one, and a workspace
  file a teammate saved a key in. A changed file not made here still brings
  data a teammate reads once messaged: skills, workspace files (hook and MCP
  files a harness reads once the person picks one again; an executable in
  `.hotline-home/.local/bin` first on the confined shell's `PATH`, inside
  the wall), conversations. A desk's own older backup restores grants and
  ids taken away since, by design, and with its ids what this desk keeps
  for them. `backups/made-here.json` and `held.json` are only as strong as
  the data folder: a teammate with whole-machine reach, or any teammate on
  an ACP harness, can write them, as it can already rewrite `room.jsonl`;
  no file and no confined teammate can. [backup.md](backup.md) has the
  format, the rules and the threats.

## Desktop clients and owner parity (BRO-145)

- **Default and old records:** Remote remains opt-in. Explicit pairing creates
  the requested owner or companion grant; missing roles still mean owner.
  Owners, including existing phone owners, now have the local desk command
  and subscription set. Companions retain their allowlist and transcript limits.
- **Grant source:** a two-minute, single-use invitation from an operator. QR,
  JSON and link carry the same invitation. The client saves a device key and
  pinned desk key in SecretStore before consuming it; the registry contains
  only desk ID, name, URL and public key.
- **Enforcement:** `remote::client` requires HTTPS and completes Noise IK
  against the saved pin before accepting application data. TLS certificates
  can rotate: TLS signatures are verified, while Noise supplies desk identity.
  `Seat::permits` and `permits_sub` admit owners and refuse companion admin
  before dispatch. Revocation still cancels live remote calls and sockets,
  and a change a device's wire took and is still finishing after that wire
  closed; only `remote.configure`, which ends every pairing itself, is not
  tied to the pairing. A taken change runs under the seat and the checks it
  was taken with.
  Remote output remains bounded; owner frames may be up to 32 MiB.
- **Tests:** `rust_client_pairs_pins_and_recovers_subscriptions_without_replaying_commands`
  and `rust_client_companion_cannot_change_settings_or_subscribe_to_room`
  exercise real TLS/Noise and the handler. The CLI pairing integration test
  uses a disposable `hotline serve --store file` and verifies JSON, link,
  successful claim, single use and process lifetime.
- **Residual risk:** an owner can administer the service account's files,
  credentials and grants, just like the local desk. Protect owner device keys
  accordingly. Network failure cannot prove whether an interrupted mutation
  completed; the client never automatically resends it. Pairing links are
  secrets until consumed or expired. Physical laptop/phone and proxy QA are
  separate from these disposable network harnesses.

### Authenticated device rejection

- **Default and grant source:** this grants no access. Unknown and revoked keys
  receive the same refusal only after a valid Noise IK message 1 proves knowledge
  of this desk's public key and possession of the device key. Invalid handshakes,
  mismatched viewer bindings and failed pairing claims still close silently.
- **Enforcement:** the refusal is the encrypted message 2 payload
  `{"error":"device_not_authorized"}`. The client classifies it as `Revoked`
  only after Noise verifies it against the pinned desk identity, then stops
  reconnecting until the caller pairs again. TLS failures, timeout, reset,
  unauthenticated closure and unsealed error bytes remain `Unreachable`.
  Live revocation still closes the old session immediately; its reconnect learns
  the authenticated refusal. This also covers a device revoked while offline.
- **Reasoning and residual risk:** the only disclosure is “this desk exists and
  rejects your key,” to a party that already holds the desk's public key. A
  scanner without that key receives nothing new. No grant, role or room content
  is disclosed; unknown and previously revoked keys are indistinguishable.
  Someone on the network path can still cause unreachability, but cannot forge
  revocation without the desk's private key. Existing handshake limits apply.
- **Tests:** `explicit_pairing_is_atomic_and_only_owners_have_desk_authority`
  verifies encrypted unknown/revoked refusals and silence for a wrong desk key.
  `rust_client_reports_revoked_only_after_a_pinned_authenticated_rejection`
  covers live/offline revocation and a wrong pin; `rust_client_does_not_trust_a_close_or_an_unsealed_rejection`
  covers unauthenticated closure and a forged refusal over TLS/WebSocket.

### The relay grant role (ADR 0006)

- **Default and grant source:** no grant changes role, and nothing is a relay
  grant until the person at a served desk's terminal runs `hotline pair
  --relay` (or `remote.pairing` with role `relay` from an owner seat) and a
  claim declaring `purpose:"relay"` takes it. A desktop's own Remote never
  invites a relay, because it never hosts one.
- **Enforcement:** the role table `Purpose::admits` in `remote/server.rs`
  runs after Noise message 1 authenticates the key and before any seat, wire
  or relay registration: `/v2` and `/v2/computer/…` admit owner and
  companion, `/v2/relay` and `/v2/relay/accept` admit owner and relay. The
  relay's `/v2/link` answers a relay key `role_not_permitted` too.
  `Seat::for_phone` takes a `WireRole`, which has no relay, so a seat cannot
  be made for one. `claim_v2` checks the claim's purpose against the
  window's role after the secret, refusing a mismatch without consuming the
  window. Relay grants live in `remote.json`'s `relayGrants`, which an older
  reader ignores; the sixteen-device limit counts both lists, and a key is in
  one list at most. Revocation is the grant's lease, as for any device.
  `Purpose::of` answers a door only when the server runs its capability:
  a relay-only server has no `/v2`, `/v2/computer/…` or `/v2/link` at all,
  and its Remote holds no room (`agents` is `None`), so nothing it answers
  can reach one; its pairing makes relay grants only.
  (`remote.become_relay` was removed in the Spaces simplification; relay
  servers are paired directly as relay grants.) A desktop
  keeps a server paired as a relay in `relays.json`, never `desks.json`, so
  an older window neither lists it as a desk nor dials its `/v2`; a
  `role_not_permitted` answer is `OpenError::NotPermitted`, which never
  marks a pairing revoked.
- **Tests:** the four relay rows of the regression matrix, from the role
  and its doors through the end-to-end harness `hotline-cli/tests/relay.rs`.
- **Residual risk:** a relay grant may stand in for any desk id, as an owner
  may (ADR 0002): denial of service at worst, since visitors pin the desk's
  key. An older build that saves `remote.json` drops relay grants, which
  fails closed. An old phone shown a relay's code learns only that its claim
  failed.

### Loopback bridge, server files and laptop cookies

- **Default and grant source:** no new teammate capability. The loopback bridge
  has a fresh token and binds only `127.0.0.1`; its caller retains the paired
  device's owner or companion role. File administration and cookie push require
  owner or local desk authority through the same command gate.
- **Enforcement:** the bridge authenticates each local upgrade and forwards over
  Noise. Viewer handshakes bind the persona; bearer credentials stay server-side.
  Each wire socket owns its upload handles. Chunks enforce offsets and size;
  finish publishes without overwriting, and dropping the socket removes staged
  files. A filename upload is confined to a fresh directory below the desk's
  `uploads`; exactly one of filename or server path is accepted. Separators and
  traversal are refused before creation. Cancel/disconnect removes the staging
  directory; finish retains the complete file for attachments.
  Browse/download use server paths under the service account's authority.
  Cookie push validates the selected domains and drops expired cookies before
  starting a computer, bypasses server browser discovery, and records only source
  metadata and site counts. These commands are not teammate tools.
- **Tests:** `bridge_authenticates_locally_and_forwards_files_under_the_remote_seat`
  proves local-token refusal, companion refusal, upload ownership, round-trip
  bytes and disconnect cleanup. `bridge_viewer_preserves_binary_frames_and_takeover_without_exporting_the_bearer`
  proves viewer forwarding and revoke. `cookie_push_is_operator_only_through_the_real_handler`
  proves the seat gate; `laptop_cookies_reach_the_computer_but_never_the_room_or_tape`
  proves computer delivery and absence of cookie values from transcripts.
- **Residual risk:** an owner can read the service account's files and fill its
  disk; these are operator capabilities, not workspace-confined agent tools.
  Local processes that steal the bridge token acquire that device's authority.
  Revocation/disconnect is not rollback of files already published or cookies
  already delivered. An abrupt server process crash may leave staged temporary
  files for the operator to remove.

### Files over the sealed computer viewer

- **Default and grant source:** paired owners and companions that can open a
  teammate's viewer can operate on that computer's home, just as they can through
  its desktop. These are viewer requests, not teammate tools or owner-only
  desk-host `files.*` commands. No viewer-supplied host, port or bearer is used.
- **Enforcement:** the existing sealed handshake binds the device, viewer purpose
  and persona before opening the upstream connection. The desk intercepts only
  the six file operations, resolves the running computer's port and bearer, and
  uses authenticated HTTP with no redirects. The computer's file handlers enforce
  home confinement. Viewer List/Download paths go unchecked on the desk side to
  the computer's `/files` and `/files/download` endpoints; the computer confines
  them to home. Only uploads are checked desk-side by `destination()`.
  Responses omit upstream error bodies and credentials.
  Revocation closes the viewer and aborts its file worker. Upload handles and
  spools belong to that connection; chunks enforce offsets and decoded size.
  Publishing requires the computer's advertised atomic create-only operation:
  a listing preflight alone cannot prevent a competing writer from losing data.
  Computers without that capability refuse uploads rather than overwrite.
- **Tests:** `remote/tests/viewer_file.rs`
  `sealed_viewer_files_are_chunked_private_and_connection_scoped` enters the real
  bridge and sealed handler against a disposable HTTP computer. It proves file
  round trips, a single streamed download, bearer confinement, denied paths,
  foreign handles, conflicting uploads and cleanup on cancel, close and revoke.
  `sealed_viewer_files_reject_legacy_overwrite_and_keep_controls_responsive`
  proves companion computer access, safe refusal of legacy uploads and responsive
  viewer controls. Existing sealed viewer tests cover unpaired devices and
  mismatched purpose/persona bindings.
- **Residual risk:** the computer remains responsible for its filesystem boundary
  and atomic publication. A paired viewer can fill available disk space; queues,
  handles and chunk memory are bounded, total transferred bytes are not. Published
  files and already-dispatched HTTP requests are not rolled back by disconnect or
  revocation. Process crashes can leave desk-side temporary spools behind.

### Single-use loopback viewer tokens (BRO-148)

- **Default and grant source:** the trusted shell calls
  `Bridge::viewer_token(persona_id, viewer)` to mint an in-memory viewer
  capability for one of the persona's screens, its computer or its browser
  (task-390). It expires 30 seconds after minting and grants one WebSocket
  upgrade for that persona's screen, under the bridge's existing
  paired-device authority.
- **Enforcement:** only `/computer/<that persona>/ws`, or
  `/browser/<that persona>/ws` for a browser token, accepts it (a computer
  token never opens the browser, nor the reverse), carried as
  `Sec-WebSocket-Protocol: hotline-viewer.<token>`. The bridge echoes the selected
  protocol. The token is never accepted on `/ws`, another persona, another bridge,
  or through the query string. Validation and consumption share one mutex, so
  racing upgrades have one winner. Expired entries are pruned on mint/redemption;
  dropping the bridge cancels sockets and discards its tokens. A reconnect needs
  a fresh capability even if the remote computer was unavailable. Thirty seconds
  limits redemption, not the lifetime of an already-open viewer; the existing
  paired-device revocation still closes that viewer.
- **Shell boundary:** `hotline-app/build.rs` declares every registered app
  command in Tauri's `AppManifest`. Without it, app commands bypass Tauri's
  capability checks even if core and plugin permissions are window-scoped.
  Only the trusted `main` window receives the `main-commands` permission set.
  The bundled `computer-*` viewer windows receive exactly `desk_viewer_token`,
  `transfer_begin`, `transfer_write` and `transfer_end`: reconnect with a fresh
  token and save downloaded bytes. They cannot call `desk_list` (which exposes
  owner bridge tokens), pair or forget desks, read laptop files or cookies, or
  administer updates. They receive no core or plugin permissions and no remote
  origins are granted access. The main window supplies the native viewer title
  at creation; native window-manager close needs no JavaScript IPC permission.
- **Compatibility:** `/computer/<persona>/ws` refuses owner `?token=` credentials;
  only `/ws` accepts the owner token. Shell and bridge ship together, so no
  mixed-version fallback is needed. Mixed query/protocol credentials and
  multiple viewer protocols are refused without falling back to owner authority.
- **Tests:** `remote/tests/viewer_token.rs` enters the real loopback upgrade
  handler and proves route/persona/bridge isolation, single use, concurrent
  redemption, protocol echo, a fresh reconnect, owner-query refusal and expiry
  after 30 seconds.
  `bridge_viewer_preserves_binary_frames_and_takeover_without_exporting_the_bearer`
  covers viewer-token forwarding and remote revocation.
  `hotline-app/tests/window_capabilities.rs` uses Tauri's real IPC dispatcher
  with the shipping generated ACL to prove main-command access, the viewer's
  four-command limit, denied plugin access, that only the main window may
  register, unregister and unregister all global shortcuts (and may not ask
  which are registered), and refusal from unrelated windows and remote
  origins. It also keeps both platform handler lists, the manifest
  and the main permission set synchronized.
- **Residual risk:** a stolen unspent token can win the upgrade race for its one
  persona and access that computer's screen, controls and files. The header can
  appear in handshake logs; the secret is narrower and short-lived, not invisible.
  The viewer's allowed shell calls can request another token for a known desk
  and persona and start downloads; this is a boundary against owner desk and
  shell administration, not isolation between computer viewers. Download handles
  are process-wide random ids, not window-bound. A compromised main window or
  local process that steals its owner token still has owner authority.


### Voice calls

`voice.*` commands and `{"call":"id"}` subscriptions are restricted to the local
desk and owner seats in `wire::Seat`; companions receive `forbidden`. The hidden
historical `voice-dispatcher` tape is also refused to a companion, subscribed
to or paged (`{"tape"}`, `{"threadId"}` on a DM, `tape.page`, `thread.page`,
one rule for all four), under any spelling a disk would open as it: a
companion opens only a tape whose name a teammate's id could be (ASCII
letters, digits, `-` and `_`), checked against the dispatcher's without case,
so `Voice-Dispatcher` on a case-insensitive disk, `voice-dispatcher.` or an
8.3 short name on Windows, and `.` or `..` are refused. A teammate on a
linked desk has no tape here, so its node-qualified `deskId/personaId` names
nothing a companion reads and its `/` is refused like any other
(`wire/tests/seats.rs`
`a_companion_cannot_reach_the_dispatcher_tape_by_another_spelling`,
`a_companion_pages_no_tape_it_could_not_subscribe_to`).
New calls never write it. No microphone audio is stored: calls keep only
transcriptions, spoken text and tool events.

`voice.text` is an additive finalized-transcript input on an explicitly
negotiated text call; omitted input mode retains audio. The same socket-bound
call cancellation, monotonically increasing sequence and pending-turn gate
apply. There is no remote transcription request or STT reservation for text,
and it adds no permission, grant or caller-controlled origin.

Without a lead, the fallback assistant executes bounded named operations in
`voice::dispatcher::Context` through typed room methods, never the wire command
table. It cannot answer permission/human/passkey cards, edit policies, read
arbitrary files, or change credentials. Its text handoffs retain the teammate's
existing permissions and approval gates. With a lead, the desk uses that
teammate's own call thread and the lead-call grant described below.
Disconnect/revocation cancels the call's authority to dispatch further actions,
while already accepted teammate work continues. Clip queues are bounded; an
out-of-date subscriber is disconnected instead of losing audio silently.

Only a context created for a new heard utterance can invoke action commands.
Narration has no tools. Conversation tails, history, and narrated replies are
escaped untrusted blocks; this is a prompt boundary, not a guarantee against
model misinterpretation. The core caps handoffs at three per utterance and
rejects attachments and reply targets. Startup is asynchronous, with a bounded
wait, and a queued acknowledgement never establishes successful delivery.

Voice-created schedules are agent-origin jobs (`operatorCreated: false`), require
the live background-work grant under the ordinary schedule mutation lock, and
are checked again before firing. The dispatcher refuses loops, intervals, quiet
jobs, and cancellation of jobs created outside this call. The trusted voice
origin is an internal task scope; wire parameters cannot set it. Reply provenance
is retained in the opaque user event ID so only voice handoffs can rewrite an
out-of-call push: a reply too long to say is summarised for its push only when
a voice handoff asked for it, and a typed prompt's reply is pushed as written.
A held call sends normal pushes.

Proofs: `voice::room::tests::voice_schedules_require_a_grant_and_cannot_escape_the_call_scope`,
`a_heard_turn_can_queue_only_three_handoffs_without_waiting_for_startup`,
`session::tests::voice::a_long_reply_is_summarised_for_its_push_only_when_a_voice_handoff_asked_for_it`,
`short_voice_handoff_replies_keep_their_text_without_an_extra_model`,
`wire::tests::voice_is_owner_only_through_the_real_handler`, the voice
state-machine text/sequence/cancellation/accounting tests,
`voice::room::dispatcher::tests`, and the WebSocket scripted client
in `crates/hotline-core/tests/voice.rs`. The speech/ledger tests cover provider
errors, fallback and persistent budget failures. Live provider latency is a
separate measurement; fake-provider test timings are not a production guarantee.

## Posting to the chat from any thread (ADR 0008)

`post_to_chat(text, wake?)` is one of Hotline's own tools: it writes one
message, as the teammate, into the teammate's own chat, stamped with the
thread it came from.

- **Default and old records:** nothing new is stored and nothing is granted
  per teammate. The tool is on the desk's MCP server and among Hotline
  Agent's in-process tools in every session but a subagent run's, because an
  ACP child's tool list is fixed when its session starts; what may post is
  decided per call. It replaced `tell_person`, which only a quiet run on
  Hotline Agent was handed, for its one turn; a quiet job, on either driver,
  is heard through it.
- **Grant source:** the thread's kind, read by the handler. A work thread, a
  pair (into the target's own chat) and a job's thread (stamped with the
  job) may post, and so may the DM's quiet turn: one the inbox woke while the
  teammate was idle (`Wired::quiet`), until the person's own line is steered
  into it, unstamped, as an ordinary message in the chat. Refused: the DM's
  own turn ("your reply is already the chat"), and a quiet one once the
  person has spoken into it; a subagent run, which reports to the teammate that launched it; a call that lands while no turn of its thread is in flight; a
  second post in a turn, and so a second wake; `wake` from the DM itself; any
  argument but `text` and `wake`, so no other teammate's chat can be named;
  and a revoked lease. A voice front's `post_to_chat` is the call's own
  (`hotline-voice/src/front_tools.rs`), under the teammate's current lease.
- **Enforcement:** `TeammateTools::call` checks the session's capability
  lease first, as for every tool, and refuses a run `post_to_chat`,
  `send_file` and `generate_image` by name. A job's file, and a quiet DM
  turn's (`session/files.rs`), takes the turn's one post through the same
  `Room::take_post` that `post_to_chat` does, and `Room::may_send` refuses a
  file or image before it is fetched once that turn has posted. The DM's
  turn is quiet only when the inbox started it (`inbox/heard.rs`): its idle
  wake, the pick-up, or a mid-turn notice its driver did not take, which is
  queued marked quiet and begins the idle wake's quiet turn (`dm.rs`), so a
  notice alone never makes a turn loud; its `Posting.quiet` is set as the turn opens and cleared by
  `Room::steer_waiting` when a line other than an inbox notice joins it, and
  the DM's witness writes the agent's words as thinking only while it is set,
  so the gate and what the person reads are one fact.
  `Room::post_to_chat` (`session/post.rs`) applies the rest against the
  `Posting` the turn opened: `Room::open_posting` is held by the DM's turn,
  by `Threads::turn` for work threads, runs and jobs (with the job, which
  stamps its posts), and by a pair's exchange turn, and is dropped when the
  turn ends. The text is
  clipped to 2,000 characters and written through `Room::post`, the chat's
  one door; a write that fails gives the turn its post back. `wake` brings
  the DM up, posts into its chapter and queues one line on the DM carrying
  the posts, fenced as data (`hotline_posted`, `post::posted_since`) under
  where each came from, and a line saying the last is that thread's report,
  not an order, and, for a work thread a colleague's item opened, that what
  it asks is the colleague's (`Room::woken_by`); the posts a live DM is
  handed before the person's next line are fenced the same way. The DM's
  reply is what the person hears.
- **Tests:** the `post_to_chat` row of the matrix: every refusal through the
  real handler on both drivers, Hotline Agent in process and ACP through a
  real child over the served endpoint, and the posts that land read off the
  wire.
- **Residual risk:** a teammate on a long work thread can post once a turn,
  every turn, and each post pushes like a reply; a `wake` costs a DM turn. An
  ACP harness's own subagents share their parent's MCP server and the handler
  cannot tell them apart, so a post from one is the parent thread's and
  counts as its one. A run on an ACP child is refused by the same handler,
  but nothing starts one yet (voice's work tool will), so the run refusal is
  proved in process only. An agent learns a job is quiet from the
  word `quiet` on its line, so its model may say it is staying silent: those
  words land on the job's thread, never in the chat.

## What a teammate says of its work (epic-42)

`activity(type, message?)` and `outcome(type, message, state?, id?, ended?)`
are two of Hotline's own tools. Each writes one line, as the teammate, on the
thread the call was made in: what it is on, drawn beside its mark, and what a
turn left behind, drawn under its reply. They reach nothing outside that
teammate's own threads.

- **Default and old records:** nothing is granted per teammate and nothing
  new is stored on a persona. The tools are on the desk's MCP server and among
  Hotline Agent's in-process tools in every session but a subagent run's and a
  voice front's. A tape written before them has no such lines and draws as it
  did; a client that does not know the kinds skips them.
- **Grant source:** none: the teammate's own session. A subagent run is refused
  both by name (`RUN_TOOLS`), because it reports to the teammate that launched
  it and draws nothing; a voice front has neither (`FRONT_TOOLS`).
- **Enforcement:** `TeammateTools::answer` checks the session's capability
  lease first, as for every tool, then `Room::declare_activity` and
  `Room::declare_outcome` (`session/declared.rs`) write through `Threads::write`
  to the thread the tools were made for, never one named in the arguments.
  `outcome`'s `id` closes an open outcome only on that thread or the same
  teammate's main conversation; an `id` on a colleague's thread is never
  looked for. Words are bounded (80 characters for an activity, 120 for an
  outcome, 64 for an id), and the desk adds none of its own.
- **Tests:** `tests/mcp/outcomes.rs`
  `hotline_agent_says_what_it_is_on_and_what_it_left`,
  `an_acp_child_says_what_it_is_on_and_what_it_left`,
  `hotline_agent_closes_an_open_outcome_by_its_id`,
  `an_acp_child_closes_an_open_outcome_by_its_id`, through the real handler on
  both drivers, read off the wire and from disk; `session/tests/runs.rs`
  `a_runs_tools_read_the_conversation_and_die_with_the_teammates_session`
  refuses a run both.
- **Residual risk:** the words are the model's. A teammate can say it sent
  something it did not, or leave a failure out: the outcome line is a receipt
  in the teammate's words, and the path one press away is the check on it. An
  `ended` or rewritten outcome replaces the line by id, so the earlier words
  are on disk but no longer drawn.

## A teammate's face

`face_options(style?)` and `make_face(style, parts?, colors?, seed?)` are two
of Hotline's own tools. A teammate draws its own picture from one of
DiceBear's styles, on the desk: the core renders the SVG DiceBear writes from
an embedded style definition and rasterises it with resvg. Neither tool reads
a file, starts a process or makes a network call; the style definitions are
compiled into the binary and resvg is given no way to load an image a
drawing might name. `make_face` writes one thing, the teammate's own picture,
which `set_avatar` already lets it write, with that picture's eyes-shut pose
beside it when the style blinks: drawn from the same recipe by the same
renderer, with DiceBear's blink held still, and removed with the picture.

- **Default and old records:** nothing is granted per teammate. The tools are
  on the desk's MCP server and among Hotline Agent's in-process tools in the
  teammate's main conversation, its work threads, its call threads and its
  jobs. An `Avatar` written before faces has no `recipe` and reads as it did.
- **Grant source:** none: the teammate's own session. A subagent run has
  neither (`RUN_TOOLS`), because it reports to the teammate that launched it;
  a voice front has neither (`FRONT_TOOLS`).
- **Setup:** `avatar.generate`, the owner's setup command, draws a face at
  once from the teammate's id and bubble colour, on the desk, and does
  nothing more: it makes no job and starts no turn, so no model sees or
  spends anything on a face the person did not ask for.
- **Enforcement:** `TeammateTools::answer` checks the session's capability
  lease first, as for every tool; `Room::make_face`
  (`session/avatar.rs`) checks it again after drawing, refuses over a
  picture the person chose, before drawing and again under the room's
  policy lock, and writes through `write_avatar`, the path `set_avatar`
  uses. Every name is checked against the style (an unknown style, part,
  variant or colour slot is refused, naming the valid ones), every colour
  is a `#rrggbb`, a seed is at most 200 characters, and a refusal repeats
  at most 64 characters of what it was sent. The tool's schema has no SVG
  and the handler reads none.
- **Tests:** `tests/mcp/faces.rs`
  `hotline_agent_makes_and_changes_its_own_face`,
  `an_acp_child_makes_and_changes_its_own_face`, through the real handler
  on both drivers, read back off the disk; `session/avatar/tests.rs`
  `only_the_teammates_own_threads_make_its_face` refuses a run, a voice
  front and a revoked lease and lets a job through,
  `make_face_refuses_unknown_names_bad_colours_and_the_persons_choice`;
  `tests/desk/avatars.rs`
  `setup_gives_a_seeded_face_and_no_job` over the wire, and
  `session/avatar/tests.rs` `setup_seeds_a_face_and_makes_no_job`.
- **Residual risk:** the face is the model's choice within the style; it can
  draw itself as anything a style draws. That it changes its picture only
  when the person asks, and first asks which kind when it can also generate
  one, is what its tools and preamble tell it, not something the core
  enforces; either way it writes only its own picture. The pictures handed
  back to the model enter its context like a browser screenshot.

## Jobs on their own threads (ADR 0008 §7)

A job's firing is a turn on its own thread, by an agent of the teammate's
that the room builds for it, rather than a turn of the DM's session.

- **Default and old records:** nothing is granted per teammate. A schedule
  written before this fires on its job thread under the rules it always had:
  an agent-created job needs Background work at every firing, and an
  operator-created one runs without it. A plain reminder starts no agent.
- **Grant source:** the job's record on the room stream (who created it, and
  the live Background work grant) for whether it fires and whether a queued
  firing's turn begins; the job kind's policy row (`thread/policy.rs`) for
  what its agent is handed.
- **Enforcement:** the clock (`session/schedule.rs`) checks the grant before
  a firing; the job thread checks it again as the firing's turn begins
  (`session/job_thread.rs`, `Occupant::begin`). The agent is a clone of
  the home agent, built by `Room::thread_agent` under
  `lease_of(ThreadKind::Job, …)`, a child of the teammate's authority, made
  when the agent is built and revoked when it is let go of, so a stop, a
  policy change or a deletion refuses its next call and a stale agent is
  rebuilt rather than reused. What it is handed, and its tools, are the
  clone's: see [Clones of the home agent](#clones-of-the-home-agent-adr-0008-0).
  `cancel_schedule` with no `id` ends this job only. Its cards are the
  person's, raised on its thread and answered through `human.answer` or
  `thread.answer` back into it; a companion reads a job's thread as it
  reads a run's, and may not close (cancel) a job.
- **Tests:** `session/tests/posting.rs` `a_jobs_thread_posts_where_a_run_may_not`
  (its tools and the refusals, through the real handler);
  `session/tests/scheduled.rs` `a_queued_firing_is_dropped_when_background_work_is_revoked`;
  `wire/tests/threads.rs` `the_phone_seat_runs_thread_commands_as_it_ran_the_old_ones`;
  and `tests/schedule.rs`, a harness test for each rule of §7.
- **Residual risk:** a job's agent works unattended, between the person's
  visits, with the home thread's permission set and the teammate's computer;
  it can post once a turn, a loud job posts every firing, and a card it
  raises pushes like the DM's.

## Clones of the home agent (ADR 0008 §0)

A subagent run and a job are clones of the teammate's home agent: the same
teammate with one focus, on the home agent's model and workspace, with the
home thread's permission set, starting from its brief rather than the home
thread, and reaching back into it with the home agent's own reading tools.

- **Default and old records:** a clone has everything the teammate's record
  grants the home thread: its reach, its granted folders, its MCP servers,
  its skills and its computer, shared through the computer gate as a work
  thread shares it (`Computer::Lease` on the `Run` and `Job` rows of
  `thread/policy.rs`); and the model and effort the home session is on now,
  else the record's. Before this, a run had no computer and was Hotline
  Agent's only, and a job ran on the record's model with no computer. A job
  written before this has no `without`, so it has the whole set.
- **Grant source:** the teammate's record, read when the clone's agent is
  built, narrowed by what the home agent left out for the task: `without`
  on the `subagent` tool (`session/jobs.rs`) and on the `schedule` and
  `loop` tools (`mcp/server.rs`), each of `computer`, `folders` (granted
  folders, and whole-machine reach, which becomes the working directory's)
  and `mcp_servers`. A job keeps it on its record (`ScheduledJob.without`);
  a list a desk cannot read leaves every ability out. Nothing widens it: the
  person's job has no `without`, and a job cannot schedule more work, so
  what it was narrowed by cannot be shed by a job it made.
- **Enforcement:** `clone_of` (`session/agent.rs`) makes the view the agent
  is built from, which only takes away; `Room::thread_agent` builds the
  agent from that view (the computer is granted only to a view that has it,
  the MCP servers are the view's policy's, Hotline Agent's file tools and
  shell take the view's reach and folders, and ACP file callbacks the view's
  folders), and a job's turns are reached from the view's reach;
  `Room::reaching_from` (`session/files.rs`) makes the same view for what a
  job's `send` and `send_file` read. The lease
  is the home thread's: a run's is `scoped()` from the asking session's, a
  job's from the teammate's authority, so a stop, a policy change or a
  deletion revokes every clone, and `Room::run_to_end` checks the
  session's lease before it builds anything. The tools are gated in
  `TeammateTools::call` (`mcp/server.rs`), outside the model, for both
  drivers: a run has `RUN_TOOLS`, the reading ones, and is refused the doors
  to the person; a job has the teammate's tools less `JOB_WITHOUT` (the
  chapter moves, `react`, `open_link`, `schedule`, `loop`,
  `update_schedule`, `propose_inbound`). A job's
  `request_human` card is written on its own thread (`Room::ask_human`), and
  its answer, like a colleague's answer to a request the job made before the
  inbox (`Request::reply_job`), comes back through
  `Room::deliver_into_job` while the job lives, else to the DM; a reply to
  an item a job `send`s is an item in the teammate's inbox, heard in the
  job's thread while the run that sent it is still going (the job lives and
  no later firing has begun, `Room::job_run_open`, a last run living on
  while it waits on such a reply, at most three days an item), else in its
  main conversation; one the
  last process wrote and had not handed over is handed over at start the
  same way (`Room::resume_job_deliveries`), so a restart neither drops it
  nor hands it to a job that has ended. A run
  starts only from a brief that runs now and reports to whoever asked
  (`Room::run`); later work is a job's.
- **Tests:** the matrix row below: a subagent and a job each reach back
  into the home thread and read the granted folder, and the narrowed one
  cannot read it, through the real core; a job's card goes to its thread
  and its answer comes back there, after a restart too, or to the DM once
  the job has ended; a clone has the computer unless it was
  left out; a run on an ACP teammate is built on its own harness; a run's
  lease dies with the home session's; and a job's thread is found by
  `search_thread` after the index is rebuilt.
- **Residual risk:** a clone has as much as the home thread, unattended: a
  run works without anyone reading it, and a job between the person's
  visits. Narrowing is the home agent's choice, made by the model, and a
  home agent that does not narrow hands a clone everything it has. Reach is
  Hotline Agent's policy: an ACP clone's own tools are its harness's, so
  `folders` narrows only what Hotline enforces for it (its delegated file
  operations and its computer's mounts). Nothing starts a Hotline run for
  an ACP teammate yet; its harness's own subagents are mirrored as runs and
  share its home session's MCP endpoint, with the home thread's tools.

## Thread commands on the wire (BRO-203)

- **Default and old records:** nothing new is stored, and no seat gains a
  capability: `thread.*` is the older commands under one name, and each seat may
  run a verb on a kind of thread exactly when it could run the old command for
  that kind. A socket reads the newer shapes (`link`, `thread_delta`) only after
  it says so with `client.hello`; one that never does is sent what it always was.
- **Grant source:** `phone_thread_command` and `phone_may_read`
  (`wire/seat.rs`), beside `Seat::permits` and `permits_sub`. The desk and an
  owner run everything. A companion:

  | verb | companion may | because |
  | --- | --- | --- |
  | `thread.prompt` | a work thread only, and in words: never with `attachments`, as `side.prompt` is never | it speaks to a teammate with `mobile.prompt`, and `session.prompt` is refused it; `side.prompt` is not. A file goes by `mobile.prompt`, from the phone's own uploads, because the desk opens an attachment's path itself |
  | `thread.answer` | anything but a pair | `side.answer_permission`, `session.answer_permission` and `human.answer` are allowed, and a pair raises no card |
  | `thread.cancel`, `thread.park`, `thread.close`, `thread.continue`, `thread.open` | yes, but never `thread.cancel` or `thread.close` on a job | `session.cancel`, `side.*` and the exchange stop and resume are allowed; parking is less than `side.archive`; closing a job cancels it and stopping its firing is the same owner's call, and `schedule.cancel` is refused it |
  | `thread.list` | only what it may read: no calls | a call summary's `preview` is what was spoken in it, which a companion may not subscribe to or page; a pair is listed (since 0.49, George's call that a DM between teammates is a thread on the phone too), as it already subscribes to and pages one, though `peers.list` stays refused it |
  | `thread.page`, `{"threadId": …}` | any kind but a call, and never the voice dispatcher's tape under any spelling, nor a DM by a name no teammate's id could be (the same rule holds `tape.page` and `{"tape"}`) | what `tape.page` and the old targets reached; a call is `Target::Call`'s, which a phone is not seated on |
  | `client.hello` | yes | it only chooses the shapes this socket is sent |

- **Enforcement:** the seat check is on the command, in the core, before any
  handler runs. Each handler then applies the kind: a verb with no meaning for
  it is refused in a sentence (`wire/threads.rs`), a card in a kind whose
  `Policy::answer` is `Nobody` (a run, a call) is never answered, and the
  answer is routed to the room method the old command called, which holds the
  same lease and card checks as before. `thread.park` goes through
  `Room::park_side_thread`, which is the sweep's own park.
- **Tests:** `wire/tests.rs`
  `the_phone_seat_runs_thread_commands_as_it_ran_the_old_ones` (the table),
  `a_thread_verb_the_kind_has_no_meaning_for_is_refused`,
  `thread_verbs_reach_the_handlers_the_older_commands_did`,
  `thread_list_reads_every_kind_as_one_summary`,
  `a_companions_thread_list_leaves_out_calls_and_lists_pairs`,
  `a_thread_subscription_by_id_reads_the_stream_its_kind_keeps`,
  `a_threads2_client_is_sent_every_link_as_the_link_itself`, and the delta tests
  that send each shape; `wire/tests/seats.rs`
  `a_companion_names_no_desk_path_as_an_attachment` and
  `a_companion_cannot_reach_the_dispatcher_tape_by_another_spelling` and
  `a_companion_pages_no_tape_it_could_not_subscribe_to`;
  `remote/tests/phone.rs` for the hello a phone is sent, and
  `a_companion_attaches_only_its_own_uploads_in_a_work_thread`;
  `tests/threads.rs` `a_work_thread_is_one_conversation_to_old_and_threads2_clients`
  runs one conversation through the real core for an old and a `threads2` client.
- **Residual risk:** `thread.list` with no `personaId` reads every teammate's
  threads, titles and last lines in one answer. A companion already reads every
  tape, work thread and pair by subscribing, so this adds no reach, only one
  place to read it.

## One computer, several threads

A teammate's work threads, its main conversation and a colleague's ask all
reach the same computer, so they take turns. The computer's MCP URL is handed to
each agent through a loopback gate (`computer/gate.rs`) with a token of its own;
the gate replaces it with the real bearer only when it forwards. `tools/call`
takes the teammate's exclusive lease: a second thread waits up to 20 s and is
then told the computer is busy and which thread has it, never queued silently.
The hold ends with the holder's turn, after 30 s without a call (never while a
call is in flight), or when the thread's capability lease is revoked (it
closes, parks, is stopped, or the teammate's authority changes), at which point
the gate closes too.

Three rules keep that exclusion honest. Authority is asked again while a call
waits and once more with the lease in hand, immediately before the call is
forwarded, so a call queued behind another thread when its thread is parked,
closed or stopped is answered `403` and never reaches the computer. A hold is
kept by the agent that took it (`Holder::new` gives each agent its own owner),
not by its thread's name, so a DM's replacement agent is not released by the
old one's late turn end or gate shutdown. And a release (turn end, park, close,
stop) while a call is in flight takes effect when the call ends: revocation
refuses new calls at once, but another thread cannot take the computer while the
upstream operation is still driving it. Tests: `computer/gate.rs`
`a_call_queued_at_the_gate_when_its_thread_is_revoked_never_reaches_the_computer`,
`a_waiting_call_whose_authority_ends_is_cancelled_and_never_given_the_computer`,
`a_retiring_agent_cannot_release_its_replacements_hold`,
`a_release_while_a_call_is_in_flight_keeps_the_computer_until_it_ends`. The gate forwards only to the URL the thread was already
granted, so a thread never has a computer wider than the teammate's grants, and a
teammate's lease never covers another teammate's computer.

The gate forwards the MCP transport and nothing else: `POST`, `GET` and
`DELETE` on the computer's MCP path, with no query. The computer's other
doors take the same bearer the gate adds, and they are the desk's, which
talks to them directly: answering a held secret use or a passkey request,
arming a passkey, replacing the secrets, forgetting a login, its pages and
its file downloads. Through the gate any other path is answered `404`, and
any other method on the MCP path `405`, before the lease is asked for and
before anything reaches the computer, so an agent's gate token is never the
desk's key to those doors. Test: `computer/gate.rs`
`the_gate_forwards_only_the_mcp_path`.

None of the desk's own requests to a computer, nor the gate's, follows a
redirect (`computer::door_client`): every door answers on the computer's
loopback port, so a redirect means something else is answering there, and
following it would carry the bearer, the secrets set or a passkey answer to
wherever it points. Test: `computer/tests.rs`
`desk_clients_to_the_computer_do_not_follow_redirects`.

The computer's bearer is on no command line. The container is created with
`-e HOTLINE_COMPUTER_TOKEN` bare and the value in the runtime CLI's own
environment, which Docker, Podman and Apple `container` each read a bare
`-e NAME` from, so another process, and on Linux another user reading
`/proc/*/cmdline`, never sees it in the `create` arguments. Test:
`computer/tests.rs`
`no_create_argument_contains_the_token_and_the_runtime_has_it_in_its_environment`.

Each container gets its own bearer. One made again, for other folders or
limits (`a_computer_made_again_for_its_limits_or_folders_gets_a_new_bearer`)
or after an update (`a_computer_made_after_an_update_gets_a_new_bearer`),
is made with a new one: the computer it replaces may have been an older,
unprotected one whose programs read its bearer, and that bearer would
otherwise answer the new computer's attest, approve its own key-use asks
and drive its signed-in browser. A container the runtime will not remove
is stopped, never adopted or started again with its bearer, and removed
before the next is made (`a_computer_that_would_not_go_is_never_used_again_with_its_bearer`).
The desk keeps a bearer only in memory and in the container's own
environment; no snapshot, volume or log of the desk's carries one.


## Call-thread agents (S5 and S6)

- **Default and grant source:** a call uses the selected teammate's
  tools and standing grants, without chapter moves. Its independent lease
  survives a home-session chapter change and is revoked by the existing
  work-thread stop, policy-change and removal paths. Voice grants nothing.
- **Enforcement:** `Room::thread_agent` builds both drivers under the Call
  policy; the shared work occupant checks its lease at admission and the
  real tool handlers check it on use. `validate_call_thread` refuses another
  teammate's thread, archived threads and nonexistent attachments. A call's
  `post_to_chat` uses the same turn-scoped posting gate as a work thread.
- **Proof:** `tests/call_threads.rs`
  `a_call_has_only_its_teammates_grants_and_cannot_attach_another_teammates_thread`
  proves denied scheduling without Background work, allowed posting, and
  refused cross-teammate attachment on Hotline Agent and ACP;
  `calling_on_a_thread_under_way_queues_speech_on_that_same_thread` proves
  attachment and queued speech through the desk wire. Existing work-thread
  lease tests continue to cover the shared revocation path.
- **Residual risk:** an ACP harness's own tools remain outside Hotline's
  sandbox, as for its work threads. A failed summary is reported explicitly with the thread
  link, rather than fabricated.


## Reading a teammate's own threads

- **Default and grant source:** `read_thread` is an own-conversation tool on
  Hotline's MCP server for both drivers, including runs, jobs and voice
  fronts. It adds no policy field or migration. A DM's key must be the
  caller's persona; a call, work thread, job or run must have that persona's
  DM as its parent. A pair must include the caller. Being the opener of
  another teammate's work thread does not grant its transcript.
- **Enforcement:** `TeammateTools::call` checks the calling session's lease
  before dispatch, in process and over the ACP endpoint. `thread_reader::read`
  resolves the key with `ThreadStore` and checks ownership before returning
  any events. Pages follow folded event order using event ids, never a
  caller-supplied path; records are fenced as conversation data. A stop,
  policy change or deletion revokes the same handles as the other tools.
- **Proofs:** the matrix row below covers allowed reads, another teammate's
  refused record, paging without losing text or tool updates, and revocation.
- **Residual risk:** the caller can read its entire own record, including
  tool output. Pages bound event count, not bytes; one event can be large.
  The log currently folds the whole stream for each page. Recorded speech
  is the transcript kept by the call engine, not recovered audio.

| Boundary | Tests | Platform |
| --- | --- | --- |
| Own-thread reads use both drivers' shared handler; cross-teammate reads and stale leases fail; pages retain full text and tools in order | `tests/call_threads/reader.rs` `the_home_agent_reads_the_call_transcript_to_recover_a_detail_only_said_there`, `thread_reads_page_in_order_and_refuse_another_teammates_thread_on_both_drivers`, `work_and_job_threads_are_read_by_the_keys_the_home_agent_receives`; `session/tests/reading.rs` `thread_pages_keep_full_text_order_and_one_line_per_tool`; `session/tests/posting.rs` `a_revoked_lease_refuses_a_post_in_process_and_over_the_endpoint`; `session/sides/tests.rs` `stopping_the_teammate_archives_its_side_threads_as_stopped` | — |


| Boundary | Tests | Platform |
| --- | --- | --- |
| Live work goes into the main conversation as the person's line said on the call, under the teammate's own session and grants; it is said once, steered or queued as typed input, stopped as the person's Stop, and outlives the hang-up with its helper (ADR 0008, amended 2026-12-07) | `tests/call_threads/call_layer.rs` `work_from_a_live_call_is_the_main_conversations_and_is_said_once`, `a_busy_main_conversation_is_said_so_and_the_line_is_taken_as_typed_input`, `stop_on_the_call_stops_the_main_turn`, `hanging_up_leaves_the_main_work_and_its_helper_running` | Both drivers; scripted Grok, GPT Realtime and GPT-Live |
| Front reads refuse revoked grants and direct writes; GPT-Live's delegation takes the same work route, and no adapter defines a tool | `tests/voice/front_tools.rs` `a_front_call_answers_from_a_desk_side_tool_and_a_revoked_grant_is_refused`, `gpt_live_delegation_reaches_the_main_conversation_through_the_same_route`; `tests/call_threads/call_layer.rs` `any_adapter_that_keeps_the_contract_carries_the_call_layer` | — |


## Desk calls on the team lead

- **Default and grant source:** the roster's current `teamLead`, plus a live
  call placed to the desk, grant local `handoff` requests without first-contact
  approval. No policy field or permanent collaboration grant is installed.
  A direct call to the lead and its other threads get no new grant. Old
  exchange records carry none.
- **Enforcement:** `Calls::lead_call` checks target, live call and current lead.
  `TeammateTools::call` checks the capability lease and limits the front to
  lookups plus `send` of named work on that desk call. `FrontWork` supplies
  the front's schema and checks the same fields in the handler: named recipients
  (not broadcast aliases), a title, the person's words and `wants: work`.
  Valid front sends still use `Room::send_items`, including its brake and
  call-grant checks. The exchange
  records the source call only for a local recipient and rechecks both leases
  and the lead/call before starting or resuming the handoff. A queued request
  whose call or lead ended fails explicitly, including after restart. Stop,
  policy change and deletion retain the ordinary lease revocation. No tool
  for stopping or reassigning another teammate is added.
- **Proof:** `tests/voice/lead.rs`
  `the_desk_lead_looks_up_the_roster_and_hands_named_words_straight_on` proves
  roster lookup without a working-model request, unchanged named handoff
  without a first-contact card or dispatcher call, the front's narrowed `send`,
  one sent row on the call, and denied ask, note, untitled work, broadcast,
  unadvertised send fields, stop and former-lead use through the real handlers,
  with nothing delivered;
  `a_direct_call_to_the_lead_does_not_get_the_desks_handoff_grant` proves the
  direct-call refusal; `a_no_lead_front_knows_the_person_and_roster` proves
  fallback context; `session/exchanges/tests.rs`
  `a_saved_desk_handoff_cannot_recreate_a_live_calls_grant` proves recovery
  fails the old grant before creating work;
  `voice/room/tests/desk_calls.rs`
  `hanging_up_removes_the_leads_handoff_tool_from_an_existing_handle` proves
  a retained handler loses routing authority on hang-up. Existing front-tools
  tests prove lease revocation.
- **Residual risk:** the model selects the recipient and words. Prompt
  injection can misuse this bounded routing authority during the call; the
  core cannot prove that speech really named a recipient. Accepted work uses
  the recipient's own grants and continues after hang-up once started.
  Linked recipients retain ordinary collaboration consent. The fallback
  assistant remains only for desks with no lead, with its existing bounded
  operations; old dispatcher tapes remain owner-only historical data.


## Resuming a dropped call

- **Default and grant source:** the existing call and subscription seat checks
  remain. A socket drop permits twenty seconds of reattachment by the same
  authenticated device id (local desk sockets share the desk owner).
- **Enforcement:** `wire/socket.rs` binds the call to the socket and separately
  to its pairing's revocation token. `wire/subscribe.rs` reattaches through
  `Calls::bind_connection`, which refuses another device. Revocation bypasses
  the grace period; expiry takes the normal hang-up path.
- **Tests:** `voice/room/tests/text.rs`
  `a_short_transport_drop_resumes_but_twenty_seconds_detaches` proves the
  grace period and wrong-device refusal, and that a desk lead’s routing grant
  survives reattachment but ends on expiry; `pairing_revocation_during_a_drop_ends_without_the_grace_period`
  proves revocation during the hold. `tests/voice/front.rs`
  `a_wire_drop_resumes_the_same_live_call_and_announces_it` drives resumption
  through the real socket subscription handler. `wire/tests/owner_handler.rs`
  `a_call_subscription_cannot_resume_another_devices_transport` proves allowed
  and denied owners through the subscription handler.
- **Residual risk:** a dropped call keeps its provider connection for up to
  twenty seconds and can incur that connection's normal cost. This does not
  restore a revoked grant or cancel work already admitted on its thread.

### Automatic written call results

A live call's own turn posts a written result through `Room::post` when its
text contains code, a table, a link, a list of four or more items, or a write-up
over 120 words. Sent attachments use the existing file-post path. This is on
by default for an attached call and grants no new tool or destination: the
turn's originating persona and thread supply both, and the existing open-turn
and live-call checks guard the write. Detached work retains the bounded
in-flight completion rule. The model cannot choose another chat through this
path. Conversation equal to its speech is not posted again.

`tests/voice/direct.rs` `conversation_keeps_one_written_record_and_never_posts_or_points`,
`a_direct_call_uses_its_thread_agent_without_dispatching`, and
`turn_by_turn_speaks_its_own_untagged_opening` exercise the real core over the wire:
conversation stays on the call; tables and code reach the owning chat.
The existing thread-lease and revoked-post tests still cover tool authority.
Residual risk: classification is syntactic; a model can mislabel or omit useful
content, and its spoken wording can ignore an instruction. A missing or failed
narrator leaves the written result available without a new spoken pointer.

An inbox result goes to the local asker after their originating call ends.
The origin is captured from the desk's live call, not supplied by `send`.
Only results admitted through the normal inbox gates take this route: it
adds no send grant, file access, destination, brake exemption or quiet DM
turn. The optional live offer fences the colleague's words as data;
recovering the chat copy never starts a session or speaks it again.

## Cards answered on a call

- **Default and grant source:** a card is desk-only. A live core-owned
  collaboration wait can accept yes for this session or no; voice never
  grants standing collaboration. `ask_question` creates an informational
  yes/no card under the requesting session's capability lease. Its answer
  conveys information, not permission for an operation. A core-owned
  `set_person_name` card can also accept yes/no by voice, solely to save its
  bound preferred name (see below), and the lead's `add_teammate` card solely
  to write its bound teammate record. `request_human`,
  passkeys and opaque driver permissions remain desk-only, including requests
  involving credentials, 2FA, screens, payments and deletions. Older cards
  have no question marker; after restart no saved marker recreates a lease.
- **Enforcement:** `session/call_cards.rs` checks the actual card, live call,
  owner, pending status, expiry and question lease (including a name card), or the core's actual
  collaboration wait and both participant leases. The normal card handler
  then settles it once. A `question` or `voice` argument cannot promote an
  action card. The voice front has no answer tool or wire command access:
  only a finalized caller transcript equal to yes or no selects the last
  announced card. Holding or ending the call removes that input authority.
  A Turn by turn caller's own capture reports its floor through owner-only
  `voice.input_state`; provider onset events do the same for live calls.
  A changed grant or stopped requesting session revokes question authority;
  withdrawal and a desk answer remove the queued/active card. Answers leave
  a record in the teammate's chat identifying the call. Call-thread cards
  are stored in that home chat with a core-stamped `from` origin and mirrored
  by id to the call transcript. Home answers route to the original wait or
  driver; moving the card grants no voice permission. Home-session cleanup
  cannot expire a call driver's pending card.
- **Proof:** `tests/call_threads/cards.rs`
  `turn_by_turn_answers_a_question_once_and_records_yes_and_no_from_the_call`,
  `live_cards_wait_for_the_caller_and_desk_actions_refuse_spoken_yes`, and
  `spoken_collaboration_approval_is_only_for_this_request`, and
  `a_home_answer_settles_the_call_question_and_removes_its_voice_notice` drive the real
  wire and handlers, with both drivers and the three live provider seams.
  `session/threads.rs` `a_call_permission_is_pushed_and_answered_in_home_chat`
  proves driver settlement and home notification routing without a live call.
  `voice/room/tests/cards.rs`
  `the_card_handler_refuses_actions_forged_questions_and_stale_authority`
  proves the five desk-action categories, forged flags, wrong owner, held
  and ended calls, and revoked question leases through the real handler;
  `duplicate_cards_are_said_once_and_withdrawn_cards_are_not_said` proves
  deduplication and withdrawal. `push.rs`
  `a_call_replaces_the_card_push_until_it_is_held_or_ended` proves notification
  routing; `wire/tests/owner_handler.rs` `voice_is_owner_only_through_the_real_handler`
  also refuses a companion's input-state signal.
- **Residual risk:** speech recognition may mishear yes/no; there is no
  speaker authentication. An informational answer can influence subsequent
  model work within its existing grants, but cannot settle a separate
  operation card or grant permission. Free-form question prose is not a
  trusted description of an operation, and the core does not classify it as
  one. Driver approvals need trusted operation metadata before their voice
  support can expand. Live providers generate the spoken announcement;
  physical playback/echo and microphone timing still need the device pass.


## Files produced by call work

- **Default and grant source:** successful write/edit records on a call's own
  turn are automatically delivered to that teammate's home chat. Explicit sends
  join the batch. This adds no model tool, filesystem grant or destination.
- **Enforcement:** `session/call_files.rs` reads only the recorded paths through
  `files::from_workspace` and checks the call's scoped capability lease before
  reads, storage and posting. Failed tools supply no automatic result. A stopped
  or revoked call cannot regain authority from a saved record. File readback
  selects the stored copy by message id and index; separate indexed directories
  prevent equal basenames from colliding. Other documents open as inert text
  or binary previews through `file.read`; the native image/PDF-only opener
  remains unchanged and markup is never executed.
- **Proof:** `tests/call_threads/files.rs`
  `call_files_are_delivered_once_and_large_batches_are_one_openable_card` covers
  both real drivers over the wire, one/three/six files, explicit sends, empty
  work, unrelated workspace files and readback of every indexed result.
  `session/tests/sent_files.rs`
  `automatic_call_files_keep_the_call_lease_reach_and_work_boundary`
  exercises the real publishing handler with allowed files, an outside path,
  revoked authority, later corrections and separate calls.
- **Residual risk:** ACP reports its own mutations, as it reports tool results;
  those reports do not widen Hotline's read reach. Tools without explicit file
  metadata (including shell commands) do not produce automatic attachments.
  The file is read when the turn finishes, so another authorized writer can
  change it before capture. Real-provider and physical-device behavior still
  requires the separate call QA pass.


## Saving the person's name

- **Default and grant source:** `personName` is absent until the person saves
  it in Settings → General or approves a `set_person_name` card. The shared
  tool is available to both drivers and the live front, under their session
  lease; subagent runs and colleague threads cannot ask. Each proposal, including a change, asks
  “Save your name as George?” with the proposed name. The person's desk answer
  or finalized yes on the matching active call grants only that write.
- **Enforcement:** `TeammateTools::call` checks the lease and dispatches only
  the name argument. `Room::ask_person_name` validates a nonempty name of at
  most 100 characters, with no control characters, and binds it and the lease
  to a core-generated approval id before publishing the card. `answer_later`
  serializes settlement with withdrawal and expiry; `settle_person_name`
  rechecks the pending operation, lease and expiry and appends only the
  `personName` setting on approval. Decline writes no setting. Duplicate,
  wrong-owner, expired, withdrawn and revoked answers cannot save a name.
  A restart loses the operation authority; the persisted card cannot restore
  it. Ordinary question text and extra tool arguments cannot authorize a
  setting change. Settings uses the same name normalization and may clear it.
  The saved name reaches an agent only as a JSON-quoted string marked
  "data, not instructions": once in the preamble `Room::thread_agent` builds,
  and once on the person's next line after a change (`Room::with_name_news`).
- **Proof:** `tests/call_threads/person_name.rs`
  `a_name_is_saved_only_by_its_approved_card_on_both_drivers` drives proposals,
  decline, approve, repeated approval, change and revocation through both real
  drivers and the wire, and checks the current Settings name reaches home.
  `the_name_is_said_once_a_session_and_a_change_once_after_it` proves, on
  both drivers, that the name is in the preamble once and on no message,
  that a change or a clear is said once on the next line, and that a work
  thread is told the same way.
  `a_live_call_saves_a_name_only_after_spoken_yes` covers yes/no across all
  three live provider seams. `voice/room/tests/cards.rs`
  `a_front_can_only_propose_a_name_and_stale_or_forged_cards_cannot_save_it`
  covers the front handler, held calls, withdrawal, revocation, validation and
  forged operation arguments. `session/tests/cards.rs`
  `a_name_approval_cannot_survive_expiry_or_room_restart` proves expiry,
  wrong-owner refusal and restart refusal. `ui/tests/person-name.test.tsx`
  proves the General field's read, write, clear and room-update round trip.
- **Residual risk:** the model proposes the spelling and speech recognition
  can mishear approval; voice does not authenticate the speaker. The trusted
  card displays the exact bounded name to be stored. Approval is specific to
  that proposal, but two separately approved proposals can overwrite each
  other in settlement order. The saved name is prompt data, not instructions;
  no name proposal can write another setting or create a standing grant.

## The lead adds a teammate the person asked for (task-281)

- **Default and grant source:** no teammate may add a teammate. The desk's
  current lead (`teamLead`, which only the person sets through
  `persona.lead` or the one-teammate rule) is offered `add_teammate` in its
  own conversation and its work and call threads; a job, a subagent run, a
  colleague's thread and a voice front are not. The tool only proposes: the
  person's yes on its card, at the desk, on the phone or spoken on the
  matching live call, grants the one write. Its description tells the model
  to use it only when the person asked for a teammate; that is guidance, and
  the card is the control.
- **Enforcement:** `TeammateTools::may_add_teammates` keeps the tool out of
  the listing, the ledger and `call` for anyone but the lead's own session,
  and `Room::ask_new_teammate` checks the session lease and the role again.
  It builds the record with `drafted_persona`, the code `persona.create` uses,
  from only a name, a goal and optionally an agent (resolved against the
  registry and refused when absent or not ready), a model and an absolute
  folder; the tool has no field for reach, extra folders, MCP servers,
  background work or a computer, so those are the pane's narrowest defaults.
  The record and lease are bound to a core-generated `new-teammate:` approval
  id before the card is published, and a card that would be clipped is
  refused, so the person reads every field. `answer_later` serializes
  settlement with withdrawal and expiry; `settle_new_teammate` writes nothing
  on decline, and on approval rechecks the lease, expiry and role before
  appending exactly the bound record, freshly stamped. A second answer,
  a withdrawn, expired or restarted card, or a former lead cannot make one.
- **Proof:** `tests/call_threads/new_teammate.rs`
  `the_leads_card_makes_the_teammate_only_on_yes_with_the_rooms_defaults`
  drives one card, decline, approve, a repeated approval and a
  `send` to the new teammate through both real drivers and the
  wire, and checks the record against the pane's own defaults.
  `a_teammate_that_does_not_lead_has_no_add_teammate` proves a non-lead's
  ledger lacks it, its call raises no card, and a lead demoted mid-session is
  refused at the call. `a_spoken_yes_on_a_call_adds_the_teammate` covers the
  voice answer.
- **Residual risk:** the model chooses the name, goal and folder, and speech
  recognition can mishear a yes; voice does not authenticate the speaker.
  A folder the lead names becomes the new teammate's working directory, with
  workspace reach inside it, so a careless yes can point a teammate at a
  sensitive directory; the card shows the path, as the pane's own folder
  field would. The new teammate is a fresh session with its own lease and
  nothing beyond the defaults; the lead gains no reach over it beyond
  `send`, which is checked as for any colleague.

## Credential capture in the chat (task-266)

- **Default and grant source:** `request_credential` proposes a card under
  the requesting session's lease and enabled computer grant; a cookie ask's
  Sign In (below) is the same capture, for a teammate with a computer or the
  desk browser. It cannot read,
  store or grant a value. Only the authenticated owner/desk or phone can
  answer `secrets.capture.answer`. Missing name declines; supplied values
  create a new login; a matching existing name grants that key without
  replacing it. Granting a key the desk already holds is a standing grant,
  so only the desk and an owner give it: a companion phone's answer naming
  an existing key is refused in the core ("Grant a saved key at your desk"),
  and a companion may still decline, type a new login or name a new passkey. New and old keys default to `use: auto`. Capture persists
  and delivers the Ask me setting; use-time approval is described below.
- **Enforcement:** both agent drivers reach the same MCP handler. The card
  binds origin, teammate and lease before publication; the command accepts
  none of those replacements. A scoped lease, thirty-minute deadline and
  per-request mutex cover submission, withdrawal, expiry and minted passkey
  storage. The policy lock serializes the grant with policy and secret changes. An
  accepted answer survives loss of its phone socket and finishes settlement. A
  captured passkey also requires an operator answer and its exact origin;
  a poll reporting approval alone is insufficient. Restarted cards cannot
  acquire a fresh lease. The phone is refused other secret writes and the
  generic value-bearing thread-answer variant. Voice cannot answer it.
- **Data:** values enter only the capture command and vault/computer path.
  `CredentialValues` and vault records redact Debug; parse errors on capture carry no supplied
  content. Computer secret-delivery errors omit upstream bodies, which may
  echo a submitted value. Card events, pushes and deliveries carry only
  metadata. The form clears its fields before submitting, on dismissal,
  on settlement from either seat and at its local expiry deadline.
- **Residual limits:** a captured login contains only the requested origin,
  but Hotline Computer currently permits subdomains of that host with the
  same scheme and port. Strict origin-only filling needs a computer change;
  this branch cannot prove that acceptance line. Computer-side redaction is
  still protection against incidental disclosure, not a determined program
  that encodes an accessible value. The authenticated operator can still
  change a granted key afterward. A stopped computer receives its set at its
  next start, and a failed delivery uses the existing failure reporting.


| Must hold | Proof | Needs |
| --- | --- | --- |
| Capture stores the requested origin, grants and delivers once, survives phone disconnect, and no typed value reaches tape, agent output, Debug or delivery errors | `session/tests/capture.rs` `capture_stores_grants_and_delivers_without_values_in_any_sink`, `capture_an_accepted_answer_finishes_when_its_phone_disconnects`; `computer/secrets/tests.rs` `capture_delivery_failure_cannot_echo_values_into_the_desk_log` | Unix for the session tests |
| Decline, expiry, withdrawal and lease revocation store and grant nothing; repeated same-turn requests are refused; existing keys cannot be overwritten or granted for another origin; narrowed jobs, runs and voice fronts gain no computer access | `session/tests/capture.rs` `capture_decline_expiry_withdrawal_and_revocation_store_nothing`, `capture_existing_key_is_offered_only_for_its_origin_and_cannot_be_replaced`, `capture_cannot_widen_a_job_without_a_computer_or_a_voice_front_or_run` | Unix |
| A captured passkey requires the specific operator-approved request and origin, preserves the chosen name and Ask me setting, declines with a denied approval, and expires with unused arming | `session/tests/capture.rs` `capture_passkey_keeps_approval_origin_name_and_ask_setting`, `capture_passkey_unused_arming_expires_and_call_card_stays_on_the_desk`, `capture_passkey_refuses_another_origin_and_minting_without_operator_approval`, `capture_passkey_denial_is_declined_and_tells_the_agent_why_it_stopped` | Unix |
| A companion phone cannot grant a login or passkey the desk already holds: its answer naming one is refused, the teammate's keys and the card are unchanged, and the owner's same answer grants it | `wire/tests/capture.rs` `a_companion_cannot_grant_a_saved_key` | — |
| The phone can answer only the bound capture command; both seats see one settlement; malformed input never echoes values; a saved request cannot revive its lease after restart | `wire/tests/capture.rs` `capture_phone_answer_settles_both_seats_once_and_other_value_commands_are_refused`, `capture_malformed_values_and_debug_never_echo_typed_values`; `tests/desk/capture.rs` `capture_restart_refuses_saved_cards_and_never_stores_submitted_values` | — |
| A call announces the card once, accepts neither yes nor done, and announces storage only by the key's name | `voice/room/tests/cards.rs` `credential_cards_are_said_once_on_a_call_and_spoken_yes_or_done_never_answers` | — |
| Save sends one command and clears secure fields; decline, dismissal, remote settlement and local expiry clear without sending values; passkeys have no value fields | `ui/tests/asks-credential.test.tsx` | — |


## Approval for a stored key's use (task-267)

- **Default and grant source:** a login or passkey is Automatic unless the
  person selects Ask me in Settings or the capture card. Old records are
  Automatic. Variables have no use policy on the computer wire. The existing
  per-teammate secret grant remains necessary. The phone may answer a held
  use but cannot change a key's standing policy.
- **Enforcement:** the computer holds uses and owns the ten-minute allowance
  for one key/site on its per-teammate door. The core polls only granted Ask me
  keys, binds each card to the running computer and capability lease, and
  serializes polling, deliveries and answers. The real answer handler checks
  the current grant, deadline, lease and computer under the policy lock.
  Unknown, wrong-teammate, already-settled and revoked requests cannot approve.
  A 409 or disappearance expires the shared card. Voice has no answering
  authority. Saved cards expire at desk startup and cannot reconstruct a watch.
- **Residual risk:** a trusted computer supplies site/path metadata and enforces
  actual browser use; the desk does not independently inspect the page. An
  older computer returning 404 explicitly receives Automatic policy and logs
  that compatibility limitation once. A split computer's card carries the
  operation it reports, and there Allow 10 min is refused unless its
  broker's own sign-in step asked; an older computer's card is as it was. Network errors leave a card pending only
  until its deadline and do not become approvals. Actual browser holds and
  allow-window enforcement are tested by task-268 in the computer repository;
  this tree tests the agreed door with a fake computer.

| Must hold | Proof | Needs |
| --- | --- | --- |
| One shared card and one answer across desk and phone; a page disappearing expires both seats; decline and lapse reach the agent | `wire/tests/secret_uses.rs` `ask_me_use_has_one_card_on_desk_and_phone_and_one_answer_reaches_the_computer`, `denying_a_secret_use_tells_the_agent_the_person_declined`, `a_page_that_stops_waiting_expires_both_seats_and_tells_the_agent_it_lapsed` | Unix |
| Allow is key/site/computer specific and lapses; Automatic raises no card; a policy change reaches a running computer | `wire/tests/secret_uses.rs` `allow_ten_minutes_is_one_key_one_site_one_teammate_and_lapses`, `automatic_keys_are_not_held_and_policy_changes_reach_the_next_use_without_restart` | Unix |
| Wrong, revoked, unknown and expired requests cannot approve; old computers receive Automatic without changing the vault, and their Allow is as it was; on a split computer an unattested use is one approval, never ten minutes | `wire/tests/secret_uses.rs` `use_answers_refuse_unknown_wrong_teammate_revoked_and_page_expired_requests`, `an_older_computer_gets_automatic_keys_without_changing_the_vault_choice`, `an_older_computers_allow_is_as_it_was`, `an_unattested_use_is_one_approval_never_ten_minutes` | Unix |
| Policy persists without rewriting values; old records are Automatic; saved cards cannot answer after restart | `vault/shared/tests.rs` `secret_use_changes_survive_restart_without_rewriting_values`, `keys_stored_before_use_policy_are_automatic`; `tests/desk/secret_uses.rs` `secret_use_policy_survives_a_real_desk_restart_and_saved_cards_cannot_answer` | — |
| Voice cannot answer a secret-use card | `voice/room/tests/cards.rs` `the_card_handler_refuses_actions_forged_questions_and_stale_authority` | — |
| Settings saves each choice; card buttons send the three exact answers once and disappear on settlement or expiry | `ui/tests/secret-use.test.tsx` | — |

## Cookie asks (epic-34)

The person's sign-ins reach a teammate's browser in two ways only: the
teammate asks with `ask_cookies` and the person answers, or the person
shares a site from the teammate's pane. The desk never offers on its own:
no page a teammate's browser visits, in its desk browser or on its
computer, raises a card or reads a host browser.

- **Default:** nothing is shared. `ask_cookies` raises one `cookie_ask` card
  for one registrable site (`github.com`, named by the teammate as a site or
  an `https://` address) with the teammate's reason, and returns at once. It
  needs the teammate's browser: an enabled computer, or the desk browser it
  is offered with none; a job started without the computer cannot ask for
  one. Raising it reads only the host columns of the person's Brave, Chrome
  and Firefox profiles, to list the browsers signed in to that site, the one
  last shared from first; a browser Hotline may not read, or one switched
  off in Settings › Secrets › Cookie Sources, is left off.
  Retired records stay readable and grant nothing: an old room's
  `cookieOffers` setting is skipped on read, an old Never
  (`cookie_offer_never`) is never read, and an old pending `cookie_offer`
  expires at start.
- **Grant source:** only the person's answer on the card, through the desk,
  owner or phone seat: **Use Cookies** (`computer.cookies.answer`, `use`,
  with a `source` the card lists, else its first), **Sign In**
  (`secrets.capture.answer` with the card's id), or **Open Browser**
  (`open_browser`). The corner's close is Not now (`not_now`). The site,
  origin, teammate, thread and the browsers' readers are held in core
  memory; callers supply only the id, the choice and, for Sign In, the
  login. No tool, voice answer or Link seat can answer.
- **Enforcement:** the ask is a credential capture (`session/capture.rs`)
  with cookie parts (`session/cookie_asks.rs`), so one per-card mutex, the
  session's scoped lease and a two-hour deadline cover every answer, its
  withdrawal and its expiry, and an accepted answer survives the phone's
  socket closing. A second ask for a site whose card is up is refused, and
  after Not now the teammate's asks for that site are refused until the
  person writes to it, in its conversation or the thread it asked in; both
  are read from the tape, so a stop or restart changes neither. Use Cookies
  reads values only in `session/cookie_offers.rs::lend_site`, under the
  policy lock and the teammate's watch, with the lease checked before and
  after the read, into the teammate's running computer, or its desk browser
  when it has no computer (`DeskBrowser::lend_cookies`); a computer that is
  off is refused rather than started. PSL registrable-domain equality,
  including private suffixes, limits values to the site and its subdomains.
  The share's record is written Unconfirmed before any bytes leave and
  Lent after; a failed copy is taken back. Sign In is the capture's own
  answer: values go only to the vault as a login for the card's origin,
  granted to the teammate, and typed by its computer or its desk browser on
  that origin only. With Save to Secrets off (`save: false`) the card
  records `keptUntil`, an hour on, and the desk's sweep then deletes that
  login, if it is still the one stored for that origin, and takes it out
  of the teammate's grant; a desk closed meanwhile does it at its first
  sweep. Open Browser checks the teammate still has its browser; the window
  opens the desk browser's pane or the computer's screen, where the person
  signs in themselves.
- **Revocation:** a stop, a policy change or the deadline expires the card,
  and the teammate is told. A saved card cannot be answered after a desk
  restart and expires at the first sweep. Each share is separately named and
  its record survives restart; Remove, in the teammate's Cookies list (see
  [Shared cookies](#shared-cookies-epic-34)), sends exactly `domains: [site]`
  to a running computer's `DELETE /logins/{name}` (a computer that is down
  is cleared when it next starts), or deletes the site from the desk
  browser's own store and reloads. The teammate hears every outcome without
  a value: shared from which browser, the key's name, the browser opened,
  Not now, expired or withdrawn.
- **Residual risk:** Use Cookies gives the teammate the person's signed-in
  powers on the site. Removing the copy does not invalidate an exfiltrated
  cookie or revoke the site's token, and cannot undo actions taken. A login
  not saved to Secrets lives in the vault for its hour, and a desk that
  never sweeps again keeps it until it does. A failed rollback after an
  interrupted copy may need Remove; container or network failure cannot
  prove remote deletion. The host browser may ask its OS keychain for
  permission after Use Cookies. The phone app's own card is a separate item;
  the wire carries the same card and commands to it.

| Boundary | Proof | Platform |
| --- | --- | --- |
| A visit raises no card and reads no host browser, for a computer and for the desk browser | `wire/tests/cookie_asks.rs` `a_computer_on_a_signed_in_site_raises_no_card_and_reads_no_browser`; `wire/tests/cookie_asks/desk_browser.rs` `a_desk_browser_on_a_signed_in_site_raises_no_card_and_reads_no_browser` | Unix |
| Discovery selects only hosts from Chromium and Firefox fixtures; site bounds include private suffixes | `computer/cookies/lending/tests.rs` `detection_reads_chromium_and_firefox_host_columns_without_launch_or_keychain`, `discovery_never_launches_or_calls_the_browser_keychain_until_use`, `only_the_registrable_site_and_its_subdomains_can_be_lent`; `session/cookie_asks.rs` `a_site_is_named_by_its_registrable_domain_and_a_login_by_its_https_origin` | — |
| The ask is one card on desk and phone, and a second ask for its site is refused while it is up | `wire/tests/cookie_asks.rs` `an_ask_is_one_card_on_desk_and_phone_and_a_second_for_its_site_is_refused` | Unix |
| Use Cookies shares only the site from the chosen browser, once across racing seats, with no value in any sink; the browser last shared from leads the next card; Remove takes it back | `wire/tests/cookie_asks.rs` `use_cookies_shares_only_the_site_from_the_chosen_browser_and_says_so_without_values`; `wire/tests/cookie_asks/desk_browser.rs` `use_cookies_shares_into_the_browser_and_reloads_and_remove_takes_it_back` | Unix |
| Sign In stores and grants a login for the origin, values only in the vault; one not saved to Secrets leaves the vault and the grant after its hour | `wire/tests/cookie_asks/desk_browser.rs` `sign_in_stores_the_login_and_gives_it_to_the_browser_without_a_value_anywhere`, `a_login_not_saved_to_secrets_leaves_the_vault_and_the_grant_after_its_hour` | Unix |
| Open Browser opens the right browser and tells the teammate | `wire/tests/cookie_asks.rs` `open_browser_hands_over_the_computers_screen_and_tells_the_teammate`; `wire/tests/cookie_asks/desk_browser.rs` `open_browser_hands_over_the_browser_pane_and_tells_the_teammate`; `ui/tests/cookie-asks.test.tsx` | Unix |
| Not now blocks the site until the person next writes, through a stop | `wire/tests/cookie_asks.rs` `closing_the_card_blocks_its_site_until_the_person_next_writes` | Unix |
| Wrong teammates, Link seats, unlisted browsers and a stopped session cannot answer; withdraw takes the card down; a failed copy keeps a removal handle and echoes no cookie | `wire/tests/cookie_asks.rs` `an_ask_refuses_a_wrong_teammate_or_seat_and_expires_with_its_session`, `withdraw_request_takes_an_ask_down`, `a_failed_share_keeps_a_removal_handle_and_never_echoes_a_cookie` | Unix |
| Retired offer settings and commands are gone; old records are read on a real desk restart, and a saved ask cannot be answered there | `wire/tests/cookie_asks.rs` `the_retired_offer_settings_and_commands_are_gone_and_site_discovery_stays_explicit`; `tests/desk/cookie_asks.rs` `old_offer_records_are_read_and_a_saved_ask_is_history_after_a_real_desk_restart` | — |
| The card shows the lock, site and reason with Use Cookies, Sign In and Open Browser; the chooser, the secure fields in the same card and the settled lines; Settings has no offers switch | `ui/tests/cookie-asks.test.tsx` | — |
| A server desk (`hotline serve`, decision-45) shares no cookies: it reads no browser of its machine, its card has no sources and so no Use Cookies on desk, linked desktop or phone, a `use` answer is refused, Settings has no Cookie Sources and none can be switched, and `ask_cookies` says so | `wire/tests/cookie_asks/desk_browser.rs` `a_server_desk_asks_for_a_login_or_its_browser_and_never_shares_cookies`; `mcp/server/tests/desk_browser.rs` `on_a_server_ask_cookies_says_the_person_shares_no_cookies_there`; `ui/tests/cookie-lends.test.tsx` | Unix |

## Shared cookies (epic-34)

The person shares one site's cookies with a teammate's browser from the
teammate's pane (Secrets › Cookies › Add Cookies), and sees every teammate
holding any in Settings › Secrets › In Use.

- **Default:** nothing is shared, and the host's browsers are not read, until
  the person opens Add Cookies; opening the teammate's pane reads only the
  records. Every browser profile found starts switched on as a cookie source.
  A share is one copy that lasts until it is removed: Keep fresh is off and
  Ends is Never.
- **Grant source:** a press on a site in Add Cookies (`computer.cookies.lend`),
  a card answered Use (task-375), or a site the retired pane import or a
  laptop's push brought over. Desk and owner seats only; no tool, voice answer
  or phone command shares, and the teammate cannot name a source.
- **Enforcement:** `session/cookie_lends.rs`. Add Cookies lists host names only
  (`Source::sites`, host columns of a private SQLite copy). A share reads the
  site's values from the first switched-on source signed into it
  (`Source::read`), keeps only the registrable site and its subdomains, and
  writes its record before any value leaves, so after a crash mid-copy Remove
  still works; a copy that fails is taken out again. Error bodies from either
  browser are replaced by fixed messages. A Chromium source is read by the
  browser itself, launched headless on a copy of the profile in a directory
  made 0700 by the call that creates it (`computer/cookies.rs` `Staging`),
  and asked for its jar over DevTools on a pipe between the desk and that
  browser (`--remote-debugging-pipe`, its descriptors 3 and 4). It opens no
  debugging port and gets no `--remote-allow-origins`, so no other local
  process, a teammate's own shell included, can connect to the instance
  while it holds the decrypted jar; Keep fresh reads the same way. Nor does
  the instance reach the network: every host name fails to resolve in it
  (`--host-resolver-rules=MAP * ~NOTFOUND`), since
  `--disable-background-networking` alone left Brave calling its updater,
  component, P3A and usage-ping servers during each read. The jar is read
  from the store, so the read needs none. Every
  end of the two pipes is close-on-exec from the call that opens it
  (`pipe2` on Linux; on macOS, which has no `pipe2`, a FIFO in a fresh
  0700 directory opened `O_CLOEXEC` and unlinked at once), so no other
  process the desk starts meanwhile inherits one. The browser's ends at 3
  and 4 survive its exec on purpose, and processes the browser itself
  starts may inherit them: that is the browser's own process tree, running
  as the person. A read that times out or is dropped leaves no browser
  process and no staged copy behind. A desk that stops mid-read (quit,
  restarted, killed) runs none of that, so each staged copy, the site list's
  included, holds a lock its desk keeps until it is done; the kernel lets go
  of it when that process ends, and when a desk starts and before each read
  it removes this user's copies whose lock it can take. Another desk running
  beside it keeps its in-flight copy, because it holds that lock; a copy from
  an older desk without one goes only after ten untouched minutes. The copy
  is read with one guard of Chromium's own switched off: since Chromium 158
  on macOS (`KeychainKeyProviderUserDataDirProtection`) a browser opened on a
  user-data directory other than its default gives it a cookie key of its
  own and deletes every cookie it cannot decrypt, which is every cookie of a
  copy. It guards against a program that opens a copied profile on a
  debugging port; any program can pass the same switch, and our instance
  has no port, so keeping it off adds no exposure. Chromium calls it a kill
  switch: the real-browser smoke test (`reads_a_real_browser`, below) is run
  on each new Chromium major, and if the guard can no longer be switched off
  a read that gives back none of the store's live cookies says the browser
  can't be read, not that the person is signed out. The staged copy's
  preferences say its last session did not end (`profile.exit_type`), so a
  browser that was quit still gives the session cookies it would keep after
  a crash; the person's own preferences are never written. A session cookie
  handed over does not end when the person quits their browser: it ends when
  the share is removed or the site ends it. The sweep opens a lock without
  following a link or waiting on what it finds (`O_NOFOLLOW | O_NONBLOCK`),
  counts only a plain file as a lock, and a read waits at most two seconds
  for the sweep before it. Windows
  has no such pipe yet: there a Chromium browser is listed as one Hotline
  cannot read, saying so, and only Firefox can be shared; no port is opened
  instead.
- **Cookie Sources:** Settings › Secrets lists each browser and profile on this
  machine with a switch. The off set is one live gate the room hands every
  source it discovers (`computer/cookies/lending.rs` `Gate`): a source
  switched off is not discovered, and `sites`, `fingerprint` and `read` refuse
  before opening its store, even on a source discovered while it was on (a
  card raised earlier, a share made earlier). So a switched-off profile is
  read for nothing: not Add Cookies, not the ask card's Use Cookies, not Keep
  fresh, not a share's move, not even its site names. A server
  (`hotline serve`) shares no cookies at all (decision-45,
  `Room::share_no_cookies`): it lists no source, says `off`, and Settings
  shows no Cookie Sources there.
- **Keep fresh:** while a share is kept fresh, Hotline keeps reading that one
  site's cookies from that source for as long as the share lasts: once a
  minute it hashes that site's rows (host, name, path, expiry and the stored
  value, Chromium's still encrypted) and, when the hash changes, reads the
  site again and replaces the teammate's copy, the old copy out first. The
  hash stays in memory, so a desk restart copies once more. Turning Keep
  fresh off stops the reading at once.
- **Ends:** 1 day or Never. A share's end is on its record, and the room's
  watch takes it back when the time comes, including a share whose end
  passed while the desk was down, on the first pass after it starts.
- **One model for both browsers:** the same rows whether the teammate has a
  desk browser or a computer. When its computer is turned on, each share is
  taken out of the desk browser's storage at once and copied into the
  computer when it is next up, before the teammate is handed it; when the
  computer is turned off, each share is taken out of it while it can be
  reached and copied into the desk browser. A copy is always read again from
  its source, so a source switched off or signed out leaves the share waiting
  (`waiting` on the row) rather than carried between browsers. A copy left in
  a computer that was down (removed or moved meanwhile) is recorded and
  taken out when the computer next starts, before the teammate gets it.
- **What the teammate hears:** at the start of its next turn, the site names
  it holds cookies for, when they changed since its agent was last told;
  never a value. A card's share removed is also said at once, as before.
- **Revocation:** Remove (desk, owner, or the phone's existing
  `computer.cookies.remove`), Ends, or the teammate deleted (its desk browser
  storage is wiped). Removal takes the copy out of the browser it is in and
  then records it removed.
- **Residual risk:** a share gives the teammate the person's signed-in powers
  on that site. Sites that rotate sign-in tokens (Google, Microsoft) can sign
  one browser out when the other refreshes; Keep fresh makes that likelier, as
  both browsers keep using the same session. Removing a copy does not revoke
  the site's session or an exfiltrated cookie. A computer that is down when a
  share is removed keeps its copy until it next starts; it cannot use it while
  down. A laptop's shares to a desk on a server have no source here, so they
  are not kept fresh and do not move with the computer; the laptop push has no
  window entry since the pane import was retired (deferred). The host browser
  may ask its OS keychain for permission when a Chromium source is read.

| Boundary | Proof | Platform |
| --- | --- | --- |
| Opening the pane or Settings reads no store; Add Cookies reads site names once | `session/cookie_lends/tests.rs` `add_cookies_reads_the_browsers_only_when_it_opens`; `ui/tests/cookie-lends.test.tsx` | Unix |
| A press shares only the site and its subdomains, lands as a row, and no value reaches the room or tape | `session/cookie_lends/tests.rs` `pressing_a_site_shares_it_and_it_lands_as_a_row_without_a_value_anywhere` | Unix |
| The teammate is told the site names, once per change, never a value | `session/cookie_lends/tests.rs` `the_teammate_is_told_the_sites_it_holds_cookies_for_never_the_values` | Unix |
| Keep fresh copies again only when the source changes, and stops reading when off | `session/cookie_lends/tests.rs` `keep_fresh_copies_again_when_the_site_changes_in_the_source` | Unix |
| Ends takes a share back on time, across a restart | `session/cookie_lends/tests.rs` `ends_takes_a_share_back_on_time_even_across_a_restart`; `tests/desk/cookie_lends.rs` `shares_survive_real_desk_restarts_and_one_whose_end_came_meanwhile_is_taken_back` | Unix |
| Shares move into the computer when it turns on and back when it turns off | `session/cookie_lends/tests.rs` `shares_move_into_the_computer_when_it_turns_on_and_back_when_it_turns_off` | Unix |
| A switched-off source is read by no path, even one discovered before | `session/cookie_lends/tests.rs` `a_switched_off_source_is_never_read_by_any_path` | Unix |
| A Chromium source is read over a DevTools pipe, never a debugging port, from a copy only the person's user can open; where the pipe is not wired (Windows) a Chromium browser is listed as unreadable and no source | `computer/cookies.rs` `read_chromium_opens_no_debugging_port`, `staging_dir_is_private`, `a_chromium_browser_is_blocked_where_its_pipe_is_not_wired`; `computer/cookies/devtools.rs` `a_pipe_message_is_its_json_ended_by_one_nul_and_reads_back_however_it_is_cut`, `an_answer_of_exactly_the_limit_is_read_and_one_byte_more_is_refused`, `every_pipe_end_is_close_on_exec_from_the_call_that_opens_it` | Unix but the third |
| Against a real Chromium on a jar of its own (never the person's), only the chosen site's cookies are kept, and a read that times out or is dropped leaves no browser process or staged copy | `computer/cookies/lending/tests.rs` `a_real_chromium_jar_gives_only_the_chosen_site_and_leaves_nothing_behind` (ignored; run by hand with `HOTLINE_COOKIE_PIPE_BROWSER`) | Unix |
| A copy left by a desk that died mid-read goes at the next start or read; a copy in another running desk's read, or any desk's within its grace, is never taken | `computer/cookies.rs` `a_copy_left_by_a_desk_that_died_mid_read_goes_at_the_next_sweep`, `the_sweep_takes_only_copies_no_running_desk_holds`, `a_fifo_under_the_locks_name_holds_up_no_sweep`, `a_stuck_sweep_holds_a_read_up_only_for_its_deadline` | Unix |
| The copy decrypts with the browser's own key on Chromium 158 and later (macOS); the instance resolves no host name; a whole jar arrives over the pipe, and the read's deadline holds against a browser that never stops writing; a browser that gives back none of its live cookies is said to be unreadable, only a host that refuses its files is told to check access, and a site with nothing live says it has no current sign-in | `computer/cookies.rs` `the_copy_keeps_the_browsers_own_cookie_key`, `the_copy_is_read_with_no_name_resolving`, `an_empty_answer_over_live_cookies_says_the_browser_could_not_be_read`; `computer/cookies/devtools.rs` `an_answer_larger_than_a_pipe_buffer_arrives_whole`, `a_browser_that_never_stops_writing_still_meets_the_deadline`; `computer/cookies/lending/tests.rs` `a_browser_that_will_not_read_its_copy_is_said_to_be_unreadable`, `only_a_refused_browser_is_told_to_check_its_access`; `wire/tests/cookie_asks.rs` `use_cookies_from_a_browser_signed_out_since_says_it_has_no_current_sign_in` | Unix |
| Add Cookies offers only sites with a session cookie or one not yet expired | `computer/cookies/lending/tests.rs` `a_site_whose_cookies_have_all_expired_is_not_offered` | — |
| A quit browser's session cookies are read; only the staged copy's preferences are changed | `computer/cookies.rs` `the_staged_copy_keeps_last_sessions_session_cookies`, `a_quit_browsers_session_cookies_are_read` (ignored; run by hand with `HOTLINE_COOKIE_PIPE_BROWSER`) | Unix |
| The person's real browser reads through the shipped path, with counts for chosen sites and never a value; run on each new Chromium major | `computer/cookies.rs` `reads_a_real_browser` (ignored; `HOTLINE_COOKIE_TEST_BROWSER`, `HOTLINE_COOKIE_TEST_SITES`) | Unix |
| In Use lists every holder and its sites | `session/cookie_lends/tests.rs` `in_use_lists_every_teammate_holding_cookies_with_its_sites`; `ui/tests/cookie-lends.test.tsx` | Unix |
| Only the desk and owner seats share, list, switch sources or see holders | `wire/tests/seats.rs` `only_the_desk_seat_may_share_host_cookies` | — |
| An old import reads as a row a site, and Remove names its exact domains | `session/tests/computer.rs` `an_old_import_is_a_row_a_site_and_remove_takes_its_domains_back` | Unix |

## Accounts: more than one of any provider (epic-25)

An account is a provider credential: a pasted key, a provider sign-in, or a
keyless server URL, each with its own id, its own name and its own secret in
the vault (`vault/secrets.json` for keys, `vault/logins/<id>/` for sign-ins,
the base URL for a local server). Any provider can have several. Nothing
about an account's secret changes: what a second account adds is a second
secret in the same places, never a copy of the first.

- **Choosing.** A model id names its account when its provider has two or
  more: `provider#<credential id>/model`. With one, it is the plain
  `provider/model` it always was, which runs on the provider's default
  account (the first created that still works), so a room from before
  accounts behaves exactly as it did. `models.list` gives every choice its
  account's id, name, kind and whether the provider has others; never a
  secret. The phone sees the same list through the seat it already had.
- **Running.** Every turn, retry, chapter note, call on the teammate's model
  and picture the teammate asks for resolves the account its model names, and
  only that account (`session::account_keys`, `Vault::account_auth`). The
  account's auth stands in for its provider's for that turn, so everything
  the turn asks of that provider goes to that account.
- **No fallback.** A teammate whose named account is revoked, deleted, or
  has lost its secret does not run: its turn fails with a notice saying the
  account is no longer connected and that it will not move on its own. It is
  never run on the provider's other account unless the person picks it. An
  account id belonging to a different provider is refused the same way.
- **Switching.** A switch made while a turn runs lands on the next turn: the
  running turn resolved its account when it started. A move to another
  account is a new history origin, so one account's opaque reasoning is not
  handed to another's.
- **Room-level work.** Voice and pictures with no teammate behind them use
  each provider's default account, as before.

| Boundary | Proof |
| --- | --- |
| One account keeps plain ids; two list each model once per account, ids naming their account, in creation order; revoking one returns to plain ids | `vault.rs` `two_accounts_of_a_provider_list_its_models_once_each_by_account` |
| An account answers only by its own id; revoked, deleted and unknown ids are nothing | `vault.rs` `each_account_answers_by_its_own_id_and_never_for_another` |
| A teammate's pictures draw on its own account, and on none of the provider's once that account is gone | `imagegen/providers.rs` `a_teammates_gone_account_takes_its_provider_out_rather_than_falling_back` |
| A plain id runs on the default account; a named one on that account for the whole turn; a gone or foreign account is refused | `session/tests/accounts.rs` |
| Over the wire: two accounts list apart with no secret in a choice; a teammate on a revoked account does not run and is not moved | `tests/desk/accounts.rs` `two_accounts_list_their_models_apart_and_a_teammate_on_a_revoked_one_does_not_run` |

### Switching a teammate's agent (task-287)

`session.set_backend` moves a teammate to another agent (Hotline Agent or an
installed harness), with a model when one is named. It is an owner action on
the desk and on the owner phone: a harness runs its own shell outside the
wall, so moving a teammate onto one widens what it reaches. A companion phone
is refused it (`forbidden`, with where to do it), and only the desk's and the
owner's hello offer `agentSwitch`, so a companion's picker keeps to the
models of the agent the teammate runs on now. A harness that is not installed
or not signed in is refused with what is missing, and the phone sees only
that it is not ready (`backends.list` already hides the reason from it).

- The record changes at once. A turn in progress is stopped first, the way
  the person's Stop stops it, and the conversation says so in one line
  ("Stopped Google Antigravity's run to switch to Claude Code."); the live
  session then restarts on the new agent at once, which ends the old agent's
  process, so a run whose agent ignores the cancel cannot hold the teammate.
  Nothing asks to confirm.
- Until the restart, the session still up is the old agent's
  (`SessionInfo.backendId` says which). The roster draws the teammate with
  the agent its record names, that agent's models and settings, never the
  old one's; a model the record's agent does not list is refused, and a
  model picked meanwhile is kept for the new agent's start, never sent to
  the old agent's session.
- The new agent's saved session is withdrawn before it starts, so a teammate
  that goes A→B→A starts fresh on A, seeded from the chapter like any new
  session, and never reopens a stale session of A or reports it Restored.
- A Hotline Agent model named in the switch must be one the desk lists, and
  runs on the account it names, as in Accounts above.

| Boundary | Proof |
| --- | --- |
| An idle teammate moves at once; the agent's old session is withdrawn; nothing is cut short | `wire/tests/models.rs` `session_set_backend_moves_an_idle_teammate_and_withdraws_the_agents_old_session` |
| Stop on an agent that does not end its turn within 5 s ends the agent's process, says so in one line and starts the teammate again in the same conversation; a turn that stopped in time is left be | `session/tests/switching.rs` `stop_on_an_agent_that_does_not_stop_ends_it_and_the_teammate_answers_straight_after`, `a_turn_that_stops_in_time_is_not_ended_by_hotline` |
| A busy teammate's run is stopped as Stop stops it, said in one line, and it moves at once; a line said after goes to the new agent; Stop pressed meanwhile reaches the live run | `session/tests/switching.rs` `picking_another_agent_mid_turn_stops_the_run_and_moves_at_once`, `a_line_said_right_after_a_switch_mid_turn_is_answered_by_the_new_agent`, `stop_while_a_switch_is_on_its_way_stops_the_run_that_is_live`; `wire/tests/models.rs` `session_set_backend_moves_a_busy_teammate_at_once` |
| A session still on the old agent offers the new agent's models, and an old agent's model is never sent to the new one | `wire/tests/models.rs` `a_session_still_on_the_old_agent_offers_the_new_agents_models`; `session/tests/switching.rs` `a_live_session_says_which_agent_it_runs_on` |
| An agent not ready, or not there, is refused and nothing changes | `wire/tests/models.rs` `session_set_backend_refuses_an_agent_that_is_not_ready_or_not_there` |
| A companion phone cannot move a teammate to another agent, and its hello does not offer it; the desk and the owner can | `wire/tests/seats.rs` `a_companion_may_not_move_a_teammate_to_another_agent`; `remote/tests/phone.rs` `the_owner_hello_says_what_kind_of_desk_and_which_version` |

The picker lists each agent's models before a teammate runs on it. The
list is the one the agent last reported here (`cache/acp-models.json`): a
teammate's session records it as it opens, and when the desk starts (and
when the picker asks, or a teammate's menu or pane opens) each agent Hotline
names (its native CLIs and the ones it adapts) and each that has answered on
this machine before, with no list from the last day, or no modes and no look
in the last day, gets one quiet look (`driver/acp/models.rs`). An agent that
refuses the session until it is signed in is recorded as wanting sign-in; the
switcher then offers Sign in, which signs the agent in from its row without
moving a teammate ([Signing an agent in from the switcher](#signing-an-agent-in-from-the-switcher)).
The look itself never signs anything in. The look starts the agent's own launch in an empty
folder of its own (`cache/acp-look/<id>`, a plain id only), offers no file,
terminal or auth capability, opens a session naming no MCP servers, reads the
model picker, modes and settings, closes the agent's input, gives it three
seconds to leave by itself (Claude Code then clears its own entry in
`~/.claude/sessions` and its socket) and kills the process group. It never
sends a prompt, so it spends nothing and runs no tool; one look at an agent
at a time, bounded at a minute, and a failed look waits a day like a good
one. The agent still reads its own
configuration and sign-in as any start does.

| Boundary | Proof |
| --- | --- |
| A look that runs out of time ends the agent's whole process group | `driver/acp/models.rs` `a_look_that_runs_out_of_time_ends_the_agents_whole_process_group` |
| A look offers nothing, names no servers, never prompts, and reads only the session's pickers: models and modes | `driver/acp/models.rs` `a_look_offers_nothing_and_reads_the_models_and_modes_without_a_prompt` |
| An agent with no modes is looked at again at most once a day | `driver/acp/models.rs` `an_agent_with_no_modes_is_due_a_look_once_a_day` |
| A look that meets "sign in first" records it, and a session opening clears it; the list stays | `driver/acp/models.rs` `a_look_that_meets_sign_in_marks_it_until_a_session_opens` |
| Only a plain id names a look folder; an empty report keeps the last list | `driver/acp/models.rs` `only_a_plain_id_names_a_look_folder`, `an_agents_reported_models_are_kept_and_an_empty_report_keeps_them` |

## A harness login's plan, read out of band

The model picker shows how much of each harness login's plan is used. The
desk reads it per login, not through a teammate: when the desk starts (each
login some teammate runs on, a few seconds apart), every ten minutes while it
runs, when a session starts and the kept reading is a quarter of an hour old,
and when the picker opens and it is two minutes old (`session/plan.rs`). Two
reads of one login at once are one. No read sends a prompt or calls a model,
and nothing a teammate runs is touched. Readings are kept in
`cache/plan-usage.json`: windows, percentages, resets, the plan's name and a
count of banked resets, never an account id, an email or a credential. The
same read of Claude Code or Codex lists the harness's models with each one's
effort levels (`driver/acp/catalog.rs`), and is also due when that list is
nine minutes old; the list is kept in `cache/acp-models.json` beside what
the agent's sessions offered: model ids, names, descriptions and levels,
nothing of the account.

- **Claude Code** (`driver/acp/plan/claude_cli.rs`): the `claude` found on the
  desk's PATH is started in stream-JSON mode in an empty folder
  (`cache/plan-read/claude-acp`), with the environment the desk gives Claude
  Code teammates, `--no-session-persistence`, hooks off, no MCP servers
  (`--strict-mcp-config`, claude.ai's servers off). It is sent two control
  requests, `initialize` (whose answer lists the models) and `get_usage` with
  `skip_behaviors`, never a user message; its stdin is then closed, and a child still running after two
  seconds, or one that has not answered in fifteen, is killed with its
  process group by the id it was spawned with. The CLI reads its own login
  and asks claude.ai's usage endpoint itself.
- **Codex** (`driver/acp/plan/codex_server.rs`): `codex app-server`, started
  the same way (`cache/plan-read/codex-acp`), is sent `initialize`,
  `initialized`, `account/rateLimits/read` and `model/list` (a page at a
  time, twenty at most), and ended the same way. When it
  cannot be started or does not answer, the reading is the last one in
  Codex's own session logs (`driver/acp/plan/codex_log.rs`), which are also
  read after every turn.
- **Grok Build** (`driver/acp/plan/grok_cli.rs`): the CLI teammates are
  started with (`grok agent stdio`, or `cursor-agent` as resolved in
  docs/sessions.md, "Grok Build") is started the same way
  (`cache/plan-read/grok-build`), sent `initialize` and `_x.ai/billing`
  (Grok 1.x answers it), and, only when that is unknown (-32601),
  `_x.ai/account/usage` (Grok Build 2.0), all with no parameters; never
  `authenticate`, `session/new` or a prompt. It is ended the same way. The
  CLI reads its own sign-in. The desk reads no Grok sign-in: through 0.51 it
  read `auth.json` in the Grok home (or `GROK_AUTH`) and sent its token to
  xAI's billing endpoint when the CLI could not say; that read and that
  request are gone, and a CLI that cannot say (signed out, too old, slow)
  is no reading. What the desk reads of the Grok home now holds no
  credential: `models_cache.json` (Grok 1.x's model list, read only while
  the legacy CLI is the one in use); `config.toml` and
  `managed_config.toml` (and `/etc/grok/managed_config.toml`), parsed as
  TOML for `[ui] permission_mode` and `[ui] yolo` only, for the warning in
  docs/sessions.md; and `requirements.toml` (and
  `/etc/grok/requirements.toml`) for `[ui] disable_bypass_permissions_mode`
  and `[ui] yolo` only (`driver/acp/grok_settings.rs`). For the legacy
  Cursor CLI, `approvalMode` in `~/.cursor/cli-config.json`.
- **Google Antigravity** (`driver/acp/plan/agy_usage.rs`): the `agy`
  binary its teammates run on (`agy acp`, 1.5.26 or later, the person's
  own, chosen in `driver/acp/registry.rs`) is run as `agy usage --json` in an empty folder
  (`cache/plan-read/antigravity-acp`), with the environment those teammates
  get (the desk's own `HOME`), `AGY_CLI_DISABLE_AUTO_UPDATE=true`, no stdin,
  ten seconds and 256 KB of stdout; one still running is killed with its
  group. Sessions and the read both use the CLI's own profile
  (`~/.gemini/antigravity-cli`), so the quota is the sessions' sign-in's.
  The desk reads, copies and keeps no token. While the teammates run on the
  registry's packaged server (no `agy` new enough of the person's own),
  nothing is read. Its
  stderr is kept only to tell "not signed in" and "too old" apart, in one
  line of the desk's log in the desk's own words; nothing it writes is
  logged or shown. Choosing the `agy` asks each candidate `agy --version`
  once per file, with the same no-update variable, no stdin and a
  three-second bound.

| Boundary | Proof |
| --- | --- |
| `agy usage` runs once, with the binary and `HOME` the sessions run on, no stdin and no update; a slow one is killed with its group; signed out, too old, failed or garbled is no reading | `driver/acp/plan/agy_usage.rs` `the_quota_is_read_with_the_agy_and_home_the_sessions_run_on`, `agy_is_asked_once_without_updating_with_the_teammates_environment`, `a_slow_agy_is_killed_when_its_time_is_up_with_what_it_started`, `signed_out_older_failing_or_garbled_agy_is_no_reading` |
| A failed `agy usage` is logged in the desk's words, never its own | `driver/acp/plan/agy_usage.rs` `why_a_failed_agy_gave_nothing_is_said_in_the_desks_words_never_its_own` |
| The Claude CLI is sent only control requests, never a user message, and exits when its stdin closes; a login without plan limits is no reading | `driver/acp/plan/claude_cli.rs` `the_cli_is_asked_its_account_and_usage_and_nothing_else`, `a_login_whose_plan_limits_do_not_apply_has_no_reading` |
| A CLI that never answers is killed, its group with it, when its time is up | `driver/acp/plan/claude_cli.rs` `a_cli_that_never_answers_is_killed_when_its_time_is_up` |
| `codex app-server` is greeted and asked only its rate limits and its models; one that cannot be reached leaves the reading to Codex's logs | `driver/acp/plan/codex_server.rs` `the_app_server_is_greeted_then_asked_its_rate_limits_and_models`; `driver/acp/plan.rs` `codex_is_read_from_its_app_server_and_from_its_logs_when_that_cannot_be_reached` |
| The Grok CLI is greeted and asked only its billing, then its account's use when billing is unknown; never a sign-in or a session; it exits when its stdin closes, or is killed when its time is up | `driver/acp/plan/grok_cli.rs` `the_cli_is_greeted_then_asked_its_billing_and_nothing_else`, `grok_build_2_is_asked_its_account_usage_once_billing_is_unknown`, `a_cli_that_never_answers_is_killed_when_its_time_is_up` |
| A Grok CLI that cannot say gives no plan, and nothing else is asked: the desk reads no Grok sign-in | `driver/acp/plan.rs` `grok_is_read_from_its_cli_only` |
| The room reads only the logins its teammates run on, each once a round and not while its reading is fresh; Hotline Agent's is never read | `session/tests/plan.rs` `the_desk_reads_each_login_its_teammates_run_on` |

## Tools across a Space

A card on the reached desk waits five minutes; an operation then starts
within one minute of its permit. A server permit to upload a teammate
snapshot expires in ten minutes. Each receiving desk checks both
elapsed time and its own wall clock so that suspension cannot leave a
stale approval valid. Moving the wall clock before the request invalidates
it. Both paths are exercised after simulated sleep in the membership tests.

An authenticated peer attests to its own teammate and the original user
message id. Only consent to a peer whose runtime you trust. The receiving
desk can verify a desk key and a current, signed admission. It cannot prove
which model is running inside that desk. The home runtime allows a direct,
live conversation turn and rejects a job, inbox wake, retry, call thread,
subagent and delegated work. Its capability ends on interruption. A
harness's permission mode, including Antigravity Always approve, has no
authority over another desk's local consent.

Membership alone lets nothing run: the reached desk's one setting does,
[Working on another desk](#working-on-another-desk). The setting, the
card's answers and the activity view are restricted to the seats that
section names, including when the UI is viewing a server. Removing a
member or replacing an admission ends what its teammates have waiting or
running. A stopped connection cannot transfer a question to its
successor. An interruption after a write or during a command may leave
the outcome uncertain: the teammate is told the operation may have run,
and looks before it repeats it.

The tools are the reached desk's own (`hotline-tools`), opened under the
asking teammate's reach, which its desk sends with each request and the
reached desk applies. With Whole machine on they are opened on the
user's home folder with whole-machine reach: they have that loop's
protections and no filter for hidden paths or credential files. With it
off (and for any request that says no reach) they are opened on the
teammate's own folder in the reached desk's `workspaces` folder with
workspace reach: the file tools refuse an absolute path, `..` or a link
out of it, and a command runs in the confined shell the loop uses, or
not at all where that loop has none. The folder has no recorded
directory identity: its root is refused if it is a link, and only a
whole-machine actor on that desk can replace it with another directory,
since the confined shell cannot write the folder that holds it. What a
teammate reads or a command prints can become part of its ordinary
conversation history and reach its provider. A tool's answer and the
sentence it fails with come from the other desk: the asking desk returns
them as the tool's result, bounded at 256 KiB, and returns a refusal by
the desk itself only as one of its own fixed sentences.

The two-process test in `remote/tests/link/members/project/processes.rs`
also checks that an identically named file at the sender stays unchanged.
A test driver controls the turn so no inference account is needed.

The agent trials exercise the same tools and a second copy of the file
on the originating desk. The normal suite drives the in-process Rig agent against a
loopback model. On macOS the opt-in `codex_uses_only_the_granted_copy`
and `claude_uses_only_the_granted_copy` tests in `project/clients.rs`
use installed ACP clients. Set `HOTLINE_TEST_ADAPTER` to the absolute
JavaScript entry point of the corresponding local adapter and run that
one ignored test. The client gets a disposable profile and local model
responses, with network access limited to loopback. These tests exercise
tool arguments, routing and results. They cannot establish how a paid
model would choose to use the tools.

### Working on another desk

- One setting on the desk that is worked on, desktop or server: Always
  allow, Ask every time, Never allow. A new desk starts on Ask every
  time. An existing Never stays in force. A legacy Always without a
  verifiable admission requires confirmation again. Each desk keeps
  it in its own `desk-work.json` and enforces it alone. `desks.work`
  reads and changes it from the person's own seats on that desk: its own
  window, the person's phone, and any desktop of the Space that opens it
  as owner, each proved by its device's key and admission (decided
  2026-12-15: "Any desk settings should be able to configure all devices
  in the space (as an owner)."). A companion phone, an older owner grant,
  a linked desk and a desk's teammate-only link are refused, and a server
  never holds a seat on another desk. No frame on a desk link reads or
  writes the setting. The same private file holds the last twenty changes,
  each with old and new choices, time, and the setter's name and device
  reference. The desk commits both together before allowing work. A
  changed local admission clears prior attribution and resets Always to Ask,
  and so does leaving the Space. While the desk is in a Space whose member
  list cannot be read, the setting is refused before its file is read, with
  no default, so nothing reads it as Ask and nothing changes it until the
  list reads again.
  An owner pairing alone is insufficient. The signed kind, key and admission
  must still match at dispatch and when a work snapshot is sent.
  Older window pairings require proof from the admitted desktop over
  its authenticated channel, bound to both admissions and this root.
  Membership updates and owner decisions are serialized through commit.
  Only signed owner phones are counted or notified about work.
- Both the picker and a card require confirmation before Always allow.
  Cancel has focus. The warning covers every present and future teammate
  on the other desks of this Space. Each stays in its own folder unless it
  has Whole machine. The warning names the account and warns of access to
  saved secrets, including Hotline's keys on a server. A notification
  carries no operation or approval. An unlocked owner can grant this access
  alone, including on the requesting desktop.
- Under Ask every time the source of every permit is the person's answer
  to a card on the desk that is worked on. The asking desk never carries
  the card or the answer: a window or phone reads it from the worked-on
  desk over its own seat there. Every seat of the person's that is
  connected is offered the card; the first answer wins, the others are
  told who answered, and a later answer to the same card is refused with
  that, so nothing runs twice. Always allow on a card sets the setting,
  and every seat that may change the setting may press it:

  | Seat on the worked-on desk | Deny | Allow once, or for a time | End a time | Always allow | The setting | Recent activity | What runs now, Stop |
  |---|---|---|---|---|---|---|---|
  | The desk's own window | yes | yes | yes | yes | yes | yes | yes |
  | The person's phone | yes | yes | yes | yes | yes | yes | no |
  | A desktop of the Space opening it as owner, the asking desk's included | yes | yes | yes | yes | yes | yes | no |
  | An older owner grant, a companion phone, a linked desk, a teammate-only link | no | no | no | no | no | no | no |

- Allowed for a time (15 minutes, 1 hour, 8 hours or 1 day) is off by
  default and given only by an answer to a card. It names one teammate of
  one desk under the admission of both desks the card was raised on, and
  the reach the card showed: the same teammate asking for Whole machine
  after an answer for its own folder raises a card. The worked-on desk
  holds it in memory and checks it at each request and again before the
  operation starts, so a restart forgets it and a teammate, its desk or a
  peer cannot extend it. A change of the setting, a Deny to that
  teammate, its leaving the roster, a new admission, or End in Settings
  ends it; End also stops what that teammate runs. Running out of time
  starts nothing more and lets a started operation finish within its own
  deadline. With the link or the Space's communications off nothing runs
  under it; back on under the same admissions, the rest of the time
  stands.
- The one list of waiting cards gives no seat anything new. A window or
  phone reads and answers each card on the desk that holds it, over the
  seat it already has there, with that desk's own checks; no desk relays
  another's card.

  One guard stays from Beta 5: nothing running as a teammate answers. A
  teammate has no tool that answers a card or changes the setting, and
  every link seat is refused. Beta 5 also kept Always allow to the desk's
  own window and the phone, and refused the asking desk's own window
  outright. Both are gone: the asking desk's window belongs to the same
  person, and a server has no window of its own, so its cards are always
  answered on another device.
- Remove a lost owner immediately. Each target enforces that removal
  when its signed list catches up. It cannot undo earlier actions. Check
  settings and Recent activity on every desk and replace exposed keys.
  Never allow stops tracked work and refuses further work. A Whole machine
  shell is trusted as the account itself and can alter the settings file or
  impersonate the account, even though the teammate API cannot.
- With nobody of the person's connected to a desk on Ask every time, its
  card waits five minutes for one to connect, a phone that gets its
  notices is sent one, and then the request is refused saying nobody who
  could answer was connected. `desk_list` says so first, from the
  desk's own count of watching seats and push targets
  (`_meta.work.ask` in its listing).
- A teammate on another desk has the seven tools of the desk's own loop
  and nothing else: `ls`, `read`, `grep`, `glob`, `write`, `edit`,
  `shell`. A call names one and carries only arguments that tool names.
- The card shows the call: the command and the folder it starts in, a
  read's or a listing's path, a search's pattern and where it looks, a
  write's path and text, an edit's path with the text it removes and
  adds. A write says whether it can replace an existing file. An edit
  says whether it replaces every match. The target supplies the effective
  values including defaults. The call that waits is the value that runs.
  Line ranges, search limits and timeouts are omitted. A command over 2 KiB or 20 lines, or with a control
  character other than newline and tab, is refused before a card, and
  so is a write or an edit of more than 64 KiB; the window never cuts a
  line without counting it. Bidirectional and
  zero-width characters are drawn as their code points.
- The receiver checks, for every request and whatever the setting: the
  Space root, both signed admissions, the peer's key, that both desks
  announce `desk-tools-v1`, that the teammate is on the peer's roster and
  not archived, the live link generation, and a five-minute consent
  window on both clocks. Allow once covers the one operation the card
  showed. The setting is read again before an operation starts and
  after it ends: a change to Never allow, or from Always allow to Ask
  every time, holds for every operation not yet started, and Never allow
  ends running ones.
- Never allow, Stop and a closed link kill a running command's process
  group. A new admission of either desk, the member leaving the Space,
  and the teammate leaving its desk's roster or being archived end what
  that teammate has waiting.
- An ask costs the desk little. Nothing is written until the operation
  is permitted. After a Deny or an unanswered card the same teammate is
  refused for 60 seconds with no card and no push. A card sends one
  push, and one teammate at most one every 30 seconds. Eight operations
  at most wait on one card. The journal keeps the newest 2,000 rows and
  none older than 90 days, pruned as rows are added.
- A command gets `HOME`, `USER`, `LOGNAME`, `SHELL`, `PATH`, `LANG`,
  `LC_*`, `TMPDIR` and `TERM=dumb`, never the desk's own environment or
  a teammate's shell secrets. It ends after two minutes, or after its
  own `timeout_seconds` up to ten. Only the last 60 KiB of each output
  stream is held while it is read. A file tool whose path is inside
  Hotline's data folder, which holds the setting, is refused whatever
  the setting is.
- Recent activity keeps what ran, for the person: the command cut to 500
  characters and its folder, or a file tool's path, for permitted
  operations only and only for the newest 20. Older pages keep outcomes.
  Timestamp ties use descending operation id throughout. It is a table of
  `desk-operations.sqlite3` in the worked-on desk's data folder, mode
  0600, outside the backup allowlist and the room log. `desks.access`,
  `desks.stop`, `computerAccess`, and `desks.activity` are readable by the
  person's owner seats (`Seat::Desk`, `Seat::DesktopOwner`,
  `Seat::PhoneOwner`, with remote seats rechecked via `owns_work()`); a
  peer's status request reads another table.
- Folder grants from earlier builds are not honoured. `desk-access.json`
  stays on disk and is never read: the setting alone decides.
- Residual risk. This is the widest thing a linked desk can be given: a
  command runs as the desk's user with no sandbox, so a permitted
  teammate reaches everything that user does. The file tools have no
  folder root either, and no filter for hidden paths or credential
  files: `desk_read` opens `~/.ssh/id_ed25519` if the user can. That
  includes Hotline's own files: a search that starts above the data
  folder walks into it, and a command can
  rewrite `desk-work.json`, the journal or anything else in the data
  folder, so Allow once for a command is trust in that command, and one
  permitted command can set the desk to Always allow. Always allow
  covers every later operation of every teammate unseen, and a desk
  joining the Space later is covered too. A time allowed covers every
  later operation of one teammate unseen until it ends, up to a day; with
  Whole machine that is every command it can run as the desk's user, and
  what it changes outlives the time. The desk verifies the peer
  desk and its admission, not which model or prompt is behind the
  teammate, so a prompt injection on any desk of the Space reaches a
  desk on Always allow. The default, Ask every time, lists every desk
  in a Space to its teammates, and each ask can interrupt the person. An
  answer from the phone or from any desktop of the Space can set Always
  allow, on a server too. Output returns to the teammate's
  conversation and its provider. A command line kept for Recent activity
  can hold a secret the teammate typed into it. The refusal after a Deny
  and the push floor are kept in memory, so a restart forgets them. A
  teammate on Codex has 60 seconds, Codex's own bound on a tool call,
  not the card's five minutes.

| Invariant | Test |
|---|---|
| Every desk starts on Ask every time, a server too, and nothing runs before an answer | `remote/tests/link/members/project/work.rs` `every_desk_starts_on_ask_every_time_a_server_too`; `remote/link/project/work.rs` `every_desk_starts_on_ask_and_a_file_that_is_no_setting_reads_as_never` |
| Never allow refuses in one sentence, lists nothing, records nothing and ends a waiting card | `remote/tests/link/members/project/work.rs` `never_allow_refuses_in_one_sentence_and_the_desk_is_not_listed` |
| Ask every time raises one card a teammate; Allow once runs only what it showed, and the next asks again | `remote/tests/link/members/project/work.rs` `ask_every_time_raises_one_card_a_teammate_and_allow_once_runs_only_what_it_showed` |
| Allowed for a time, one teammate works with no card at the reach the card showed, until it is over; another teammate, and a wider reach, still ask; the setting does not change | `remote/tests/link/members/project/work.rs` `allowed_for_a_time_a_teammate_works_with_no_card_until_it_is_over_and_changes_no_setting`; `remote/tests/link/members/project/reach.rs` `a_time_allowed_in_its_own_folder_lets_nothing_reach_past_it` |
| End stops what a teammate allowed for a time runs, and a new setting or leaving the roster ends the time | `remote/tests/link/members/project/work.rs` `a_time_ended_early_stops_what_runs_and_a_new_setting_or_leaving_the_roster_ends_it` |
| Deny refuses what waits, is refused again for a minute with no card, then asks again; nothing denied is recorded | `remote/tests/link/members/project/work.rs` `deny_refuses_what_waits_cools_for_a_minute_and_then_asks_again` |
| A card nobody answers expires, says so, and counts as a no for the next minute | `remote/tests/link/members/project/work.rs` `a_card_nobody_answers_expires_says_so_and_cools_for_a_minute` |
| Always allow on the card sets the setting, runs what waits and survives a restart | `remote/tests/link/members/project/work.rs` `always_allow_on_the_card_sets_the_setting_runs_what_waits_and_survives_a_restart` |
| Always allow raises no card, Recent activity says what ran, and back on Ask every time a read asks like a command | `remote/tests/link/members/project/work.rs` `always_allow_set_in_settings_raises_no_card_and_recent_says_what_ran` |
| A change to Ask every time or Never allow holds for what has not started; Never allow ends a running command and Ask every time lets it finish | `remote/tests/link/members/project/work.rs` `changing_the_setting_stops_what_was_let_through_but_not_started_and_never_ends_a_running_command` |
| Nothing a linked desk sends changes the setting or answers its own card | `remote/tests/link/members/project/work.rs` `nothing_a_linked_desk_sends_changes_the_setting_or_answers_its_own_card` |
| Any seat of the person's answers, the asking desk's window included; the first answer wins, a later one is refused saying who answered, and Always allow is the setting | `remote/tests/link/members/project/work.rs` `any_seat_of_the_persons_answers_the_first_answer_wins_and_always_is_the_setting`; `remote/tests/link/members/project/server.rs` `the_first_answer_wins_across_a_phone_and_a_desktops_window` |
| Only the desk's window, the person's phone and a desktop of the Space opening it as owner read or change the setting, answer a card or read Recent activity; a companion, an older grant and a link reach none of them | `wire/tests/kinds.rs` `working_on_another_desk_is_set_and_answered_only_by_the_persons_own_seats`; `remote/tests/link/members/project/server.rs` `a_link_a_companion_and_a_teammate_never_answer_set_or_read_a_servers_work` |
| A server hosts each of the seven tools under Ask every time, its card answered from the person's phone | `remote/tests/link/members/project/server.rs` `a_server_hosts_each_tool_under_ask_with_the_owners_phone_answering` |
| A desktop of the Space changes a server's setting from its window, the change is recorded with its name, and it survives a restart | `remote/tests/link/members/project/server.rs` `an_owners_desktop_sets_a_servers_setting_from_its_window_and_it_survives_a_restart` |
| Never allow on a server refuses with its reason | `remote/tests/link/members/project/server.rs` `never_allow_on_a_server_refuses_with_its_reason` |
| With nobody of the person's connected, a card waits for one, `desk_list` says so, and the refusal says who was missing | `remote/tests/link/members/project/server.rs` `with_nobody_of_the_persons_connected_the_ask_waits_for_one_then_says_who_was_missing`; `remote/tests/link/members/project/work.rs` `a_desktop_whose_window_is_closed_with_no_phone_is_listed_as_nobody_there_to_ask` |
| With Whole machine off a teammate stays in its own folder on a server | `remote/tests/link/members/project/server.rs` `with_whole_machine_off_a_teammate_stays_in_its_own_folder_on_a_server` |
| Recent activity on a server is read by the person's seats only, a page at a time, and the setting's changes are kept | `remote/tests/link/members/project/server.rs` `recent_activity_on_a_server_is_read_by_the_persons_seats_a_page_at_a_time`; `hands/journal.rs` `recent_activity_pages_and_retains_text_in_id_order_when_timestamps_tie; remote/link/project/work/policy.rs setting_and_history_commit_together_or_neither_does` |
| Recent activity pages by when each operation started, so one that finishes while its page is unread is still on it, and says an older page follows only for a row it would show | `hands/journal.rs` `an_operation_finishing_while_its_page_is_unread_is_still_on_it`; `remote/tests/link/members/project/server.rs` `recent_activity_says_there_is_more_only_for_a_row_it_would_show` |
| A desk that leaves its Space reads the setting again, an Always made in it back to Ask every time and a Never kept; a member list that cannot be read refuses before the file is read or a default given, and the setting cannot be changed until it reads | `remote/tests/link/members/project/work.rs` `leaving_the_space_reads_the_setting_as_ask_and_an_unreadable_list_refuses`; `remote/link/project/work/policy.rs` `a_desk_that_left_its_space_reads_its_setting_again_and_never_keeps_always`, `a_member_list_that_could_not_be_read_refuses_and_keeps_the_setting`, `a_list_that_could_not_be_read_refuses_before_any_file_or_default` |
| A server too old to host is named and sent nothing, and an asker from before this hears the sentence it knows | `remote/tests/link/members/project/server.rs` `a_server_too_old_to_host_is_named_and_sent_nothing_and_an_older_asker_hears_the_old_sentence` |
| The card carries each tool's call (command and folder, path, pattern, a write's text, an edit's two texts), what it showed is what changed, and a command or a change too long to read raises no card | `remote/tests/link/members/project/work.rs` `the_card_shows_all_that_allow_once_lets_run_and_a_long_command_is_refused`; `hands.rs` `a_call_too_long_to_read_on_a_card_is_refused_whole` |
| A call is one of the seven tools with only its own arguments; the earlier actions are refused | `hands.rs` `a_call_is_one_of_the_seven_tools_with_only_its_own_arguments` |
| Each of the seven tools answers across the link as the desk's own loop would, refusals included | `remote/tests/link/members/project/work.rs` `each_of_the_seven_tools_answers_across_the_link_as_the_desks_own_loop_would` |
| An old folder grant is not honoured on any setting, its file is left untouched, and a request in the old shape is refused | `remote/tests/link/members/project/work.rs` `an_old_saved_folder_grant_is_not_honoured_and_its_file_is_left_untouched` |
| A teammate that leaves its roster while its card waits is told so, and the card goes | `remote/tests/link/members/project/work.rs` `a_teammate_that_leaves_its_roster_while_its_card_waits_is_told_it_left` |
| Removing the asking desk from the Space ends its card and what it runs | `remote/tests/link/members/project/work.rs` `removing_the_asking_desk_from_the_space_ends_its_card_and_what_it_runs` |
| The phones are told once about a teammate until the floor has passed | `remote/link/project/work.rs` `the_phones_are_told_once_about_a_teammate_until_the_floor_has_passed` |
| A command starts in the home folder, keeps its own deadline, gets a plain environment, returns only the end of a long output and stops with Stop | `remote/tests/link/members/project/work.rs` `a_command_starts_in_the_home_folder_is_bounded_and_stops_when_the_person_stops_it` |
| A bounded pipe keeps only its end while it is read | `hotline-tools/src/shell/tests.rs` `a_bounded_pipe_keeps_only_its_end_while_it_is_read` |
| No file tool reads, lists, searches or changes Hotline's own files, on any setting and before any card | `remote/tests/link/members/project/work.rs` `hotlines_own_files_are_not_read_or_changed_by_a_file_action` |
| What ran is kept cut, for the listed operations only, in a file of the owner's alone | `hands/journal.rs` `what_ran_is_kept_cut_for_the_listed_operations_only_in_a_file_of_the_owners_alone` |

### A server that hosts teammates' work

A Hotline Server runs as the systemd unit's `User=`: the `hotline` service
account, with `HOME=/var/lib/hotline` and its room in
`/var/lib/hotline/room`, or the account the installer chose
(`docs/serve.md`). Work from another desk runs as that user, never root.
With Whole machine on, a teammate reaches what that user reaches and its
paths start in that `HOME`; with it off, it works in
`<room>/workspaces/<desk>%2F<teammate>` and its commands run in
bubblewrap, or not at all where bubblewrap cannot run (a container
without user namespaces, a host without it installed), where the server
lists the file tools without `shell`. Nothing here adds a privilege the
account did not have; it lends the account.

Threats, most serious first:

1. Whole machine on a server on Always allow. The service account owns
   the room. The file tools refuse its data folder, but a command does
   not: it can read the room's keys and, with `--store file`, every
   secret under `<room>/secrets/`, rewrite `desk-work.json`, and act as
   the server. On a server shared with other people, run under the
   person's own account, it reaches their home too. Keep such a server
   on Ask every time, or keep teammates' Whole machine off, which walls
   them in their own folder.
2. A public server on Always allow. Reaching it still takes a desk of the
   Space: a signed admission, a live link and a teammate on that desk's
   roster. The public listener changes none of that. But a prompt
   injection that reaches any teammate on any desk of the Space reaches
   the server's shell with no card, and a server answers on the
   internet with its secrets beside it.
3. A stolen or unlocked owner desktop. Its window can set every desk of
   the Space to Always allow, servers included, answer every card, and
   read every desk's Recent activity. Remove it from the Space as lost or
   compromised: every desk refuses its seat from then on. The change is
   recorded on each desk with that desktop's name.
4. A compromised teammate, or a model following an injected prompt. It
   can ask; it cannot answer, set, or read the record, since no tool does
   and every link seat is refused. Under Ask every time each operation is
   on a card, and Deny cools it for a minute. With Whole machine on and
   a shell on its own desk, it can read that desk's own keys and stand in
   for that desk's window, which is the person's seat: the guard "nothing
   running as a teammate answers" holds for what Hotline offers a
   teammate, not against a teammate that already runs commands as the
   person on a desktop of the Space.
5. Older clients. A Beta 5 phone answers and sets as it did. A Beta 5
   desktop's window answers another desk's card with Deny and Allow
   once, as it did, and has no row for another desk's setting. A Beta 5
   server never hosts: callers name it as too old and send nothing.
| With Whole machine off every file tool stays in the teammate's own folder: an absolute path, `..` and a link out are refused, and the desk's setting beside it is out of reach | `remote/tests/link/members/project/reach.rs` `with_whole_machine_off_every_file_tool_stays_in_its_own_folder` |
| With Whole machine off a command runs in the teammate's folder in the loop's confined shell, or is refused before a card where the desk has none | `remote/tests/link/members/project/reach.rs` `with_whole_machine_off_a_command_runs_in_its_own_folder_in_the_confined_shell` |
| With Whole machine on a teammate still reaches anywhere, and Never allow refuses both | `remote/tests/link/members/project/reach.rs` `with_whole_machine_on_it_still_reaches_anywhere_and_never_blocks_both` |
| The card and Recent activity say the teammate's own folder, and a request that says no reach is walled | `remote/tests/link/members/project/reach.rs` `the_card_and_recent_activity_say_its_own_folder_and_a_request_without_reach_is_walled`; `hands.rs` `a_request_says_its_reach_in_meta_and_one_that_says_none_is_walled` |
| Each teammate on another desk has one folder of its own beside the local ones, never a local teammate's | `remote/tests/link/members/project/reach.rs` `each_teammate_on_another_desk_has_one_folder_of_its_own_beside_the_local_ones` |
| A desk too old to read reach is sent nothing for a walled teammate | `remote/tests/link/members/project/reach.rs` `a_desk_too_old_to_read_reach_is_sent_nothing_for_a_walled_teammate` |
| A desk from before the word is listed as needing an update and sent nothing | `remote/tests/link/members/project/work.rs` `a_desk_from_before_the_word_is_neither_offered_nor_sent_a_command` |
| The tools are offered with their own arguments and a desk, only in a direct turn, and only a teammate of the asking desk's roster asks | `remote/tests/link/members/project.rs` `a_user_turn_reaches_the_other_desk_through_mcp_without_a_second_model`, `desk_teammate_and_direct_turn_are_all_required` |

### Space computer placement

- Default off for hosts and teammates. A paired desktop can configure a
  server. Offering a physical desktop and resuming work there require its
  own window. Neither a phone nor an older owner grant can place work.
  The ordinary persona editor cannot mint or replace a workload id.
- Where a teammate's computer runs is chosen by its controlling desk, from
  the desk itself or a paired desktop: `spaces.place` and `spaces.placement` are
  refused to a phone (`wire/seat.rs`). Automatic and a desk chosen by
  hand end in the same plan, and a plan gives a controller nothing on a
  host: the host checks its own offer and capacity again on every start
  (`a_peer_cannot_place_a_computer_on_a_desk_that_does_not_offer`). A
  desk is changed only by hand. The controller confirms the new desk can
  take the computer before it stops the old one, and files are never
  copied between desks; the old host keeps its disk.
- Automatic ranks hosts by the round trip the controller timed itself on
  its own link and by the room a host reports. A host that reports more
  room than it has can win a tie among desks the Space already trusts
  to run its computers, and nothing else: it gains no authority, and its
  own start still decides. Room is sent only to a controller that
  advertises `space-room-v1`.
- Both ends check the Space root, signed admissions of both desks, live
  link generation, enabled communications, membership and that no teammate
  move is pending. The controller is the desk the teammate lives on; the
  host checks the named teammate on that desk's linked roster. A phone
  neither hosts nor controls. New work needs an explicit
  offer. A stop invalidates the handle and advances the disk epoch.
  Disconnect invalidates the route. A watcher stops the container, and a
  cold start retries any shutdown the previous process could not confirm.
- An isolated computer runs arbitrary code inside the locally installed
  0.13.0 container image. An offer serves every admitted desk of the
  Space, so offer capacity only to a Space whose desks you trust.
  A workload has 2 CPUs, 4 GiB of memory, private storage, no bind mounts,
  and no shared login, passkey or host browser. Runtime
  isolation, networking and storage quotas remain the host's responsibility.
  A runtime outage can delay shutdown. The host retains each disk, up to
  eight in this trial. No person-supplied image or host path crosses a link.
- The screen and files of a Space computer cross the link only as
  `hotline/computer` requests under the same authority as its MCP calls,
  and only between desks that both advertise `space-screen-v1`. The host
  checks the offer, the roster, the link generation and the running
  handle before and after every request. What crosses: the viewer's
  input messages, the container's frames and state messages, file panel
  requests, file bytes and a screenshot. The container's port and bearer
  stay on the host. Every path a caller sends goes to the container's own
  file routes, which confine it to the computer's home; none is opened
  on the host, and no caller-supplied URL or header is used. An upload
  is staged in the host's `viewer-uploads` directory under a name the
  host chooses and removed when it lands or its screen ends.
- The seats that may open a Space computer's screen are those that may
  open a local one: an owner or companion over the sealed
  `/v2/computer/{persona}/ws`, and the desk's own window, which redeems
  a single-use token that lasts 30 seconds on the loopback door. The
  link seat itself cannot open a viewer; a linked desk reaches a screen
  only as the controller of that teammate. The host passes only
  `control` and `ping` to the container until that viewer has taken
  control, and the container applies its own check as before.
- Bounds: one input message 64 KiB, 256 a turn and 256 KiB waiting on
  the controller; one frame or message 16 MiB, 4 MiB queued on the host
  before it stops reading the container, 2 MiB held on the controller;
  parts of 480 KiB and answers of 900 KiB so no link frame nears 1 MiB;
  four viewers or files being sent a computer, each closed after 45
  seconds without a request; an upload 50 MiB; `send_file` keeps its own limit. A file
  listing too large for one answer is refused, not cut.
- A tool request is at most 640 KiB and a tool answer at most 16 MiB.
  An answer over 640 KiB waits on the host inside the running computer's
  entry, at most four a computer, each forgotten 45 seconds after its
  last part was taken, and crosses in parts of 480 KiB. Each part is
  asked for under the same authority and running handle as the request,
  checked again on the host every time, and paced with the controller's
  screen and file requests. Stop, pause, a withdrawn offer and a new
  link generation drop what waits. A host sends parts only to a
  controller that advertises `space-answer-v1`, and a controller asks
  for a part only of an answer whose host said there is more. The
  sentences that replace an answer that cannot cross are written by the
  host or the controller and carry nothing of the answer.
- The tests in `remote/tests/link/members/compute.rs` exercise the real
  encrypted link and commands, including concurrent starts, interrupted
  connections, changed admissions, missed stops and lost disks, and a
  teammate on a server running its computer on the founding desk's offer. The
  opt-in Apple container test writes and reads a marker through MCP over
  a stop and restart, and reads one frame of the real screen and a
  screenshot through the link. It also disconnects the founding desk while the host stays up,
  waits for a confirmed stop, checks the original disk after reconnect
  and removes only its own verified fixture.
- The tests in `remote/tests/link/members/compute/screen.rs` run a
  viewer on the controller against a container that only the host can
  reach. They cover frame order, input held until control is taken, a
  file larger than one link message and one over the limit, the file
  panel with paths outside the home, a screenshot, a screen ending on
  stop, pause, withdrawn offer, a changed roster and a lost link on
  either side, an old handle, a forged request from another desk,
  teammate or Space, a slow viewer, a host without the feature, and the
  paired and local windows end to end.
- The tests in `remote/tests/link/members/compute/answer.rs` cover tool
  answers of one packet, of several parts and of the largest size, as
  JSON and as an event stream, each byte for byte; an answer and a
  request over their bounds; a part asked for by another teammate, for
  an unknown answer and past the end; a fifth waiting answer; what waits
  ending on stop, pause, a withdrawn offer and a new link generation;
  and a controller from before parts. `link/compute/route.rs` holds the
  test that a one-packet answer is the bytes it always was.

### Moving teammates

- A current owner of both desks reviews an explicit selection. The
  receiving desk must offer Teammates. It matches the owner's admission,
  an authenticated live desk link and an expiring upload permit for the
  same plan. Both desks must be idle. The sender rebuilds the selected
  snapshot under a write barrier and checks its digest again before
  retirement. A changed snapshot requires another review.
- The bounded transfer includes conversation text, notes, memory and
  schedule prompts. Anyone controlling the receiving desk can read them.
  Both desks make private local backups that may contain more information.
  Import rebuilds typed records in fresh workspaces. It carries no provider
  sessions, permissions, attachments, machine configuration or pending
  requests. Text can contain secrets or instructions. Treat it as history.
  A move grants no background access. Only the owner's separate decision
  to run the reviewed schedules can enable those jobs at the destination.
  The signed list includes each running job, its owner, prompt, goal,
  restrictions and timing. Paused, ended and unconfirmed jobs cannot
  be activated by that choice. A due job records and syncs its slot
  before delivery. If the process stops before confirming delivery,
  the job remains paused. Check for external effects before recreating it.
- The source fences later writes, retires the selected identities and
  jobs and syncs the log before signing a release. The destination stages
  inert data, verifies that release and checks any already written prefix
  before continuing an interrupted import. Both signatures bind the Space,
  admissions, move ID and content digest. The second protocol also binds
  the explicit identities, prior receipts, owner and schedule decision.
  Only the endpoints keep these receipts. Each arrival has fresh local IDs.
  A return never removes a previous fence. Recovery after retirement can
  only complete the same operation. An absent desk grants nobody authority.
  Each receipt is verified once while it stays as stored. One that no
  longer verifies cannot say which teammates it fences, so at the next
  start the whole desk is held: no teammate there starts, takes a prompt,
  runs a reminder, is restored or moves on
  (`a_move_proof_is_checked_once_and_one_that_fails_closes_the_whole_desk`).
- The older one-way protocol moves a founding desktop's entire team to a
  server. Its observers receive only the certificate. Its signatures have
  a separate domain and cannot authorize a selection.

- The ordinary restore flow checks the post-move receipt at staging and
  application. Never clone an old data directory to recover a teammate or
  remove a pending marker. A lost member key or destroyed disk during
  cutover can require manual recovery. This protocol assumes honest
  desk software and durable local storage on both trusted machines.
- The tests in `remote/tests/link/members/home.rs` cover changed records,
  authorization, rollback before retirement, a missing acknowledgment,
  a partial import, stale restore attempts, a retired desk returning and
  a paired client reading the moved history.
- A missing row alone cannot redirect phone traffic. The read-only
  `spaces.chatMove` command checks the local completion journal, signed
  appointment, current member keys and imported or retired persona
  marker. A paired owner must obtain matching replies from both live
  endpoints of the same Space. Neither reply can introduce a new address
  or authorize a write. A missing, edited or reused row, revoked admission,
  changed connection or incomplete move cancels the redirect.

### Shared MCP servers

- Default off. A desk shares nothing until its window turns a server on
  in Settings → Tools. Sharing offers the server to every desk of the
  Space, and the teammate's own desk decides who gets it: a teammate whose
  MCP servers are set to All gets every shared server, one set to Selected
  only those ticked for it, one set to None (the default) none. A share is
  bound to the Space id, the root and this desk's admission. The desk's own
  window makes these changes. A desktop owner can manage a server's
  sharing. A phone, a viewing owner and a linked desk cannot.
- Enforcement is on both desks. On every list and call the host checks the
  share against the current Space, root and both admissions, a current
  revision, communications on and the request's own live link, and the
  asking desk checks the teammate's own policy. Removing a member, a new
  admission, unsharing or removing the server from Settings closes access
  at the host; changing the teammate's policy closes it at its own desk. A
  running call stops when its share goes or its link closes. The host asks
  the server with what it signs in with now: a connection made before a
  pasted token was replaced, or before the desk signed out, is not used
  again (`Vault::mcp_sign_in_changes`). The teammate's
  desk then restarts the session without that server, once: a restart
  still waiting when a newer start was given exactly what is granted now
  is dropped (`Room::reattach_if`), and the host's check stands meanwhile.
  A host reads tool lists only after this check. The asking desk
  accepts only a catalog and tool list in the expected shape, with
  bounded names, descriptions and schemas, and the host leaves out a tool
  that does not fit it.
- What crosses the link is the shared id, name, revision and state; then
  tool names, descriptions and schemas; then a call's arguments and a bounded
  result of text and at most four images. The command, address,
  variables, headers, keys and sign-ins stay with the host. Errors from
  the server are replaced with fixed sentences, because its own words
  can name its command or address. The journals hold ids, desk and
  teammate ids, the tool name and outcome, not arguments or results.
- Residual risk. A teammate that gets the server can do anything its
  tools allow with the host's account, without asking for each call, and
  the host does not choose which: it trusts every desk of the Space to
  hold its own teammates to their policy. Share only a server whose account
  you trust every desk of the Space with. Results enter the teammate's conversation and its
  provider. Tool descriptions and results are untrusted text. The host
  trusts the linked desk to name its own teammate, as it does for
  project tools. A lost reply leaves the call's outcome unknown; check
  the server before repeating it.
- Tests. `remote/tests/link/members/tools.rs` runs the real encrypted
  link with the `hotline-mcp-echo` fixture:
  `a_chosen_teammate_calls_a_shared_server_and_nobody_else_gets_through`,
  `revoking_or_unsharing_restarts_the_teammate_without_it_and_closes_the_door`,
  `a_teammate_already_restarted_for_a_change_is_not_restarted_again`,
  `a_teammate_switched_to_no_servers_is_restarted_once`,
  `a_side_threads_start_does_not_stand_for_the_teammates_own`,
  `a_shared_web_server_is_asked_with_the_token_its_desk_holds_now`,
  `space_mcp_v2_enforces_peer_capability_and_selected_local_policy`,
  `a_lost_reply_reads_outcome_unknown_and_the_call_runs_once`,
  `a_removed_desk_loses_its_teammates_grants_for_good` and
  `a_teammate_with_its_mcp_servers_off_starts_without_shared_ones`.
  `remote/link/tools/tests.rs` covers another Space, a re-added desk and
  the request and catalog shapes in
  `a_grant_counts_only_in_its_own_space_under_both_current_admissions`,
  `a_share_counts_only_under_the_space_and_admission_it_was_made_in`,
  `a_question_over_the_link_names_one_action_and_nothing_else`,
  `a_catalog_from_another_desk_is_refused_whole_unless_it_is_what_a_desk_sends`
  and `a_tool_from_another_desk_is_shown_only_in_the_shape_an_agent_can_use`.
  `a_result_fits_one_link_frame_whatever_the_server_returns` bounds
  results, and
  `only_an_owning_desktop_can_see_share_or_grant_its_servers_to_the_space`
  covers seats.

### The Space Relay

The member setting `space-relay-v1` uses the existing signed record envelope.
The first predecessor is the pinned root. Further choices name the preceding
record hash. The host signs a separate domain-bound offer covering the current
author and host admissions, host transport key, HTTPS base, counter and Space.
A clear carries `route: false`. The highest authenticated counter wins. Ties,
an invalid predecessor or a lost admission leave no route. A restore preserves
this desk’s membership history, including clears, outside the incoming backup.

A scoped registration authenticates with the registering desk’s own Noise key
and a forwarding-only purpose. Its name includes both the choice hash and the
target admission. A legacy grant cannot name it. The public route accepts only
the existing sealed visitor doors. A registration grants no owner session or
local bridge. The ultimate peer must still prove its pinned key on each visit.
Membership and all ordinary role checks still apply at that peer.

A planned successor may drain existing controls of the exact predecessor.
The old host accepts no new registration for it. An informed desk stops new
visits and retries on the predecessor, and disconnects its old control once
the successor replies ready. Disconnected registrations cannot return. The
old hub releases the generation when no registrations remain. A three-ping
timeout bounds abandoned controls. Clear, removal and shutdown cancel without
draining. A slow migration can therefore interrupt access. Uninformed peers
may keep trying obsolete routes until they receive the signed change. Legacy
standalone pairings are independent of the Space registration namespace.
