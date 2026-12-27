---
name: Jira
order: 2
title: Slipway or Jira?
description: "Slipway next to Jira: what is included, prices, single sign-on and what comes after Data Center. With sources, and when Jira fits better."
headline: One tool, where Jira is one of several
lead: Jira plans the work. Code, pipelines and the wiki are products of their own beside it. In Slipway they are parts of one tool.
checked: 2026-12-25
rows:
  - topic: Free plan
    us: Up to 5 people, 3 projects and 500 MB of files, with every feature
    them: Up to 10 people and 2 GB of files
  - topic: Price per person
    us: First 5 people free, then $4 a month each. $5 for more than 50 people
    them: Listed at $8.48 a month for Standard and $15.56 for Premium. It varies with team size and billing period
  - topic: Code and pipelines
    us: Included
    them: Bitbucket, a separate product
  - topic: Wiki
    us: Included
    them: Confluence, a separate product
  - topic: Single sign-on
    us: In every plan, with any OpenID Connect service
    them: Needs Atlassian Guard Standard on Free, Standard and Premium
  - topic: Audit log
    us: In every plan
    them: From Standard
  - topic: Planning across teams
    us: Queries and dashboards for each project
    them: Advanced planning from Premium
  - topic: Hosted for you
    us: Yes, by us
    them: Yes, by Atlassian
  - topic: On your own server
    us: Any Linux server with Docker
    them: Not for new customers. Sales of Data Center to them ended on 30 March 2026, and it ends for everyone on 28 March 2029
  - topic: Ready-made connections
    us: API, webhooks and MCP
    them: More than 3,000 apps and integrations
chooseUs:
  - You would like the plan, the code and the wiki in one place
  - You need single sign-on without another subscription
  - You run Jira on your own server and don't want to give that up
chooseThem:
  - You rely on apps from the Atlassian Marketplace
  - Several teams plan together across projects, with dependencies
  - Up to ten people need a free plan
sources:
  - { name: "Jira pricing", url: "https://www.atlassian.com/software/jira/pricing" }
  - { name: "Atlassian on the end of Data Center", url: "https://www.atlassian.com/blog/announcements/atlassian-ascend" }
  - { name: "Jira features", url: "https://www.atlassian.com/software/jira" }
trademark: Jira, Confluence, Bitbucket and Atlassian are trademarks of Atlassian. Slipway has no connection with Atlassian.
faq:
  - q: What comes over from Jira?
    a: Titles, descriptions, types, states, priorities, points, labels and who has an item, from the CSV file that Jira exports. Comments come along if the file has them. Attachments stay behind, and each item notes its old number, so you can look them up.
  - q: Can we rebuild our workflow?
    a: States, limits and which state may follow which, yes. Slipway has no automation rules like Jira's, but webhooks and the API can do such things.
---

## If you are on Data Center

You have until 28 March 2029, and existing customers can still buy licences until 30 March 2028. That is enough time to try something with one team first. Export one project, import it here, and work in it for two sprints before you decide.
