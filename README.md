# Slipway

Planning, code, pipelines, tests and docs in one place, for one team or many separate
organisations: boards with your own workflow and fields, sprints, queries and dashboards; Git
repositories with pull requests; pipelines with live logs and approvals; a wiki, test runs and
package feeds. Changes by others appear on screen as they happen. An assistant
answers questions and helps with writing, if an admin wants that, and Claude and other AI apps can work in
it too, always with the access of whoever asks.

- [docs/DEPLOY.md](docs/DEPLOY.md): run it on a server with Docker, and all settings
- [docs/PIPELINES.md](docs/PIPELINES.md): write pipelines and set up runners
- [docs/AI.md](docs/AI.md): the assistant, and connecting Claude and other AI apps
- [docs/PLAN.md](docs/PLAN.md): how it is built, and what is open
- [site/](site/README.md): the public website, and [a guide for marketing](site/MARKETING.md)

## Run it

You need Rust, a C compiler (WinLibs GCC on Windows), Node.js, Git 2.41 or newer, and MongoDB
running as a replica set, which transactions depend on. In PowerShell, from this folder:

```powershell
cd web; npm install; npm run build; cd ..
cargo run --release
```

Open <http://127.0.0.1:4000>, create an account, then an organisation and a project. Data goes into the `slipway` database, and repositories into the `data` folder.

### With sample data

This uses a separate database, so it never mixes with real work:

```powershell
$env:SLIPWAY_DB = "slipway_demo"; cargo run
node scripts/seed-demo.mjs --large   # in a second terminal
node scripts/seed-docs.mjs
node scripts/seed-code.mjs
```

The demo sign-in details are at the top of `scripts/seed-demo.mjs`.

## In and out

- **Items** come in from any CSV file: a spreadsheet, Jira, Azure DevOps or another tool. Use the
  arrows beside New item. You say what each column is and see what would happen before it does.
- **Changing many at once:** export items, change them in a spreadsheet and import the file again.
  Rows with a key change that item. An empty cell empties the field.
- **Sprints, test cases, pages and invitations** can be imported on their own pages. Pages come from
  Markdown files, a folder of them, or a ZIP file.
- **Lists** can be exported where they are shown: items, queries, sprints, test cases, results of test
  runs, members and the audit log as CSV, and docs as Markdown.
- **Everything:** a project's settings have a button that puts all of it into one ZIP file, but for
  repositories, which Git takes out whole.

## Settings

They are environment variables, all listed in [docs/DEPLOY.md](docs/DEPLOY.md#all-settings). For
use on your own computer none has to be set.

## Develop

Run `cargo run`, and `npm run dev` in `web/`, then open the address Vite prints. Changes to
the interface show at once.

| Check | Command |
|---|---|
| Server and runner tests (need MongoDB and Git) | `cargo test --workspace` |
| Rust lint and format | `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check` |
| Interface types and build | `npm run build` in `web/` |
| Interface lint and tests | `npm run lint` and `npm test` in `web/` |

After adding or updating packages, run `node scripts/licences.mjs`. It writes the list of open
source parts that everyone gets to see.

## Updating

The server upgrades an existing database by itself when it starts. Back it up first, for
example with `mongodump --db slipway`, because an older version cannot read an upgraded one.

## Organisations and plans

Each organisation has its own people and projects, and cannot see any other. Owners and
admins can open every project in theirs; members see only the projects they are added to.

What each plan allows is set in [server/src/plans.rs](server/src/plans.rs). The numbers there
are starting values. No payment is taken yet, so any owner can switch plan for free.

## Before putting it on a network

Use the Docker setup in [docs/DEPLOY.md](docs/DEPLOY.md), which takes care of HTTPS, closed
sign-up, backups and a database that nobody else can reach. If you set it up another way, go
through the settings there first: started without any, the server is open to everyone who can
reach it, and is meant for one computer.

Letting other people in makes you responsible for them. [docs/LEGAL.md](docs/LEGAL.md) says what
Slipway does about that by itself, and what only you can do.
