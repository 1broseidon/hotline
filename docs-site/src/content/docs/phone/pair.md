---
title: Link a Space or desk
description: Scan once to add the desks in a Space to your phone, or link just one.
---

## A Space

1. On your computer, turn on **Remote access** in **Settings → Connection**.
2. Open **Settings → Devices** and, under **Phones**, press **Link a phone**.
   Leave **Link to** set to your Space and check the list under **Owner
   access**.
3. On the phone, scan the QR code. If you already use Hotline, open the menu
   at the top of the team list and choose **Add a Space or desk** first.

One scan pairs this computer and up to 24 other connected desks in the same
Space. Only desks this computer can open as owner are eligible. Linking
teammates alone never gives your phone access. Each desk grants access
separately, so revoke a lost phone on **each** desk.

**New desks join automatically.** When your phone reconnects to the computer
that showed the Space code, it checks for other desks that computer owns
in the same Space. This includes desks you add later. No second scan is
needed. Your current conversation stays open.

If a desk is missing, check that both computers and the phone are up to
date. On the original computer, check **Settings → Devices** for an owner
connection in the same Space. The phone also needs to reach the new desk.
Offline desks can catch up on a later connection. Forgotten or revoked
desks need an explicit pairing. Older single-desk pairings stay as they
are until you scan a Space code.

## Just this computer

Turn on **Remote access** in **Settings → Connection**, then open
**Settings → Devices** and press **Link a phone** under **Phones**. If you see
**Link to**, choose **This desk only**. Scan the QR code or use **Copy link**
and open the link on your phone. Keep the code private.

The phone needs to reach the computer: the same Wi-Fi, your VPN, or a
server chosen as the Space's **Relay** in **Settings → Devices** (or **Relay
through** in **Settings → Connection**; see
[Use it away from home](/docs/phone/away/)). The QR and link expire after two
minutes and work for one phone. Press **Link a phone** again if they expire.
**Phones** lists every phone, and **Revoke** (or **Remove…** for a phone in
the Space) unlinks one.

Phones paired with the six-digit code before 0.33 scan the new QR once.
Their old entries say **Needs re-pair** and can still be revoked. A phone
already paired through the sealed QR keeps working.

## A server

On the server, `hotline pair` prints a QR code. Scan it with **Add a Space or desk**. See [Pair your phone](/docs/server/pair/) for the details. A
server can be anywhere the phone can reach, including the open internet: the
phone only trusts the key in the QR code.
