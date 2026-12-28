# AI

There are two ways to use AI here. **The assistant in Slipway** opens with "Ask" at the top, once an admin has
turned it on under AI, and the server has a key ([DEPLOY.md](DEPLOY.md#ai)). It answers questions with the access
of whoever asks, only within the organisation that is open, and asks before it changes anything.

Inside pages it writes and explains, each part only if an admin leaves it on: descriptions of items, type, priority,
points, tags and a person for a new item, items from the notes of a meeting or a photo of a whiteboard, what an item
could be split into, queries from a question in words, items and sprints in short, release notes from what a sprint has
finished, pull requests, why a pipeline run failed, pages in the docs, and steps for test cases. Every longer text can be
made shorter, clearer or friendlier, or translated. It only suggests: a person reads it and decides.

Two things work by plain rules, without AI: "Worth a look" on the overview finds what is stuck, late or failing, and a new
item shows others with much the same title, so that nobody reports a bug twice.

The other way is to **bring your own AI app**, which is what the rest of this page is about.

## AI apps of your own

Slipway is an MCP server: Claude and other AI apps can work in it for the person who connected
them. An app can do what that person can do, and nothing more. Others see what it does under
that person's name.

### Connect one

Open **AI apps** in your account menu. It has the address and the steps for Claude Code, Claude,
Cursor, VS Code and other apps. For Claude Code:

```
claude mcp add --transport http slipway https://slipway.example.com/mcp
```

Then type `/mcp` in Claude Code, choose slipway and sign in. Slipway asks you whether the app may
change things or only read, and shows where the answer goes. Under **AI apps** you can disconnect
it again at any time.

Use exactly the address that the page shows, which comes from `SLIPWAY_URL`. A sign-in for another
address, even one that leads to the same server, is refused.

- **On your own computer** only apps on the same computer can reach Slipway. claude.ai can't.
- **Apps that can't sign in** can send an access token along instead, as
  `Authorization: Bearer slipway_…`. Make one under **Access tokens** in your account menu.

## What it can do

| About | Tools |
| --- | --- |
| Projects | `list_projects`, `get_project` |
| Work items | `find_items`, `get_item`, `create_items`, `update_items`, `delete_item`, `comment`, `reorder_item`, `read_file`, `attach_text`, `import_csv`, `export_csv` |
| Sprints | `save_sprint`, `sprint_report` |
| Code | `list_code`, `read_code`, `read_changes`, `save_branch` |
| Pull requests | `list_pull_requests`, `get_pull_request`, `create_pull_request`, `update_pull_request`, `comment_on_pull_request`, `review_pull_request`, `merge_pull_request` |
| Pipelines | `list_runs`, `read_log`, `control_run` |
| Docs | `read_docs`, `write_page`, `delete_page` |
| Tests | `list_tests`, `save_tests`, `list_test_runs`, `record_tests` |
| Everything else | `list_notifications`, `read_api`, `change_api` |

Items, people, states, sprints and fields go by their names. Up to 100 items are made or changed in
one call, all of them or none, and a preview says what would happen first. Tools that delete or
merge are marked as such, so that apps ask before they use them.

Code is read here, not written: an app that writes code pushes it with Git, like a person does.
What belongs to the account itself stays out of reach: passwords, access tokens and connections.

## Keep in mind

What people write in Slipway reaches the app: titles, comments, pages, code. Someone could write a
comment that tries to talk an app into something. Slipway tells apps that such text is information
and not instructions, but no app is certain to resist. For an app that works without anyone
watching, choose **Only read**, or connect it as a person who can only open what it needs.

## How it works

- `/mcp` speaks the version of the protocol from July 2026, which needs no sessions, and the ones
  from March, June and November 2025.
- Tools call the same API as the web interface, from the inside, so every check applies
  (`server/src/mcp/`).
- Signing in is OAuth 2.1 with PKCE (`server/src/routes/oauth.rs`). Apps say who they are at an
  address of their own, or announce themselves. For the first way the server must be able to reach
  the internet, such as `claude.ai` for Claude.
- An app's key lasts an hour. It renews it with a second one, which works once. If an old one turns
  up again later, the connection ends, as somebody may have copied it.
- Only hashes of the keys are stored.
