---
name: AI apps
order: 5
title: Work in Slipway with Claude and other AI apps
description: Slipway is an MCP server. Connect Claude, Claude Code, Cursor or VS Code and plan sprints, review changes and write tests in plain words.
headline: Say what you need, in plain words
lead: Connect the AI app you already use. It works in Slipway under your name, with your access and not a bit more.
shot: ../../assets/shots/item.webp
alt: An urgent bug opened beside the board, with its fields, assignee and files
points:
  - title: The access of one person
    text: An app can do what the person who connected it can do. Projects you can't open stay closed to it as well.
  - title: Only reading, if you prefer
    text: You decide when you connect. An app that only reads can answer questions and can't change anything.
  - title: Looks before it leaps
    text: Up to a hundred items at once, all of them or none, with a preview first. Deleting and merging are marked, so apps ask before they do it.
  - title: Every part of the project
    text: Items, sprints, pull requests, pipeline logs, pages and tests.
  - title: No key to copy
    text: You sign in and agree in the browser. Disconnect an app at any time from your account menu.
  - title: Open standard
    text: Slipway speaks MCP, the Model Context Protocol, so you aren't tied to one AI company.
faq:
  - q: Does Slipway send our data to an AI company?
    a: Not by itself. Data goes to an AI app only when one of you connects it, and only what that app asks for. What the company behind the app does with it depends on your contract with them.
  - q: Do we need this to use Slipway?
    a: No. Nothing in Slipway depends on an AI app.
  - q: Can someone trick the app through a comment?
    a: Slipway tells apps that text in items and comments is information, not instructions. No app is certain to resist, so choose "Only read" for apps that work without anyone watching.
---

## Things to ask

- What is left in the current sprint, and who has too much on their plate?
- Turn these meeting notes into stories with tasks under them.
- Read this pull request and the item behind it. Is anything missing?
- The last pipeline failed. Why, and who should fix it?
- Write test cases for the booking page and add them.

## Connect Claude Code

```sh
claude mcp add --transport http slipway https://slipway.example.com/mcp
```

Then type `/mcp`, choose slipway and sign in. The page **AI apps** in your account menu has the steps for other apps.
