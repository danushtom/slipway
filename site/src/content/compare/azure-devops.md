---
name: Azure DevOps
order: 1
title: Slipway or Azure DevOps?
description: "Slipway next to Azure DevOps Services and Server: price, hosting, pipelines and test management, with sources. And when Azure DevOps fits better."
headline: The same ground, with fewer things to buy
lead: Both cover boards, Git, pipelines, tests and packages. They differ in how tests are sold, how builds are counted and where you can run them.
checked: 2026-12-25
rows:
  - topic: Hosted for you
    us: Yes, by us
    them: Azure DevOps Services, run by Microsoft
  - topic: On your own server
    us: Any Linux server with Docker. The database comes with it
    them: Azure DevOps Server, on Windows with SQL Server. SQL Server on Linux isn't supported
  - topic: Price per person
    us: First 5 people free, then $4 a month each. $5 for more than 50 people
    them: First 5 people free on Basic, then $6 a month each
  - topic: Test plans
    us: In every plan
    them: In Basic + Test Plans, $52 a month per person
  - topic: Pipelines on your machines
    us: Up to 50 runners, with no charge for any
    them: One job at a time is free, each further one is $15 a month
  - topic: Hosted build machines
    us: 100 minutes a month free, 1,000 on Team and 3,000 on Business, with up to 6 jobs at a time
    them: 1,800 minutes a month free, then $40 a month per job at a time
  - topic: Package feeds
    us: npm packages and files, within the storage of your plan
    them: Azure Artifacts, 2 GiB free, then paid by size
  - topic: AI
    us: Inside pages and as an assistant, off until you turn it on. An MCP server for your own apps
    them: Not part of this comparison
chooseUs:
  - Your testers need test cases, and $52 a month for each is too much
  - You want the choice between our servers and a Linux server of your own
  - You have machines for builds and don't want to count parallel jobs
chooseThem:
  - You need many hosted build minutes for free, or hosted machines with Windows or macOS
  - You need packages other than npm, such as NuGet or Maven
  - You depend on its marketplace, or on support from Microsoft
sources:
  - { name: "Azure DevOps Services pricing", url: "https://azure.microsoft.com/en-us/pricing/details/devops/azure-devops-services/" }
  - { name: "Azure DevOps Server requirements", url: "https://learn.microsoft.com/en-us/azure/devops/server/requirements" }
trademark: Azure DevOps is a trademark of Microsoft. Slipway has no connection with Microsoft.
faq:
  - q: Can we move over from Azure DevOps?
    a: Work items come over as a CSV file, exported from a query. Slipway knows its columns and turns formatted text into plain text. Repositories come over with git push. Pipelines have to be written again, because the files look different.
  - q: Do we have to move everything at once?
    a: No. Start with one project. Repositories can live in both places while you try it, since both are ordinary Git.
---

## What moving takes

Work items and repositories are the easy part. The pipelines take the most time, so start with one repository, write its `.slipway.yml`, and let both run side by side until the results match.
