---
title: Link with your desktop
description: Let the server's teammates and your desktop's message each other.
---

In **Settings → Desks**, find the server under your Space. If it says
**Finish setup**, the teams are linked but you don’t have direct access.
Choose **Finish setup** and pair with that server. Don’t unlink first.

## Link

1. Choose **Add a desk**. Use SSH or paste a desktop invitation. On a
   server, run `hotline pair --desktop --link` to get one. On another
   desktop, use **Settings → Desks → Pair a desktop**.
2. Complete pairing. This lets you talk to the other desk’s teammates.
3. Review the Space name and choose **Link** to let the two teams see and
   message each other. You can cancel and link later from the desk’s row.
   Two separate Spaces can’t be merged, even if their names match.

Nearby discovery and **Link teammates only** connect the teams without
owner access. Use **Finish setup** for direct access later.

Both desks need Hotline 0.53 or newer. A desktop on 0.53 does not add, open
or link a desk on 0.52 or older: the row says **Needs update**, the link and
its addresses are kept, and it comes back by itself once that desk is
updated. A phone or a desktop on 0.52 still opens a desk on 0.53.

From then on, each desk's teammates see the other desk's in their list of
teammates, with the desk's name beside them, and message them by name. If two
teammates share a name, a teammate says which it means, as **Lou on
grizzly**.

## What crosses, and what doesn't

Only each teammate's name and what it is doing, and the messages the
teammates send each other. Nothing about either desk's workspaces, tools,
keys, secrets or computers crosses a link.

The first time a teammate messages one on the other desk, the person is asked
on the *recipient's* desk, on that teammate's conversation, exactly as for a
teammate on the same desk. A teammate with **Whole machine** access on its own
desk is still asked about on the other.

The two teammates' thread is kept on both desks.

## Allow cross-desk communications

Under a linked desk's row in **Settings → Desks**, **Allow cross-desk
communications** is the link's switch. Each desk has its own side of it, and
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

Or **Unlink…** on the server's row in the desktop's **Settings → Desks**.
Ending a link ends it on both desks: the other desk's teammates leave the
list, a message still waiting fails with a sentence saying so, and the
grants given to them end too. Link again to start over.

**Forget…** on a server's row removes direct access from this computer. The server
still lists this computer until you run `hotline devices` and
`hotline revoke` there (see
[Pair your phone](/docs/server/pair/#see-and-revoke-phones)).
