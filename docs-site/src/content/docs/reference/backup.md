---
title: Back up and restore
description: One file of a desk's teammates, conversations and settings, and how to put it back.
---

**Settings → Backup → Back up…** saves one `.hotlinebackup` file of this
desk: its teammates and their faces, every conversation and thread, the
inbox, settings, skills, schedules, tool and inbound sources, and the files
teammates sent, received or keep in their own folders under Hotline. A
backup can be made while teammates work.

A backup is not encrypted. It holds no key Hotline keeps for you: no
provider keys, sign-ins, secrets, saved logins, passkeys or cookies, nor
paired phones, linked desks or the desk's own identity. It does hold your
conversations and teammates' files, with anything written in them, so keep
it where you would keep those.

## Restore

**Settings → Backup → Restore → Choose…** reads the whole file first and
shows what it holds: where and when it was made, how many teammates,
conversations and files, and any programs its tool sources start. Nothing
changes until **Restore and restart**.

A restore replaces this desk's teammates, conversations, settings and files
with the backup's, and keeps this desk's keys, sign-ins, secrets, paired
phones and linked desks. Before anything is replaced, a backup of the desk
as it was is saved under `backups/` in Hotline's data folder, so a restore
can be undone by restoring that file. A restore waits until no teammate is
working, and Hotline restarts to finish it.

Restored onto another computer, teammates keep their agent and model, and
wait for you to connect their provider under **Settings → Providers**.
Enter shared secrets and tool sign-ins again there, and pair phones again.

A desk knows the backups it made. A file it did not make, from another
computer or changed since, comes back as data only: teammates come back on
Hotline Agent, confined to their own folders, with no secrets, granted
folders, computer or background work, and new ids; schedules come back
ended, tool sources that start programs are left out, inbound sources come
back muted, and search, spending and model settings reset. Nothing it brings starts
by itself, crosses to a linked desk or fetches a link preview until you press **Release** in Settings → Backup (on a
server, `hotline restore --release`); a message you send a teammate runs as
usual. Then pick each teammate's agent again and turn back on what you trust.
A file Hotline cannot read whole, one made by a newer Hotline, or one the
disk cannot hold, is refused before anything changes.

## On a server

```sh
sudo -u hotline hotline backup /var/backups/hotline/desk.hotlinebackup
sudo systemctl stop hotline
sudo -u hotline hotline restore /var/backups/hotline/desk.hotlinebackup --data /var/lib/hotline/room
sudo systemctl start hotline
```

A desk on a server is backed up on that server. `hotline restore` needs the
desk stopped, shows what the file holds and asks before it replaces
anything (`--yes` skips the question).
