# Slipway: project plan

Slipway (working name) is a self-hosted project management and DevOps tool. It covers the
same ground as Azure DevOps and Jira: planning, sprints, code, builds and docs in one place.
It is an original product with its own name, look, wording and code.

## Stack

| Layer | Choice | Why |
|---|---|---|
| Server | Rust, Axum, Tokio | Fast, low memory, ships as one executable |
| Database | MongoDB, local, database `slipway` | Work items vary by type, which suits documents |
| Web interface | React, TypeScript, Vite, Tailwind, shadcn/ui | Accessible components in a plain white design |
| Live updates | Server-sent events | Simple, one-way, works through proxies |
| Code | The `git` program on bare repositories | The real thing, with every feature clients expect |
| Pipelines | Docker containers, driven by a runner of its own | Runners can stand anywhere and need no open port |
| Login | Argon2 password hashes, HttpOnly session cookie | No tokens exposed to page scripts |

Rust makes the server fast. How fast the app feels also depends on database indexes and on
how little the browser has to load, so both are treated as requirements.

## Data model

| Collection | Holds | Key indexes |
|---|---|---|
| `users` | Name, email, password hash | unique `email` |
| `photos` | Profile photos, 256 pixels square | by `_id`, the user |
| `sessions` | Hashed session token, expiry | TTL on `expires_at` |
| `orgs` | Name, web address, plan, members with roles, project count | unique `slug`; `members.user_id` |
| `invitations` | Hashed link token, email, role, expiry | `org_id + email`; TTL on `expires_at` |
| `projects` | Organisation, key (such as `WEB`), name, members with roles, states, own fields, working days | unique `org_id + key` |
| `purges` | Deleted projects whose contents are still being removed | by `_id`, the project |
| `work_items` | Type, title, state, assignee, parent, sprint, rank, tags, points, revision | unique `project_id + number`; `project_id` with `rank`, and with `state`, `sprint_id` or `parent` before it |
| `sprints` | Name, goal, start and end dates, each person's capacity | `project_id + start` |
| `comments` | Discussion on a work item | `item_id + _id` |
| `activity` | Who changed which field, from what, to what | `item_id + _id` |
| `attachments` | Name, type, size and uploader of a file; contents are in GridFS (`files`) | `item_id + _id` |
| `notifications` | Who is told what, and whether they read it | `user_id + _id`; TTL of 90 days |
| `sprint_log` | Every change to a sprint's size or finished work | `project_id + sprint_id + at` |
| `queries` | Saved queries, private or shared with the project | `project_id + name` |
| `dashboards` | Widgets, in order | `project_id` |
| `events` | Notes that something changed, for live updates | TTL of one day |
| `tokens` | Hashed access tokens, read or write | `user_id`; TTL on `expires_at` |
| `mail_tokens`, `sso_states` | What is behind links in emails, and sign-ins under way | TTL on `expires_at` |
| `repos` | Name, default branch, branch rules, size; the contents are in the data folder | unique `project_id + name` |
| `pulls`, `pull_comments` | Pull requests with reviewers and votes, and their discussion | unique `repo_id + number`; `pull_id + _id` |
| `code_links` | Commits that mention a work item | `project_id + number` |
| `runs`, `jobs`, `logs` | Pipeline runs, their jobs, and what those wrote | `project_id + number`; `run_id + position`; `job_id + _id`, TTL of 180 days |
| `runners`, `environments`, `secrets` | Who does jobs, where they deliver to, and what they may use | `token`; `project_id + name` |
| `kept`, `packages` | Artifacts and package files (contents in GridFS), and versions of packages | `run_id`; unique `project_id + name + version` |
| `pages`, `page_versions` | The wiki and its history | `project_id + position`; `page_id + rev` |
| `test_cases`, `test_runs` | Tests step by step, and results | unique `project_id + number` |
| `hooks`, `deliveries` | Webhooks and their calls | `project_id`; `status + next_at`, TTL of 14 days |
| `audit` | Who changed people, access and settings | `org_id + _id`; TTL of two years |
| `counters` | Next numbers of work items, runs and tests per project | by `_id` |

Rules that shape the code:

- **Organisations are sealed off from each other.** Every project address includes its
  organisation, and one function (`project_access`) is the only way to load a project. It
  checks the organisation first. Outsiders get "not found" for everything.
- **Plan limits are checked in the same write that uses them up**, so people acting at the
  same moment cannot get past them. The limits live in `server/src/plans.rs`.
- **Numbers** come from an atomic `$inc` on `counters`, so two people creating items at once
  never get the same number.
- **Edits carry a revision.** Saving over someone else's newer change returns a conflict
  instead of silently overwriting it.
