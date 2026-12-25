import { useQuery } from "@tanstack/react-query";
import { MailIcon, MapPinIcon, PrinterIcon, UserRoundIcon } from "lucide-react";
import { useEffect } from "react";
import type { ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import type { Components } from "react-markdown";
import { Link, Navigate, useLocation, useParams } from "react-router";
import remarkGfm from "remark-gfm";
import { Button } from "@/components/ui/button";
import { parseDay } from "../dates";
import { useTitle } from "../hooks";
import { LineSkeletons, Loading } from "../loading";
import type { LegalTexts } from "../ownApi";
import { ownApi } from "../ownApi";
import { TabNav } from "../TabNav";
import { ErrorText } from "../ui";
import { useServerSettings } from "./SignIn";

const TEXTS = {
  terms: "Terms",
  privacy: "Privacy policy",
  processing: "Data processing agreement",
} as const;
const NAMES: Record<string, string> = { ...TEXTS, contact: "Contact", licences: "Open source" };

const plain = (node: ReactNode): string =>
  typeof node === "string" ? node : Array.isArray(node) ? node.map(plain).join("") : "";
const anchor = (title: string) => title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

const COMPONENTS: Components = {
  h2: ({ children }) => <h2 id={anchor(plain(children))} className="scroll-mt-4">{children}</h2>,
  a: ({ href = "", children }) => (href.startsWith("/") ? <Link to={href}>{children}</Link> : <a href={href}>{children}</a>),
  table: ({ children }) => <div className="overflow-x-auto"><table>{children}</table></div>,
};

/** The terms and everything else that the law wants people to find easily, for everyone. */
export function Legal() {
  const settings = useServerSettings();
  const legal = settings.data?.legal;
  const { page = "" } = useParams();
  const texts = useQuery({ queryKey: ["legal"], queryFn: ownApi.legal, enabled: !!legal, staleTime: 5 * 60_000 });
  useTitle(NAMES[page] ?? "Legal");
  if (settings.isPending) return <Loading className="p-8"><LineSkeletons count={6} /></Loading>;
  const pages = legal ? Object.keys(NAMES) : ["licences"];
  if (!pages.includes(page)) return <Navigate to={`/legal/${pages[0]}`} replace />;

  return (
    <>
      <header className="flex min-h-12 flex-wrap items-center gap-x-6 border-b px-4 text-sm print:hidden">
        <Link to="/" aria-label="Slipway, home" className="flex h-12 items-center gap-2 font-semibold"><img src="/mark.svg" alt="" className="size-5" /> Slipway</Link>
        <TabNav label="Legal" base="/legal/" tabs={pages.map((id) => [id, NAMES[id]!])} />
      </header>
      <main id="main" className="animate-in p-4 text-sm duration-200 fade-in-0 lg:px-8 lg:py-6">
        {page === "licences" ? <Licences />
          : texts.isError ? <ErrorText>{texts.error.message}</ErrorText>
          : !texts.data ? <Loading><LineSkeletons count={8} /></Loading>
          : page === "contact" ? <Contact legal={texts.data} />
          : <Text title={NAMES[page]!} date={texts.data.date} text={texts.data[page as keyof typeof TEXTS]} />}
      </main>
    </>
  );
}

function Text({ title, date, text }: { title: string; date: string; text: string }) {
  const { hash } = useLocation();
  // The text arrives after the page, so the browser could not go there by itself.
  useEffect(() => {
    if (hash) document.getElementById(hash.slice(1))?.scrollIntoView();
  }, [hash, text]);
  const parts = [...text.matchAll(/^## (.+)$/gm)].map((match) => match[1]!);
  return (
    <div className="grid grid-cols-1 gap-x-12 lg:grid-cols-[16rem_minmax(0,1fr)]">
      <nav aria-label="On this page" className="max-lg:hidden print:hidden">
        <ul className="sticky top-6 grid gap-1">
          {parts.map((part) => <li key={part}><a href={`#${anchor(part)}`} className="block rounded-md px-2 py-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground">{part}</a></li>)}
        </ul>
      </nav>
      <article className="max-w-5xl leading-6">
        <div className="mb-6 flex flex-wrap items-start justify-between gap-3">
          <div>
            <h1 className="text-2xl font-semibold">{title}</h1>
            <p className="text-muted-foreground">Valid from {parseDay(date).toLocaleDateString(undefined, { dateStyle: "long" })}</p>
          </div>
          <Button variant="outline" className="print:hidden" onClick={() => window.print()}><PrinterIcon /> Print or save</Button>
        </div>
        <div className="markdown break-words"><ReactMarkdown remarkPlugins={[remarkGfm]} components={COMPONENTS}>{text}</ReactMarkdown></div>
      </article>
    </div>
  );
}

function Contact({ legal }: { legal: LegalTexts }) {
  const row = "flex items-start gap-3 rounded-lg border bg-card p-4 shadow-xs";
  const icon = "mt-0.5 size-4 shrink-0 text-muted-foreground";
  const mail = <a className="text-primary underline underline-offset-2" href={`mailto:${legal.email}`}>{legal.email}</a>;
  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">Contact</h1>
        <p className="text-muted-foreground">This is who runs Slipway at {window.location.host}.</p>
      </div>
      <ul className="grid gap-3 md:grid-cols-3">
        <li className={row}><MapPinIcon className={icon} aria-hidden="true" /><span className="min-w-0 break-words"><span className="font-medium">{legal.name}</span><br />{legal.address}</span></li>
        <li className={row}><MailIcon className={icon} aria-hidden="true" /><span className="min-w-0 break-words"><span className="font-medium">Email</span><br />{mail}</span></li>
        <li className={row}><UserRoundIcon className={icon} aria-hidden="true" /><span className="min-w-0 break-words"><span className="font-medium">Complaints and privacy</span><br />{legal.officer}</span></li>
      </ul>
      <section className="grid max-w-5xl gap-2">
        <h2 className="text-lg font-semibold">Report something illegal</h2>
        <p>Write to {mail} if you find content here that breaks the law or infringes your rights, such as your copyright. Say where it is, why it is illegal, and how we can reach you. <Link className="text-primary underline underline-offset-2" to="/legal/terms#5-reporting-content">What we need and what happens then</Link></p>
      </section>
      <section className="grid max-w-5xl gap-2">
        <h2 className="text-lg font-semibold">Report a security hole</h2>
        <p>Please write to {mail} before you tell others, and don't look at other people's data. We answer, fix it, and don't take steps against anyone who reports in good faith.</p>
      </section>
    </div>
  );
}

function Licences() {
  return (
    <div className="grid max-w-5xl gap-4">
      <h1 className="text-2xl font-semibold">Open source</h1>
      <p>Slipway is built with the work of many others, who share it under licences that ask to be named. Thank you.</p>
      <Button asChild variant="outline" className="justify-self-start"><a href="/licences.txt" target="_blank" rel="noreferrer">All parts and their licences</a></Button>
      <p className="text-muted-foreground">Jira and Trello are trademarks of Atlassian, Azure DevOps and Microsoft Entra of Microsoft, GitHub of GitHub, TestRail of its owner, npm of npm, and Claude of Anthropic. Other names belong to their owners too. They are only mentioned to say what Slipway works with. None of these companies is connected with it or recommends it.</p>
    </div>
  );
}
