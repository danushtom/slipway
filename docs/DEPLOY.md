# Running Slipway on a server

You need a Linux server with Docker, 2 GB of memory or more, and a domain name that points
at it. Ports 80 and 443 have to be reachable.

```sh
git clone <this repository> slipway && cd slipway
cp .env.example .env      # then fill in your domain
docker compose up -d --build
```

Open `https://your-domain` and create the first account. After that, people need an
invitation, unless you set `SLIPWAY_SIGN_UP=open`. That also takes your name, address and email
address, as people have to see who runs the server. [LEGAL.md](LEGAL.md) says what else the law
asks of you.

| Service | What it does |
|---|---|
| `proxy` | Caddy. Gets the HTTPS certificate by itself and renews it |
| `slipway` | The application |
| `mongo` | The database, as a replica set of one. Not reachable from outside |
| `backup` | Makes a backup every day |
| `runner` | Carries out pipelines. Only with `--profile runner`; see [PIPELINES.md](PIPELINES.md) |

To try it on your own computer, set `SLIPWAY_DOMAIN=localhost`. The browser will warn once
about the certificate, because Caddy made it itself.

## Updating

```sh
docker compose run --rm backup once
git pull
docker compose up -d --build
```

The server upgrades the database by itself when it starts. An older version can't read an
upgraded database, so going back means restoring the backup.

## Backups

A backup holds the database, all repositories and the key for pipeline secrets, so whoever
has one has everything. They are in `./backups`, which should be copied to another place
every day, for example with `rclone` or `restic`.

```sh
docker compose run --rm backup list
docker compose stop slipway
docker compose run --rm backup restore 2027-01-31-030000
docker compose start slipway
```

What was there before a restore is not deleted but put aside in the data volume, in the
folder that the restore names at the end. Later backups leave it out. It takes up space until
you delete that folder.

Try this once before you need it.

## Email

Set `SLIPWAY_SMTP_URL` and `SLIPWAY_MAIL_FROM`. Without them, invitations are links to pass
on by hand, and someone who forgot their password needs you. Invitations are only emailed for people who
confirmed their own address:

```sh
docker compose exec slipway slipway reset-password someone@example.com
```

## Single sign-on

Any OpenID Connect service works. Register an application there with this address to return
to: `https://your-domain/api/auth/sso/callback`.

| Service | `SLIPWAY_SSO_ISSUER` | Also |
|---|---|---|
| Google | `https://accounts.google.com` | |
| Microsoft Entra ID | `https://login.microsoftonline.com/<tenant id>/v2.0` | `SLIPWAY_SSO_TRUST_EMAIL=true`, and only with your own tenant's id |
| Keycloak | `https://keycloak.example.com/realms/<realm>` | |

People are recognised by the email address the first time, and by who they are to the
service from then on. New people still need an invitation where sign-up is not open.

## Build machines

Without them, every organisation connects a runner of its own to use pipelines. With them, you
offer build minutes, and pipelines work from the first push. They run the code of strangers next to
the code of other strangers, so they need more care than anything else here.

### How jobs are kept apart

| Way | What it means | Why or why not |
|---|---|---|
| Container | Shares the kernel of the machine | One mistake in the kernel opens the machine and every other job. Fine for your own team, not for strangers |
| **gVisor** | Each job talks to a kernel of its own, written for this in a safe language. Hardly anything reaches the real one | **What we use.** Works on every ordinary cloud server, starts in a second |
| Firecracker | A small virtual machine for each job | As strong as it gets, but on AWS it needs a bare-metal server, for several dollars an hour |
| A new server for each job | AWS starts one and deletes it | Very strong. Each job waits for it, and the server needs the right to start others |

