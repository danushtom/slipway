---
title: What hosting your own tools really asks of you
description: Running a planning and code server yourself is less work than it was, but it isn't none. An honest list of the duties, so you can decide with open eyes.
date: 2026-12-25
topic: Your own server
---

We make a tool that you can host yourself, so you would expect us to say that it is easy. Installing it is. The honest question is what comes after.

## The duties that never go away

**Updates.** Someone has to install them, and not only ours. The operating system and Docker need them too. Plan an hour a month and give it a fixed day, or it won't happen.

**Backups in another place.** A backup on the same machine helps against mistakes, not against a broken disk or a break-in. Copy it elsewhere every day.

**A restore you have tried.** Until you have brought one back, you have files, not a backup. Try it before the first real project goes in, and once a year after that.

**Someone who is reachable.** Not at night, for most teams. But two people should know how to get into the server, because one of them will be on holiday.

## What you get for it

- Your code and plans stay in the country, the building or the network that you choose.
- Nobody changes the price or takes away the edition you use.
- Builds run on machines you already have, as often as you like.
- When something is odd, you can look at the logs yourself.

## When you shouldn't

If nobody on the team likes looking after a server, let somebody else do it. A neglected server at home is less safe than a well-kept one at a provider. The same is true if you need someone to answer the phone at three in the morning.

## A sensible start

1. Rent or take one Linux server with at least 2 GB of memory, better 4.
2. Install, make one small project and use it for a week.
3. Copy the backup to another place and restore it onto a second machine.
4. Write half a page: where it runs, who can get in, how to restore.
5. Only then invite the others.

If step 3 annoys you, that is useful to know. Better now than with two years of work in it.
