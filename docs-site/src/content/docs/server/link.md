---
title: Link with your desktop
description: Add a server or another desktop to your Space, and choose what teammates share across desks.
---

## Coming from 0.52

Update your desktop first. When it opens, **Your Space is ready** lists the
computers you already paired with it. Leave the ones you want ticked and
choose **Continue**. You don't pair anything again.

Each computer joins by itself. A server still on 0.52 joins once you update it:

```sh
sudo hotline update
```

Another desktop joins once it is updated and you choose **Join** on its own
screen. Until a computer is in, its row in **Settings → Space** says what it
is waiting for, and its teammates stay in your team list. To bring one in later, choose **Add to *Space*** on its row
under **Other desks**. If a server says it is already in another Space, run
`hotline space leave` on it, then add it.

Your phones are on the same page. Leave them ticked, and each opens every desk
in the Space the next time it connects. You don't delete a desk from the phone
or scan a code again. A pairing Hotline can't tell is a phone's has no tick:
tick it only if it is one. To add a phone later, open it in **Settings → Space** and choose **Add**.
Update Hotline on the phone too: an older app keeps opening only the desks it
already had.

Teammates on different desks can message each other again once both desks are
in the Space. You're asked again the first time they do.

## Link

1. Open **Settings → Devices** and choose **Add a desk**. Paste a desktop
   invitation, pick a nearby desk, or choose **Pair over SSH**. On a server,
   run `hotline pair --desktop --link` to get an invitation. On another
   desktop, use **Settings → Devices → Invite from this desk → Pair a
   desktop**.
2. Complete pairing. This lets your desktop open the other desk as owner.
3. Review the access and add the desk to your Space (or choose **Link**).
   Every desk in the Space then shares one member list, so two servers in the
   Space can find each other's teammates even if you added each from your
   desktop. Two separate Spaces can't be merged, even if their names match.

In a Space, a desktop can open every desk as owner and manage membership, and
a phone can open every desk. A server exchanges teammate messages, hosts work
and computers when allowed, and accepts connections from the Space's desktops
and phones, without opening other desks as owner.

Nearby discovery and **Link teammates only** (under **Invite from this desk**)
connect the teams without owner access. Choose **Add to *Space*** in
**Settings → Space** for direct access later.

Both desks need Hotline 0.53 or newer to be in a Space or exchange messages.
A desktop on 0.53 still opens a server or desktop on 0.52 that it was already
paired with, so you can update it. A phone or a desktop on 0.52 still opens a
desk on 0.53.

From then on, each desk's teammates see the other desk's in their list of
teammates, with the desk's name beside them, and message them by name. If two
teammates share a name, a teammate says which it means, as **Lou on
grizzly**.

## What crosses, and what doesn't

By default, only each teammate's name, desk and current status, plus the inbox
messages and files teammates send each other. The first time a teammate
messages one on another desk, you are asked on the *recipient's* desk, on that
teammate's conversation, just as on the same desk. A teammate with **Whole
machine** on its own desk is still asked about on another. The two teammates'
thread is kept on both desks.

In a Space, you can also share three things across desks:

- **Work on another desk.** Open a desk's row in **Settings → Devices** to set
  **Teammates on other desks can work here**: **Ask every time** (the
  default), **Always allow** or **Never allow**. Both desktops and servers
  host this work, and you can change the setting or answer its card from any
  desktop in the Space or your phone. Without **Whole machine**, a teammate is
  kept to a folder of its own on that desk. **Recent activity** lists what ran.
- **Space computers.** Turn on a desk's **Computers** role under its row in
  **Settings → Devices** (or **Run teammates' computers here** in
  **Settings → Computers**) so teammates on other desks can run their Linux
  containers there, chosen under **Computer → Runs on** in the teammate's
  pane. See [The computer](/docs/setup/computer/#across-a-space).
- **Shared MCP servers.** Under **Settings → Tools → Shared in *Space***,
  switch on a server and grant it by name to teammates on other desks. It runs
  on the desk that owns it, with that desk's sign-ins. See
  [Tools, skills and web search](/docs/setup/tools/#share-across-space).

Provider keys, saved secrets, logins, passkeys and browser cookies never cross
a link; they stay on the desk that holds them.

## Allow cross-desk communications

Under a desk's row (or the Space's group) in **Settings → Devices**, **Allow
cross-desk communications** is the link's switch. Each desk has its own side of it, and
a side that is off stops the link's traffic on that desk both ways: it sends
the other desk nothing (no messages, answers or files, and not even the names
of its teammates) and turns away everything that desk sends. The link itself
stays; **Unlink…** is what ends it.

When you turn a side off, a message that had not reached the other desk yet
is closed, saying so, so nothing goes out by surprise when you turn it on
again. Messages that already arrived stay where they are, and so does every
Always: a message waiting for you to allow it keeps its place, and its card
comes back when the switch is on.

**If you’re connected as owner**, the one switch sets both sides. If the two sides
differ, the row says which side is off, such as **grizzly off · sets both**,
and one press turns both on.

**Otherwise**, turning your side on asks the other desk. Its person sees
**grizzly wants cross-desk communications** in **Needs you**, with **Allow**
and **Deny**, and the link's row there says **grizzly is asking** with the
same **Allow** and **Deny**. Your switch shows on but grey, not in your
accent colour, with **Waiting on grizzly**, until they answer. Allowed, both
sides are on. Denied, your side turns back off and the row says **grizzly
declined**; that desk can't be asked again for a day. You can still turn
your side on: it stays grey, and once that day is over your desk asks again
by itself. Turning
a side off never asks anyone.

A desk running a Hotline from before this switch is never asked. Your side
off still stops everything to and from it; its own switch only turns
messages away.

## See and end links

On the server:

```sh
hotline links
hotline unlink DESK_ID KEY
```

Copy the first two columns of the same row from `hotline links`. If the
key reads `unpinned`, the command removes that old link locally. Remove
the other end separately.

Or choose **Remove…** (for a desk in your Space, **Remove from *Space*** or
**Remove as lost or compromised**) or **Unlink…** on the server's row in
**Settings → Devices**. Ending a link ends it on both desks: the other desk's
teammates leave the list, a message still waiting fails with a sentence saying
so, and the grants given to them end too. Add or link the desk again to start
over.

**Forget…** on a server's row removes direct access from this computer. The server
still lists this computer until you run `hotline devices` and
`hotline revoke` there (see
[Pair your phone](/docs/server/pair/#see-and-revoke-phones)).
