# Phone contract

The rules the desk and the phone (`../hotline-mobile`) are built by. Message
shapes are generated from `crates/hotline-contract` into
`ui/src/generated/contract.ts`, which the phone copies with
`npm run sync:contract`. This document covers what the types cannot say: who
owns which rule, how settings move, and how a change gets made. It lives
here and is copied into the phone repo the way `contract.ts` is.

Each rule names the test that enforces it, or says it has none yet. A rule
with no test is a promise, not a guarantee.

## Why

The phone read the owner's call settings from the room stream, which a phone
is sent trimmed (newest 200 events, 512 KB of JSON:
`crates/hotline-core/src/wire/phone.rs`). A folded setting keeps the slot it
was first written in (`fold` in `crates/hotline-store/src/log.rs`), so an
old `voice`, `mcpServers` or `enabledModels` fell outside the window. The
phone showed its own defaults, then wrote back a whole key built from half a
setting, and the desk stored it whole. Each step was a rule that lived on
both sides, or on neither.

## Rules

**R1 · The desk owns every default and rule.** The phone shows what the desk
resolved and never works it out again. Today the phone keeps copies:
`frontOf` and `FRONTS` (`src/use-for-kit.ts`), the idle-hours limits and the
harnesses shown above the fold (`src/desk-settings.ts`). These move to the
desk. The phone decides layout only: sizes, order on screen, copy.

**R2 · Settings never travel as history.** The phone reads settings from a
view that sends resolved values and their changes, not from the room
stream's history. Until that view exists (0.51), a phone's room snapshot
carries every live `setting` outside its window and budget
(`phone_room` in `crates/hotline-core/src/wire/phone.rs`).

**R3 · Writes are narrow, and the desk merges them.** The phone changes one
thing per command, as `skills.offer` and `persona.pin` already do, and never
sends a whole object it holds only part of. `persona.update` already folds
its patch over the stored record on the desk. Until the narrow commands
exist, a whole-key `settings.update` starts from a fresh full read
(`settings.update` with `{patch: {}}` answers every setting), and the phone
refuses to write when that read fails.

**R4 · Features switch on capability.** The phone uses a command only when
the desk's hello advertises it (`PHONE_CAPABILITIES` in
`crates/hotline-core/src/wire/socket.rs`, plus `Seat::capabilities` in
`wire/seat.rs`). It never infers the desk's age from which fields are
present, as `servesCalls` (`src/use-for-kit.ts`) does today. A capability is
removed only in a version that says so. The phone also checks a
`providerOff` capability that this desk never advertises, and offers Off
for calls only because `servesCalls` guesses (`src/desk-choice.ts`).

**R5 · One schema, generated.** Shapes come from `hotline-contract` through
ts-rs. Neither side edits `contract.ts` by hand. On the desk, precheck
regenerates it from nothing and fails on a difference (`leg_contract` in
`scripts/precheck`). The phone's copy is planned to record the desk commit
it came from, and phone CI to fail when it does not match.

**R6 · Shared fixtures.** Planned: golden messages and "these settings
resolve to this" cases in `contract/fixtures/*.json`, written by desk tests
and read by phone tests, with a rule's fixture changing in the same PR as
the rule. None exist yet.

**R7 · Pairing gives full access.** Pairing gives full access by default,
like the desk itself: an invitation with no role named is an Owner
(`pairing` in `crates/hotline-core/src/remote/v2.rs`). The Companion role is
kept but not promoted, and is a candidate for removal. A Companion may not
subscribe to the room or change settings.

**R8 · Wire changes start here.** One desk PR changes the contract crate,
this document and the fixtures together; the phone follows with a sync.
Every rule links to its test, or is marked as having none.

## Rules and their tests

