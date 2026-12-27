---
name: Docs, tests and packages
order: 4
title: Wiki, test cases and package feeds
description: A Markdown wiki with history, manual test cases with runs for every release, and private feeds for npm packages and files. All beside the code.
headline: What a team knows, kept where it works
lead: Pages, manual tests and packages belong to the project, so they are found when they are needed.
shot: ../../assets/shots/testrun.webp
alt: One test passes. Another fails, gets a note and becomes a bug
clip: test
points:
  - title: Pages in Markdown
    text: Tables, checklists and links to work items. Pages sit in a tree, and each one can be moved.
  - title: Nothing is lost
    text: Every saved version stays. Read an old one, or bring it back.
  - title: Test cases, step by step
    text: Write what to do and what should happen. Group them by area, such as Booking or Payment.
  - title: Runs for a release
    text: Start a run, go through it together, and see how far you are. Notes stay with each result.
  - title: From a failed test to a bug
    text: Link the bug to the result, so the next run checks it again.
  - title: Private packages
    text: Publish npm packages and other files to the project, and install them with the usual tools.
faq:
  - q: Can we import our existing pages?
    a: Yes, from Markdown files, a folder of them or a ZIP file. They leave the same way.
  - q: Which kinds of packages work?
    a: npm packages and plain files. Other kinds, such as NuGet or Maven, don't yet.
---

## Written once, used in every release

A test run copies the cases as they are on that day. Improving a test later doesn't change what was checked before the last release, and the result can be exported as a table.
