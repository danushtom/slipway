import { getCollection } from "astro:content";

/** Title and description of every page that is not written in src/content. */
export const PAGES: Record<string, { title: string; description: string }> = {
  "/": { title: "Slipway: plan, build and launch in one place", description: "Boards, Git, pipelines, docs and tests in one tool, hosted for you or on your own server. Bring your work over from Jira or Azure DevOps with a CSV file." },
  "/features": { title: "Features", description: "Everything in Slipway: boards and sprints, Git and pull requests, pipelines, docs, tests, dashboards, AI, and a connection for AI apps." },
  "/hosting": { title: "Hosted by us, or on your own server", description: "Sign up and start on our servers, with updates and daily backups taken care of. Or run the same Slipway on a Linux server of your own." },
  "/pricing": { title: "Pricing", description: "The first five people are free on every plan, then $4 a month each. Every feature is in every plan. See what ten people pay here and elsewhere." },
  "/compare": { title: "How Slipway compares", description: "Slipway next to Azure DevOps and Jira: prices, hosting and what is included, with sources and the date we looked. Also when not to choose us." },
  "/security": { title: "Security", description: "How Slipway keeps organisations apart, stores passwords and secrets, signs people in and records what happened. Written for the person who has to approve it." },
  "/blog": { title: "Blog", description: "Notes on planning, shipping and moving between tools, from the people who build Slipway." },
  "/changelog": { title: "What's new", description: "Every change to Slipway worth knowing about, newest first." },
  "/sign-in": { title: "Sign in", description: "Go to your organisation in Slipway, on our servers or on your own. Help for when you can't get in." },
  "/contact": { title: "Ask for a demo", description: "See Slipway with work like yours in it, or ask us anything about moving over, hosting and plans. We answer by email." },
  "/thanks": { title: "Thank you", description: "Your message has arrived. We will answer by email as soon as we can. Here is what to read until then." },
  "/press": { title: "Press and brand", description: "Logo, colours, screenshots and short texts about Slipway, ready to use in articles, talks and app directories." },
  "/notice": { title: "Legal notice and privacy", description: "Who runs this website, what it knows about you when you visit or write to us, and what you can ask of us." },
  "/404": { title: "Page not found", description: "There is no page at this address. It may have moved, or the link has a typing mistake in it." },
};

/** Posts, newest first. Drafts show only in the preview on one's own computer. */
export const posts = async () =>
  (await getCollection("blog", ({ data }) => import.meta.env.DEV || !data.draft))
    .sort((a, b) => +b.data.date - +a.data.date);

export const inOrder = <T extends { data: { order: number } }>(list: T[]) => list.sort((a, b) => a.data.order - b.data.order);

/** Every address with its title, for the pictures that show when somebody shares a link. */
export async function allTitles() {
  const of = async (name: "features" | "compare" | "campaigns", base: string) =>
    (await getCollection(name)).map((e) => [`${base}/${e.id}`, e.data.headline] as const);
  return new Map<string, string>([
    ...Object.entries(PAGES).map(([path, p]) => [path, path === "/" ? "From plan to launch in one place" : p.title] as const),
    ...(await of("features", "/features")),
    ...(await of("compare", "/compare")),
    ...(await of("campaigns", "/lp")),
    ...(await posts()).map((p) => [`/blog/${p.id}`, p.data.title] as const),
  ]);
}
export const pictureOf = (path: string) => `/og${path === "/" ? "/home" : path}.png`;