- **Lists that grow without limit load in pages.** Each page starts after the last row of the
  one before, so nothing is skipped or repeated when items are added in between.
- **Ordering uses a fractional rank**, so dragging a card updates one document, not the column.
- **An edit and its history entry are saved in one transaction**, so the history can never
  disagree with the item. This needs MongoDB to run as a replica set; the local one does (`rs0`).
- **Live updates say that something changed, never what.** Each write adds a note to `events`
  in its own transaction, and a MongoDB change stream passes it to open pages. They fetch the
  change the normal way, which checks access. One browser tab holds the connection for all.
- **An item keeps the id of its state and also what that state means** (not started, in
  progress or finished). When a workflow changes, `settle` in `server/src/workflow.rs` brings
  the items and the sprints' log in line, and carries on after a restart if it was cut short.
- **Queries are data, not code.** Every field and comparison is checked against a fixed list
  before it reaches MongoDB, and the project is always part of the filter.
- **Old databases are upgraded when the server starts.** Back up before updating.
- **Burndown is added up from a log**, not from daily snapshots, so it is exact even for days
  when the server was not running.
- **Files that are not pictures are always saved, never opened in the page**, because an
  uploaded web page could otherwise act as whoever opens it.

## Phases

### 1. Boards (built)
- Sign up, sign in, sign out, profile photo, name and password
- Projects with members and roles (admin, member, viewer)
- Work items: epic, feature, story, task, bug, with parent and child links
- Board with drag and drop, backlog, sprints
- Comments, change history, tags, search and filters

Done when: two users can plan a sprint and move work across the board, and the API tests pass.

### 2. Organisations and plans (built, except payment)
- Organisations with owners, admins and members, and a switcher between them
- Invitations by private link
- Free, Team and Business plans with limits on people and projects
- Project settings and deletion
- Still to do: taking payment. It needs an account with a provider such as Stripe, and
  decisions on prices, billing period and what happens when a payment fails

### 3. Planning depth (built)
- Live updates, notifications with mentions and following, and file attachments with a
  storage limit per plan
- Workflows per project: states with an icon, a limit and rules for where items can go next
- Own fields per project: text, number, date or choice
- Burndown, velocity, and capacity with working days and days off
- Saved queries, and dashboards made of widgets

### 4. Code (built)
- Git hosting over HTTPS with access tokens, file, commit and branch browsing
- Pull requests with reviews, comments on lines, branch rules, merge and squash, and links to
  work items, which can be finished by the merge

### 5. Pipelines (built)
- Pipelines defined in YAML, a separate Rust runner that works in containers, live logs
- Artifacts, environments, approvals and encrypted secrets. See [PIPELINES.md](PIPELINES.md)

### 6. Docs and testing (built)
- Wiki in Markdown with versions, test cases and test runs, feeds for npm packages and files

### 7. Production readiness (built)
- Email: address checks, password reset, invitations, news about what was not seen
- Closed sign-up, single sign-on, audit log, access tokens, signed webhooks
- Docker setup with HTTPS and daily backups, rate limits, import from Jira and Azure DevOps.
  See [DEPLOY.md](DEPLOY.md)

### 8. In, out and AI (built)
- Import of items from any CSV file with a preview, also to change many at once. Import of sprints,
  test cases, pages and invitations. Export of every list, and of a whole project
- An MCP server with which AI apps work as the person who connected them, and a sign-in for them.
  See [AI.md](AI.md)
- An assistant that works through the same tools and asks before it changes anything, help inside pages, and
  "Worth a look", which finds what is stuck or failing by plain rules
- Positions of people, such as Developer

### 9. Ready for strangers (built)
- Terms, privacy policy, data processing agreement and contact page, filled from the server's
  settings. People agree when they sign up, and again when the terms change. See [LEGAL.md](LEGAL.md)
- People can take a copy of their data and delete their account, and end emails with one click
- A new password after a reset ends every other way into the account
- A public server is closed unless it is told otherwise, and says who runs it
- A list of all open source parts and their licences

### Open
- Connecting GitHub, for teams that keep their code there
- Taking payment for plans. Needs an account with a payment provider, and prices
- More than one server process at a time: limits are counted in memory, and repositories are
  in a folder of one machine
- Package feeds for more tools than npm
- A second step when signing in with a password. Until then, single sign-on can ask for one
- A stronger wall around pipeline jobs, such as a fresh virtual machine for each, before
  strangers may use the same runners

## Layout

```
server/   Rust API (routes, models, auth, database, Git) and the legal texts
runner/   Program that carries out pipeline jobs
web/      React interface
deploy/   HTTPS proxy settings and the backup script
scripts/  Sample data and the list of licences
docs/     This plan, deployment, the law, pipelines and AI apps
```
