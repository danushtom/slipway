# Pipelines

A pipeline tests and delivers code by itself. It is described in a file named `.slipway.yml`
at the top of a repository, and carried out by runners: programs on computers of your own.

```yaml
name: Website                 # shown in the list of runs
on:
  push: [main, "release/*"]   # branches; leave the list out for all of them
  pull_request: [main]        # pull requests into these branches
variables:                    # for every job
  NODE_ENV: test

jobs:
  test:
    image: node:24            # container to run in; debian:stable-slim if left out
    steps:                    # each is a shell script and stops at its first error
      - npm ci
      - name: Unit tests
        run: |
          npm test
          npm run report
    artifacts: [report/]      # files and folders to keep, 30 days long

  publish:
    needs: test               # waits for it, and gets its artifacts
    only: main                # skipped on other branches
    environment: production
    secrets: [DEPLOY_KEY]
    steps: [./publish.sh]
```

Without `on:`, a pipeline runs with every push. A push to a branch that has an open pull
request counts for that pull request, unless the push alone would already start a run.

| For a job | Meaning |
|---|---|
| `steps` | What to do. Required, up to 50 |
| `image` | Container image to run in |
| `needs` | Jobs that have to pass first. Others run at the same time |
| `only` | Branches it runs on, such as `main` or `release/*` |
| `variables` | Settings for this job, on top of the shared ones |
| `secrets` | Names of the secrets it gets, as variables of the same name |
| `artifacts` | Files and folders to keep, up to 10, also when a step fails |
| `environment` | Where it delivers to. May need approval |
| `runs_on` | Label a runner must have to take it |
| `timeout` | Minutes it may take, up to 360. 60 if left out |

Every job also has `CI`, `SLIPWAY_BRANCH`, `SLIPWAY_SHA`, `SLIPWAY_RUN`, `SLIPWAY_JOB`,
`SLIPWAY_REPO`, `SLIPWAY_PROJECT`, `SLIPWAY_PULL` and `SLIPWAY_ENVIRONMENT`.

## Where jobs run

On the build machines of whoever runs the server, if there are any, or on a runner of your own.

**Our build machines** need no setting up. Each plan has a number of minutes a month and of jobs
at the same time, which the plan page shows. Real time counts, from the moment a machine takes a
job until it ends. A job can take up to 60 minutes there. Each one gets a sandbox of its own that is
deleted afterwards, with 2 processors, 4 GB of memory and 20 GB of disk unless the operator chose
otherwise. From inside, a job reaches the internet over the ports 22, 80 and 443, and nothing else:
no other job, no private address, no mail server. Docker isn't available to jobs, so build images
on a runner of your own.

**A runner of your own** goes first whenever it is connected and has the label that a job asks for.
What it does is never counted. Owners and admins can also switch our machines off under Settings.
Then your code only goes to computers of yours.

A run that waits says why: because minutes are used up, because others of yours are still running,
or because nobody has the label it asks for.

## Runners

An organisation's owners and admins add runners under Settings, which gives a token. A runner
asks the server for work, so it needs no open port. It carries out jobs in Docker containers
and needs Docker and Git.

On the server itself, next to Slipway:

```sh
SLIPWAY_RUNNER_TOKEN=... docker compose --profile runner up -d --build
```

On another computer:

```sh
docker build --target runner -t slipway-runner .
docker run -d --restart unless-stopped --name slipway-runner \
  -e SLIPWAY_URL=https://slipway.example.com -e SLIPWAY_RUNNER_TOKEN=... \
  -v /var/run/docker.sock:/var/run/docker.sock slipway-runner
```

| Setting | Default | Purpose |
|---|---|---|
| `SLIPWAY_URL` | | Address of the server |
| `SLIPWAY_RUNNER_TOKEN` | | The token from the settings page |
| `SLIPWAY_RUNNER_JOBS` | `1` | Jobs to do at the same time |
| `SLIPWAY_RUNNER_LABELS` | | Labels, separated by commas, for `runs_on` |
| `SLIPWAY_RUNNER_MEMORY` | `2g` | Most memory for a job |
| `SLIPWAY_RUNNER_CPUS` | `2` | Most processors for a job |
| `SLIPWAY_RUNNER_NETWORK` | `bridge` | Docker network for jobs |
| `SLIPWAY_RUNNER_MODE` | `container` | `host` runs steps right on the computer, without a container. `sandbox` is for the code of strangers; see [DEPLOY.md](DEPLOY.md#build-machines) |
| `SLIPWAY_RUNNER_SHELL` | `sh` | Shell for `host` mode |
| `SLIPWAY_RUNNER_DIR` | temporary folder | Where code is checked out |

## What to know about safety

- A job runs whatever is in the repository, so everyone who can push decides what runs. The
  container limits memory, processors and rights, but it is not a wall against someone
  determined, and the runner itself controls Docker on its computer, which is as good as
  being its administrator. Give runners a computer of their own, with nothing else on it,
  and share them only with people you trust. The build machines of a server do the jobs of
  strangers, so they work differently: see [DEPLOY.md](DEPLOY.md#build-machines).
- Jobs can reach the network the runner is in, except on such a build machine.
- Anyone who can push can write a job that asks for a project's secret and sends it
  somewhere. Keep a secret for an environment that needs approval when that matters.
- Secrets are encrypted in the database and hidden in logs line by line. A job that changes
  one, for example by encoding it, gets it past that.
- The key for the secrets is `secret.key` in the data folder, or `SLIPWAY_SECRET_KEY`. Back
  it up apart from the database. Without it, secrets have to be entered again.