Around the sandbox there is a second wall. A firewall keeps jobs away from the machine, its network,
private addresses and the address where clouds hand out their keys (`169.254.169.254`). Only the
ports 22, 53, 80 and 443 lead out, so no spam and few of the doors that mining pools use. The runner
tries all of that when it starts, and takes no jobs if one of its trial calls gets through. A job
gets the secrets of its own project, a password for its own repository that ends with it, and
nothing else. The token of the machine stays outside.

What remains: gVisor does not protect against leaks through the processor itself, such as Spectre.
If a customer needs that ruled out, give them machines of their own as an ordinary runner. Install
updates of the system and of gVisor every month, by running the script again.

### Setting one up

1. Take a server that does nothing else, with Debian or Ubuntu. On AWS a `t4g.large` or `m7g.large`
   with 100 GB of disk is a good start. Give it **no IAM role**, no open ports in its security
   group, and lock its own address for keys:

   ```sh
   aws ec2 modify-instance-metadata-options --instance-id i-… \
     --http-tokens required --http-put-response-hop-limit 1 --http-endpoint enabled
   ```

2. Make its token on the server that runs Slipway. It is shown once:

   ```sh
   docker compose exec slipway slipway add-build-machine berlin-1
   ```

3. On the new machine, as root:

   ```sh
   git clone <this repository> slipway && cd slipway
   SLIPWAY_URL=https://slipway.example.com SLIPWAY_RUNNER_TOKEN=slipway_runner_… deploy/build-machine.sh
   ```

   It installs Docker and gVisor, sets the firewall and starts the runner. The last lines should say
   that jobs run in a sandbox and that it is waiting for jobs.

`slipway build-machines` lists them and says when each was last seen.
`slipway remove-build-machine berlin-1` takes one away; its token stops working at once.

| Setting | Default | Purpose |
|---|---|---|
| `SLIPWAY_RUNNER_JOBS` | `1` | Jobs at the same time. Memory and processors are needed for each |
| `SLIPWAY_RUNNER_CPUS`, `_MEMORY` | `2`, `4g` | The most one job can use |
| `SLIPWAY_RUNNER_DISK_GB` | `20` | A job that writes more is stopped. No larger image is fetched either |
| `SLIPWAY_RUNNER_IMAGES` | `10` | How many images to keep for later jobs. The one used longest ago goes first |
| `SLIPWAY_RUNNER_LABELS` | | For jobs with `runs_on` |

### Minutes and money

The plans have 100, 1,000 and 3,000 minutes a month, for 1, 3 and 6 jobs at the same time. Change that
in `server/src/plans.rs`. A `t4g.large` costs about $49 a month. With one job at a time it has about
43,000 minutes in it, so a minute costs a tenth of a cent if the machine is always busy, and more the
less it is used. Start with one, and add another when jobs wait.

Time is counted every few seconds while a job runs, not when it ends, so deleting a project gives no
minutes back. At the limit, a running job is stopped and others wait. To make mining not worth the
trouble, all free organisations of one owner share their minutes, one job runs at a time, and where
the server can send email, that owner has to confirm their address first.

## AI

The assistant and the help inside pages use Claude, a model of Anthropic. Without a key there is no assistant,
and everything else works as usual. **It was built and tested against a stand-in, never with a real key. Try it
yourself before customers do.**

