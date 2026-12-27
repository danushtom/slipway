---
name: Pipelines
order: 3
title: Pipelines on our machines, or on yours
description: Test and deliver with every push. One YAML file, build minutes in every plan, runners of your own if you like, live logs, approvals and encrypted secrets.
headline: Every push proves itself
lead: Write one file and push. Our machines do the rest, and each change is tested before anyone reviews it.
shot: ../../assets/shots/run.webp
alt: The jobs of a pipeline run are opened one by one, down to the log of a step
clip: pipeline
points:
  - title: One file beside the code
    text: Jobs, steps and conditions live in .slipway.yml, so a change to the pipeline is reviewed like any other.
  - title: Machines that are there already
    text: Every plan has build minutes. Each job runs sealed off from all others, in the image you choose, and is deleted when it ends.
  - title: Or your own
    text: Connect a computer of yours, even behind a firewall. It goes first, and its minutes don't count. Every plan has room for 50 of them.
  - title: Logs as they happen
    text: Read along while a job runs, and open only the step that failed.
  - title: Approvals
    text: Protect production with an environment. The job waits until one of the people you named says yes.
  - title: Secrets
    text: Stored encrypted, and given only to the jobs that name them.
faq:
  - q: How many build minutes are included?
    a: 100 a month on Free, 1,000 on Team and 3,000 on Business, for the whole organisation. Only the time a job really runs counts.
  - q: What if our code must not leave the house?
    a: Connect a runner of your own and switch ours off in the settings. Then jobs only go to your computers.
  - q: Can a job build Docker images?
    a: Not on our machines, because jobs get no access to Docker there. On a runner of your own it can.
  - q: What can start a pipeline?
    a: A push, a pull request or a click. You say in the file which branches count.
---

## What a pipeline looks like

```yaml
on:
  push: [main]
  pull_request: [main]

jobs:
  test:
    image: node:24
    steps:
      - npm ci
      - npm test
  publish:
    needs: test
    only: main
    environment: production
    secrets: [DEPLOY_KEY]
    steps: [./publish.sh]
```

Jobs without `needs` run side by side. Files that a job names under `artifacts` are kept for 30 days and handed to the jobs after it.
