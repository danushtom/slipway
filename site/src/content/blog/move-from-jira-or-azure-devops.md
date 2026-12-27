---
title: How to move from Jira or Azure DevOps with a CSV file
description: What to export, what gets lost on the way, and an order of steps that lets a team try the new place before it leaves the old one.
date: 2026-12-25
topic: Moving over
---

Most teams put off a move because they picture one terrible weekend. It goes better as a small test, followed by a short cut-over. Here is the order we recommend.

## 1. Tidy up first

An import carries over the mess as well. Before you export, close what nobody will ever do. If an item hasn't been touched in a year, it is a wish, not a plan.

## 2. Export

**In Jira,** open the list of work items you want, and export it as CSV with all fields.

**In Azure DevOps,** make a query with the columns you care about: ID, type, title, state, assigned to, priority, story points, tags and description. Then export it to CSV.

Start with one project.

## 3. Look at the preview

Upload the file with the arrows beside **New item**. Slipway recognises files from both tools and suggests what each column becomes. Look at three things:

- **States.** Match each old state to one of yours. This is a good moment to drop the ones nobody could explain.
- **People.** They are recognised by email address or name, so invite them first.
- **Types.** Epics, stories, tasks and bugs translate directly. Anything else needs a decision.

Nothing is created until you confirm.

## 4. Know what stays behind

A CSV file has no attachments. Jira's can hold the comments, and Slipway takes them along. The one from
Azure DevOps has none. So:

- Each imported item notes where it came from and its old number, so you can look it up there.
- Keep the old tool readable for a few months, with one or two people who can still get in.

## 5. Bring the code

```sh
git clone --mirror https://old.example.com/shop.git
cd shop.git
git push --mirror https://slipway.example.com/git/acme/SHOP/shop.git
```

This takes branches, tags and the whole history along. Open pull requests don't come over, so merge them before.

## 6. Work in it for two sprints

One team, real work, both tools still there. After two sprints you will know which fields you miss and which you were glad to lose. Then move the next team, and set a day on which the old tool becomes read-only.

That last step matters most. Two places to write things down is worse than either of them.
