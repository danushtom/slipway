// What the whole site shares. Texts of single pages are in src/content and src/pages.
const env = import.meta.env;

export const app = (env.PUBLIC_APP_URL ?? "").replace(/\/$/, "");

export const brand = {
  name: "Slipway",
  tagline: "From plan to launch in one place",
  description: "Boards, code, pipelines, docs and tests in one tool. Hosted for you, or on your own server.",
  theme: "#0b3b38",
};

/** Who runs the site, as the legal notice, the footer and the forms show it. */
export const company = {
  name: env.PUBLIC_COMPANY_NAME || "Dracara",
  address: env.PUBLIC_COMPANY_ADDRESS || "",
  city: "Chennai, India",
  email: env.PUBLIC_COMPANY_EMAIL || "hello@dracara.dev",
  site: "https://dracara.dev",
};

/** A line above the menu, for a launch or an event. Leave the text empty for none. */
export const announcement = { text: "", link: "", button: "" };

export const nav = [
  { name: "Features", href: "/features" },
  { name: "Hosting", href: "/hosting" },
  { name: "Pricing", href: "/pricing" },
  { name: "Compare", href: "/compare" },
  { name: "Blog", href: "/blog" },
];

/** On every plan, the first people cost nothing. */
export const freePeople = 5;
/**
 * The limits are those in server/src/plans.rs; change both together. `price` is in US dollars a
 * month, for each person after the free ones. null shows "On request".
 */
export const plans: { name: string; price: number | null; about: string; limits: string[]; popular?: boolean }[] = [
  { name: "Free", price: 0, about: "For a small team, or to try it.", limits: ["Up to 5 people", "3 projects", "500 MB of attached files", "100 build minutes a month"] },
  { name: "Team", price: 4, about: "For a team that ships every week.", limits: ["Up to 50 people", "50 projects", "20 GB of attached files", "1,000 build minutes a month"], popular: true },
  { name: "Business", price: 5, about: "For several teams under one roof.", limits: ["As many people as you like", "As many projects as you like", "1 TB of attached files", "3,000 build minutes a month"] },
];

/** What ten people pay elsewhere, from the official price pages. Look again every quarter. */
export const elsewhere = {
  checked: new Date("2026-12-25"),
  rows: [
    { name: "Azure DevOps, Basic", price: 30, how: "First 5 free, then $6 each", url: "https://azure.microsoft.com/en-us/pricing/details/devops/azure-devops-services/" },
    { name: "Jira, Standard", price: 84.8, how: "$8.48 each, without code, pipelines and wiki", url: "https://www.atlassian.com/software/jira/pricing" },
    { name: "Linear, Basic", price: 100, how: "$10 each, billed yearly, without code hosting", url: "https://linear.app/pricing" },
    { name: "GitLab, Premium", price: 290, how: "$29 each, billed yearly", url: "https://about.gitlab.com/pricing/" },
  ],
};

/**
 * What customers said and who they are. Only real ones, with their permission in writing: made-up
 * reviews are illegal in the EU, the UK and the USA. Nothing shows while the lists are empty.
 */
export const quotes: { text: string; name: string; role: string; company: string }[] = [];
export const logos: { name: string; file: string }[] = [];

export const lead = { url: env.PUBLIC_LEAD_URL ?? "", key: env.PUBLIC_LEAD_KEY ?? "" };
export const newsletter = env.PUBLIC_NEWSLETTER_URL ?? "";
export const plausible = { domain: env.PUBLIC_PLAUSIBLE_DOMAIN ?? "", src: env.PUBLIC_PLAUSIBLE_SRC || "https://plausible.io/js/script.js" };
export const gtm = env.PUBLIC_GTM_ID ?? "";
export const googleVerification = env.PUBLIC_GOOGLE_VERIFICATION ?? "";

/** Links into the application. Without its address they lead to the contact form. */
export const signUp = app ? `${app}/` : "/contact";
export const signIn = "/sign-in";
export const legal = (page: string) => (app ? `${app}/legal/${page}` : "/notice");
export const day = (date: Date) => date.toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
