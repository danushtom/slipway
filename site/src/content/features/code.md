---
name: Code and reviews
order: 2
title: Git repositories and pull requests
description: Host Git next to the plan. Pull requests with line comments, branch rules and approvals, linked to the work items that they finish.
headline: The review sits beside the reason
lead: Ordinary Git over HTTPS, with pull requests that know which story they belong to.
shot: ../../assets/shots/pullfiles.webp
alt: A comment is written on one line of a changed file
clip: review
points:
  - title: Real Git
    text: Repositories are plain Git repositories. Clone, push and pull with the tools you already have, and leave the same way.
  - title: Comments on lines
    text: Ask about the exact line. Open questions are counted, and can hold back the merge until they are settled.
  - title: Branch rules
    text: Protect main. Ask for approvals, for a passed pipeline, or for both, before anything gets in.
  - title: Links that close the loop
    text: Name an item in a commit and it shows up there. A merge can move the item to done by itself.
  - title: Merge or squash
    text: Keep every commit or fold them into one. The branch can tidy itself away afterwards.
  - title: Access tokens
    text: Everyone makes their own, for reading or writing, with an end date. Only a hash of each is stored.
faq:
  - q: Can we keep our code on GitHub?
    a: You can keep it there and use Slipway for planning, docs and tests. Links to commits, pull requests and pipelines need the repository to be in Slipway for now.
  - q: Can we use SSH?
    a: Not yet. Git works over HTTPS with an access token.
---

## Look around without cloning

Browse files, commits and branches in the browser. Readme files are shown under the folder they describe, and every file has its history one click away.