| Rule | Test | Status |
| --- | --- | --- |
| R1 | Planned: a phone lint that fails on desk-rule modules, and fixture tests (R6) whose expected screen value is the desk's resolved field. | Not yet enforced |
| R2 | `crates/hotline-core/src/wire/tests/windows.rs` `a_phones_room_snapshot_carries_every_live_setting_past_the_window`, `the_desk_and_an_owner_desk_still_get_the_whole_room`; `crates/hotline-core/src/wire/tests/phone_pressure.rs` `a_paired_phone_subscribing_to_the_room_gets_settings_older_than_its_window` | Partial: the room snapshot. Planned for 0.51: a phone seat's settings view holds every key the full fold holds, on a room of 2,000 events. |
| R3 | Planned: a desk test that two narrow commands on different parts of one key both survive, and a phone test that no write is built from the room-stream fold. | Not yet enforced |
| R4 | Planned: every capability the phone checks appears in the desk's advertised list. | Not yet enforced |
| R5 | `leg_contract` in `scripts/precheck` (the desk's copy). Planned: `sync:contract --check` in phone CI. | Partial: desk side only |
| R6 | Planned: both repos' CI read `contract/fixtures/*.json`. | Not yet enforced |
| R7 | `crates/hotline-core/src/remote/tests/sealed_network.rs` `missing_roles_migrate_to_owner_but_never_create_an_empty_room_grant`; `crates/hotline-core/src/remote/tests/rust_client.rs` `rust_client_companion_cannot_change_settings_or_subscribe_to_room` | Partial: a stored grant with no role reads as Owner. Planned: `remote.pairing` with no role on a desk makes an Owner invitation. |
| R8 | Review, and `scripts/security-citations`, which fails when a test named here is missing. | Enforced for names, not for content |

## The Space's member list

A phone that joined a Space at its code is a member of that Space's member
list (`docs/wire.md`, The member list). Its one key opens every desk of
the Space, including a desk added later, with no pairing on that desk.

- A desk says `spaceMembers` in the phone owner's hello when it keeps a
  list, and `spaceMembersPush` when it supports live `ViewName::SpaceMembers`
  subscriptions. The phone asks `spaces.members {}` after the hello (or
  subscribes to `{"sub":{"view":"spaceMembers"}}`). `SpaceMembersAnswer`
  carries an optional signed `snapshot` (`SpaceSnapshot` v2) alongside the
  v1 `records` projection for Beta 5–8 phones. The answer is
  `null` on a desk with no list.
- `desks` come in the order they came into the Space, the same from every
  desk of it on this version (an older 0.53 beta puts itself first). The phone keeps the last list it verified, for its name and
  order alone, and draws the Space from it, whichever desks answer. A desk
  whose own answer is another Space or none is drawn where it says.
  `joining` names computers the answering desk is bringing in; the phone
  reads none of it.
- On v2 the phone saves the signed roster epoch and signer set, the Relay
  revision and sequence, and the communications value and sequence. A newer
  roster cannot roll either sequence back or change a value at its current
  sequence. After a conflict the desk advances the disputed sequence so
  the phone can accept the resolution and subsequent removals. A phone
  removed from the Space saves the verified pins together with the denial.
- The phone reads; it signs and forwards nothing. `spaces.remove`,
  `spaces.set_comms` and `spaces.leave` are refused on its seat.
- The one change it may ask for is its own leaving. A desktop of the Space
  says `spaceLeave` in the hello of a phone the Space holds and takes
  `spaces.leave_phone {id}`: it signs the removal of the key the phone's
  channel proved, answers, then ends what that key opens. A server cannot
  sign one and does not say it. When no desktop takes it, the person may
  force it: the phone drops the Space, keeps what puts it back, and asks
  again whenever it is in front until a desktop takes it or every one of
  them refuses its key.
- The desk serves at most 64 desks and 1,024 records, which are the
  phone's own limits. The desk gives removals of admitted keys and their
  admissions priority over unrelated removals. If either part does not
  fit, or the member lost its sponsor, `retired` also names the identity
  by id, key and kind. At most 1,024 such rows can be sent, one per
  admission. They can only take access away.
- No served record is one of the settings the Space keeps (its name, the
  person's name, the accent and the rest): a server signs some of them, and
  an older phone app refuses a whole list holding a record a server signed
  for anything but its own leaving, so it would never learn of another desk.
- A phone paired with a desk before that desk joined a Space needs no new
  scan. The Space the desk names in its answer is only a reason to check its
  list: with a root held, the list must pass under it and name the desk;
  with none, the desk must be a desktop and the list must admit both it and
  the phone's own key. The phone then saves the Space on that desk alone and
  adds the others by greeting each. Until then the claim takes no turn in
  that Space's reads. Residual risk: a desk the person paired as owner could
  sign a Space of its own and have the phone dial the desks it lists; they
  must still prove their listed keys.
- Every served record carries its id as `ext.id`, and each `log` entry's
  `id` names a served record. The id is the SHA-256 of the record's signed
  bytes and is not signed itself.
- The answering desk's own record carries where it can be dialled as
  `subject.reach`. Addresses are hints: the phone dials a member only under
  the Noise key the list gives for it.
- A key is canonical base64url, 43 characters. A desk refuses any other
  spelling of a key in a record.
- A desk never bundles peer URLs in a Space code; any legacy `members`
  sent by older windows are ignored.
- A notification about the Space (a member joined or was removed) carries
  no `personaId`. The phone opens no conversation for it.

| Rule | Test |
| --- | --- |
| The phone's seat reads the list and changes nothing | `crates/hotline-core/src/remote/tests/space_members.rs` `a_phone_that_joined_once_opens_a_desk_another_desk_added_later_and_reads_the_list_it_enforces` |
| A desk with no list says no `spaceMembers` and answers `null` | `crates/hotline-core/src/remote/tests/space_members.rs` `a_desk_with_no_member_list_says_no_space_members_and_answers_null` |
| A served list is within the phone's limits, removals first | `crates/hotline-core/src/remote/tests/space_members.rs` `a_served_list_is_never_more_than_a_phone_takes_and_keeps_removals_then_members` |
| A removed desk is in no Space code | `crates/hotline-core/src/remote/tests/space_phone.rs` `a_desk_removed_from_the_space_is_left_out_of_a_scan` |
| A notice about the desk names no teammate | `crates/hotline-core/src/push.rs` `a_notice_about_the_desk_names_no_teammate_and_follows_the_same_quiet_rule` |

### Following a conversation to another desk

When an owner seat sees `spaceChatMove` on both desks and an open
direct chat disappears from the original roster, it can ask
`spaces.chatMove { personaId }` on those existing connections. Each
desk returns a `HomeChat` receipt or `null`. A receipt names the Space,
root, move, teammate and both desk IDs and keys. It contains no address,
command or invitation. An observer cannot issue one. When the receipt
includes `arrival`, query the destination with that new local identifier
and use it for the roster check and the new route. An older transfer
keeps the same identifier on both desks.

Check both replies for equality, confirm that both pins remain in the same
Space and verify the teammate is on the destination roster. Replace only
the open conversation route. Preserve the original scope of drafts, calls
and actions. Without both replies the phone returns to the roster. This
read-only capability is optional and adds no new pairing requirement.

## Settings view

Planned for 0.51: a `settings` subscription for every seat. Its snapshot
holds each key as the desk resolves it; after that it sends one change per
write.

```json
{
  "voice": {
    "value": { "…": "what is stored, whole" },
    "isSet": true,
    "resolved": { "front": "…", "tts": "…", "dispatcher": "…" }
  },
  "chapterIdleHours": { "value": 8, "isSet": false, "limits": [1, 336] }
}
```

`resolved` is what the desk will actually do, such as which call model runs,
so the phone needs no rule to show it. Limits and choices come with the
value, so the phone keeps no copy of them either.

## Write commands

Planned for 0.51, each advertised as a capability (R4):

| Today (whole key) | Becomes |
| --- | --- |
| `voice` object | `voice.set {part, value}`, `part` one of front, tts, stt, dispatcher… |
| `mcpServers` list | `mcp.server_upsert {server}`, `mcp.server_remove {id}` |
| `enabledModels` record | `models.enabled_set {provider, ids}` |
| single values (idle hours, default harness, runtime…) | stay `settings.update`, with limits checked on the desk, not only on the phone |
| teammate edits | stay `persona.update`, which merges its patch on the desk |

## Order of work

1. Phone hotfix: every write to `voice`, `mcpServers` or `enabledModels`
   merges into a fresh full read and refuses to write without one; settings
   screens load from that read too. Works with a 0.50.0 desk.
2. Desk: settings outside the phone's window. Done on
   `fix/phone-settings-window` for 0.50.0 final.
3. Desk, 0.51: the settings view, with the resolved call model. The phone
   then deletes `frontOf`, `FRONTS` and the version guesses.
4. Desk and phone, 0.51: the narrow write commands. The phone switches to
   them.
5. Both: fixtures, `sync:contract --check`, and tests for every rule above.
6. Security, with Shield: what the relay can see, and whether the Companion
   role stays.

## Decisions

- The settings-window fix ships in 0.50.0 final.
- The settings view and the narrow writes ship in 0.51.
- This document lives at `docs/contract/phone.md` and is copied to the
  phone repo like `contract.ts`.
- Pairing's default stays Owner.
