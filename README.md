# Slipway

A project management tool for one team or many separate organisations: boards with your own
workflow and fields, backlogs, sprints with burndown, velocity and capacity, saved queries,
dashboards, notifications and file attachments now, with code, pipelines and docs
planned. Changes by others appear on screen as they happen. See [docs/PLAN.md](docs/PLAN.md) for the design and what comes next.

## Run it

You need Rust, a C compiler (WinLibs GCC on Windows), Node.js, and MongoDB running as a
replica set, which transactions depend on. In PowerShell, from this folder:

```powershell
cd web; npm install; npm run build; cd ..
cargo run --release
```

Open <http://127.0.0.1:4000>, create an account, then an organisation and a project. Data goes into the `slipway` database.

### With sample data

This uses a separate database, so it never mixes with real work:

```powershell
$env:SLIPWAY_DB = "slipway_demo"; cargo run
node scripts/seed-demo.mjs --large   # in a second terminal
```

The demo sign-in details are at the top of `scripts/seed-demo.mjs`.

## Settings

Set these as environment variables.

| Name | Default | Purpose |
|---|---|---|
| `SLIPWAY_MONGO_URI` | `mongodb://127.0.0.1:27017` | MongoDB connection |
| `SLIPWAY_DB` | `slipway` | Database name |
| `SLIPWAY_ADDR` | `127.0.0.1:4000` | Address to listen on |
| `SLIPWAY_WEB_DIR` | `web/dist` | Folder with the built interface |
| `SLIPWAY_SECURE_COOKIE` | `false` | Set to `true` when served over HTTPS |
| `SLIPWAY_PLAN_CHANGES` | `open` | `closed` stops owners from switching plan themselves |

## Develop

Run `cargo run`, and `npm run dev` in `web/`, then open the address Vite prints. Changes to
the interface show at once.

| Check | Command |
|---|---|
| API tests (need MongoDB) | `cargo test` |
| Rust lint and format | `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` |
| Interface types and build | `npm run build` in `web/` |
| Interface lint and tests | `npm run lint` and `npm test` in `web/` |

## Updating

The server upgrades an existing database by itself when it starts. Back it up first, for
example with `mongodump --db slipway`, because an older version cannot read an upgraded one.

## Organisations and plans

Each organisation has its own people and projects, and cannot see any other. Owners and
admins can open every project in theirs; members see only the projects they are added to.

What each plan allows is set in [server/src/plans.rs](server/src/plans.rs). The numbers there
are starting values. No payment is taken yet, so any owner can switch plan for free.

## Before putting it on a network

- Set `SLIPWAY_PLAN_CHANGES=closed`, or anyone can put themselves on the largest plan.
- Serve it over HTTPS and set `SLIPWAY_SECURE_COOKIE=true`.
- Turn on authentication in MongoDB and put the login in `SLIPWAY_MONGO_URI`.
- Anyone who can reach the server can create an account, and email addresses are not checked.
  There is no password reset yet.
- Sign-in limits count by network address. Behind a reverse proxy everyone shares the proxy's
  address, so set limits in the proxy as well.
- Attached files are stored in MongoDB, up to 25 MB each, so include them when planning disk
  space and backups. They are not scanned for viruses.
- A reverse proxy must pass `/api/events` through without buffering, or live updates stall,
  and must allow request bodies of 25 MB.
- `GET /api/health` answers 200 when the server can reach its database.
