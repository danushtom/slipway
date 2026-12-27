# Marketing guide for Slipway

Everything you need to run this site and speak about the product, without a developer.

## Who it is for, and what we say

**For** software teams of 5 to 100 people that pay for four tools and copy between them. Most sign up
and let us host it. Some need a server of their own, because of rules, customers or habit.

**Their problem:** the plan is in one tool, the code in another, the build in a third.

**Our promise:** from plan to launch in one place.

| Message | Why people can believe it |
|---|---|
| One item knows its whole story | Commits, reviews, pipeline runs and tests hang on the work item |
| Nothing to install | We host it, with updates and daily backups |
| Or in your own house | The same Slipway on one Linux server with Docker |
| Cheaper at every size | First five free, then $4. Ten people pay $20, against $30 for Azure DevOps |
| Every feature in every plan | Single sign-on, tests and audit log aren't kept for the largest plan |
| Builds from the first push | Every plan has build minutes: 100, 1,000 or 3,000 a month for the organisation. Runners of your own aren't counted |
| AI under your name | Open MCP standard, the access of one person, only reading if you like |

**We say** one place, story, launch, sign up and start. **We don't say** revolutionary, seamless, 10x,
Jira killer. **We never claim** a connection to GitHub, build machines with Windows or macOS,
security certificates or that Slipway is open source. None of that is true today.

## Before the launch

- [ ] Fill in `.env` (see `.env.example`): address, company, form, and visitor counting if you want it.
- [ ] Prices are in `src/settings.ts` and limits in `server/src/plans.rs`. Payment has to be connected
      before anyone can pay.
- [ ] **Decide the licence.** The page about hosting offers Slipway for people's own servers, but
      without a licence nobody may legally install it.
- [ ] `npm run build`, then `npm run check`. It lists everything that is still missing.
- [ ] Let a lawyer read `/notice`, the comparison pages, and the texts in the app.
- [ ] Look the name up in the trademark registers. "Slipway" is an ordinary word, and others use it.
- [ ] Decide whether you can keep these promises, or change the text:
      updates and daily backups on your servers (`hosting.astro`), a demo of half an hour with a prepared project (`contact.astro`), filling in security
      questionnaires and not suing careful testers (`security.astro`).
- [ ] Register the site at [Google Search Console](https://search.google.com/search-console) and
      [Bing Webmaster Tools](https://www.bing.com/webmasters), and hand in `/sitemap-index.xml`.

## Connect the form

The form sends leads to any address that accepts JSON. It is made for the lead intake of Dracara
(crm-lite), so you see there which campaign brought whom:

1. In Dracara, open Settings, **Lead capture keys**, and make one called "Slipway website".
2. Set `PUBLIC_LEAD_URL=https://<its api>/api/v1/lead-capture` and `PUBLIC_LEAD_KEY=<the key>`.
3. Add the address of this site to `CORS_ORIGINS` of that API.

The key can be read in the page, as with every form of this kind. It can only add leads, never read
any. If someone abuses it, revoke it and make a new one. Without these settings the page shows your
email address instead.

## Change something

| What | Where |
|---|---|
| A feature, a comparison, a post, a campaign page | `src/content`, one text file each. Copy one that is there |
| Prices, menu, announcement, quotes, logos | `src/settings.ts` |
| Start page and other single pages | `src/pages` |
| Titles and descriptions for search engines | At the top of each content file, or in `src/pages.ts` |

A post with `draft: true` shows only in the preview on your own computer. Pictures for sharing are drawn by
themselves from the headline. **Quotes must be real,** with written permission.

## Ready to use

### Search ads

Headlines, up to 30 characters:

- `Leaving Jira Data Center?`
- `Boards, Git and CI in One Tool`
- `Plan, Code and Ship Together`
- `SSO in Every Plan`
- `5 People Free, Then $4 Each`
- `Plan, Build, Test and Launch`

Descriptions, up to 90 characters:

- `Boards, code, pipelines, wiki and tests in one tool. Hosted for you, or on your server.`
- `Bring work items over with a CSV file. Every feature is in every plan. Ask for a demo.`

Send them to `/lp/leave-jira-data-center` or `/lp/ai-ready-planning`. Google lets you bid on other
brands in many countries, but keep their names out of your headline where they object to it.

### Posts

**1.** Board, code, builds and tests in four tools: every question starts with "which one is that
in?". Slipway is one tool where a story keeps its commits, its review, its
builds and its tests. Six months later, you can still ask it why.

**2.** Jira Data Center ends on 28 March 2029. If you run it on your own server, you now have to choose
between their cloud and something else. We wrote down what moving takes: what comes over, what stays
behind, and why to try it with one team for two sprints first.

**3.** For those who like to do it themselves: three commands put boards, Git, pipelines, a wiki and tests on your own Linux server. What comes
after that is the honest part: updates, backups in another place, and a restore that you have tried.
We wrote a list, so you can decide with open eyes.

### Emails after a sign-up

**Day 0, subject "Start with one project":** Export one project from your current tool as CSV, and
import it with the arrows beside New item. You see a preview before anything is created. If you would
rather start fresh, write down the next five things your team has to do.

**Day 3, subject "Let the first push prove itself":** Push a repository, add a `.slipway.yml` of ten
lines, and push again. From then on every change is tested before anybody reviews it.

**Day 10, subject "What is missing?":** You have had Slipway for ten days. What did you look for and
not find? Answer this email with one line. We read every answer.

Emails like these need a sender address, a way to stop them, and in many countries an agreement.

## The first eight weeks

| Week | Do |
|---|---|
| 1 | Let five teams you know install it by themselves. Watch where they stop |
| 2 | Fix what they stumbled over. Ask two of them for a quote |
| 3 | Publish the site. Post 1 |
| 4 | Answer questions about Jira Data Center in forums, honestly, with your name. Post 2 |
| 5 | Search ads with a small budget, for "jira alternative" and "self-hosted" searches |
| 6 | Show the connection to Claude in a video of two minutes |
| 7 | Post 3. List it in directories for self-hosted software, with the texts from `/press` |
| 8 | Compare what each source brought: teams that work with it, not clicks |

## Campaign links

Put these at the end of every link you pay for or post. The site carries them along to the form
and to the sign-up, without a cookie.

`?utm_source=linkedin&utm_medium=paid&utm_campaign=2027-01-launch&utm_content=video-a`

| Part | What goes there | Examples |
|---|---|---|
| `utm_source` | Where the link stands | google, linkedin, newsletter, partner-acme |
| `utm_medium` | What kind of link | paid, social, email, referral |
| `utm_campaign` | Year, month, name | 2027-01-launch |
| `utm_content` | Which version | video-a, headline-2 |

Small letters and hyphens only, or the reports split one campaign into three.

## What is counted

| Event | When |
|---|---|
| `Start` | Somebody presses a sign-up button. `where` says which one |
| `Demo` | Somebody presses a demo button |
| `SignIn` | A customer goes on to the app |
| `Lead` | A form was sent. This is the one to optimise ads for |
| `Announcement` | The line above the menu was pressed |

They go to Plausible, and to Google Tag Manager for people who agreed to cookies. In Plausible, add
them under Goals. In Tag Manager, use a trigger of the type "Custom event" with the same name.

## Look after it

- **Every month:** read what people typed into the form. Their words belong in the headlines.
- **Every quarter:** look up the facts on the comparison pages again, and change `checked`. A wrong
  price of a competitor can end in a warning letter.
- **Before every launch:** `npm run build`, then `npm run check`.