1. Make an account at [platform.claude.com](https://platform.claude.com), add credits, and set a monthly limit
   there that you are fine with.
2. Make a key and put it into `.env` as `SLIPWAY_AI_KEY`. Keep it out of chats and repositories.
3. Restart. An admin of each organisation finds the switch under AI. It is off until then.

What it costs: `SLIPWAY_AI_MODEL` is `claude-opus-5-6`, at 4 dollars for a million tokens in and 20 out (December
2026). A question that looks up two or three things takes about 15,000 tokens in, most of them from the cache at
a twentieth of the price, and 500 out, so roughly 1 to 5 cents. Pull requests with many changes cost more. That
is an estimate. `claude-sonnet-5-6` costs half. How many answers a plan includes is in `server/src/plans.rs`, per
person and month and shared by the organisation. What each used is in the collection `ai_use`.

Anthropic keeps what it is sent for 30 days, which this model requires, and may not train with it. The privacy
policy, the terms and the processing agreement say so by themselves as soon as a key is set.

AI apps that people connect themselves need no key; see [AI.md](AI.md). An admin can forbid them under AI.

## All settings

| Name | Default | Purpose |
|---|---|---|
| `SLIPWAY_ADDR` | `127.0.0.1:4000` | Address to listen on |
| `SLIPWAY_URL` | from the above | Address people use, for links, single sign-on and [AI apps](AI.md) |
| `SLIPWAY_MONGO_URI` | `mongodb://127.0.0.1:27017` | MongoDB, version 8, as a replica set |
| `SLIPWAY_DB` | `slipway` | Database name |
| `SLIPWAY_DATA_DIR` | `data` | Folder for repositories and the key for secrets |
| `SLIPWAY_WEB_DIR` | `web/dist` | Folder with the built interface |
| `SLIPWAY_SECRET_KEY` | made on the first start | Key for secrets, as 64 hexadecimal digits |
| `SLIPWAY_SECURE_COOKIE` | `true` with an `https://` address | Sends the session cookie over HTTPS only |
| `SLIPWAY_BEHIND_PROXY` | `false` | `true` when a proxy adds `X-Forwarded-For`. Never without one |
| `SLIPWAY_SIGN_UP` | `open` on your own computer or network, otherwise `invited` | `invited` asks new people for an invitation |
| `SLIPWAY_PASSWORDS` | `on` | `off` leaves single sign-on as the only way in |
| `SLIPWAY_PLAN_CHANGES` | `open` on your own computer or network, otherwise `closed` | `closed` stops owners from switching plan themselves |
| `SLIPWAY_RATE_LIMIT` | `10000` | Requests one person may make in 15 minutes |
| `SLIPWAY_SMTP_URL`, `SLIPWAY_MAIL_FROM` | | How to send email, and from whom |
| `SLIPWAY_SSO_NAME`, `_ISSUER`, `_CLIENT_ID`, `_CLIENT_SECRET`, `_TRUST_EMAIL` | | Single sign-on |
| `SLIPWAY_AI_KEY`, `SLIPWAY_AI_MODEL` | no AI, `claude-opus-5-6` | The key for the assistant, and which model answers |
| `SLIPWAY_AI_URL` | | Only for trying things out: another address for the AI |
| `SLIPWAY_PRIVATE_HOOKS` | `false` | `true` lets webhooks call addresses in the server's own network, and AI apps describe themselves there |

| `SLIPWAY_LEGAL_NAME`, `_ADDRESS`, `_EMAIL`, `_COUNTRY`, `_OFFICER`, `_HELPERS` | | Who runs the server, for the terms and the privacy policy. See [LEGAL.md](LEGAL.md) |
| `SLIPWAY_LEGAL_DIR`, `SLIPWAY_LEGAL_DATE` | built-in texts and their date | Texts of your own, and since when they are valid |
| `SLIPWAY_BACKUPS` | `14` | How many days backups are kept. The privacy policy says so |

The compose file sets the first ones itself and closes sign-up and plan changes.

## Good to know

- One server process is meant to run at a time. Limits on attempts are counted in its memory,
  and repositories are in its folder.
- Attached files, artifacts and packages are in the database and repositories in the data
  volume. Both count towards an organisation's plan. Files are not scanned for viruses.
- AI apps connect at `/mcp` and look for `/.well-known/oauth-…`, so a proxy has to pass on both.
- Artifacts are deleted after 30 days, logs of pipelines after 180 and entries of the audit
  log after two years.
- With another proxy than Caddy, pass on the `Host` header, add `X-Forwarded-For`, and don't
  buffer `/api/events`, or live updates stall. Allow uploads of 1 GB if you use packages.
