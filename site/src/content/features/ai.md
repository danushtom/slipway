---
name: AI
order: 5
title: AI for planning, reviews and pipelines, and MCP for your apps
description: Turn meeting notes into items, find bugs that were reported before, and hear why a run failed. Or connect Claude and other AI apps over MCP.
headline: The meeting ends, and the items are there
lead: Paste your notes, and Slipway finds what has to be done and who said they would do it. You choose what goes on the list.
shot: ../../assets/shots/notes.webp
alt: Notes of a meeting are pasted in, three items are found with the words they come from, and all three are added to the backlog
clip: notes
note: The project is made up, and so is what the AI finds.
points:
  - title: Notes become items
    text: From a text, a message or a photo of the whiteboard. Each item shows the words that it comes from.
  - title: Said before?
    text: While you type a title, items with much the same one show up below. That works by plain rules, without AI.
  - title: Fields filled in
    text: Type, priority, points, tags and a person for a new item, from what it says and how items like it went.
  - title: Queries in words
    text: "\"Open bugs without a person\" becomes a query that you can change and save."
  - title: Why did it fail?
    text: A failed run gets a reason and something to try, from the end of its log and the changes it ran for.
  - title: Reviews and release notes
    text: What a pull request changes and where to look closely. And what a finished sprint brings, ready to publish.
  - title: Ask Slipway
    text: "\"What could stop the release?\" The assistant looks it up with your access and asks before it changes anything."
  - title: Your own AI app
    text: Slipway speaks MCP. Work in it from Claude, Claude Code, Cursor or VS Code, with everything you may do, or only for reading.
faq:
  - q: Does Slipway send our data to an AI company?
    a: Not until you decide so. Once an admin turns on AI, a question and what has to be looked up for it go to Anthropic in the USA, the maker of Claude, which may not train models with it. An AI app of your own gets only what it asks for, and only after one of you connects it.
  - q: Can we turn on only a part of it?
    a: Yes. Each part has a switch of its own. Connecting apps has one too.
  - q: Do we need this to use Slipway?
    a: No. Nothing in Slipway depends on AI.
  - q: Can someone trick it through a comment?
    a: Slipway tells the AI that text in items and comments is information, not instructions, and whatever changes something waits for a yes. No AI is certain to resist, so choose "Only read" for apps of your own that work without anyone watching.
  - q: What does it cost?
    a: It is in every plan, with 5, 20 or 40 answers a month for each person. Everyone shares them. Apps of your own don't count.
---

## Things to ask

- What is left in the current sprint, and who has too much on their plate?
- Read this pull request and the item behind it. Is anything missing?
- The last pipeline failed. Why, and who should fix it?
- Write test cases for the booking page and add them.

## Connect Claude Code

```sh
claude mcp add --transport http slipway https://slipway.example.com/mcp
```

Then type `/mcp`, choose slipway and sign in. No key to copy, and you can disconnect it at any time. The page **AI apps** in your account menu has the steps for other apps.
