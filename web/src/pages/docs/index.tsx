import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDownIcon, ArrowUpIcon, BookOpenIcon, ChevronRightIcon, DownloadIcon, EllipsisIcon, FileTextIcon, FileUpIcon, HistoryIcon, PencilIcon, PlusIcon } from "lucide-react";
import { Suspense, lazy, useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { Link, NavLink, useNavigate, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { ApiError, projectAt, splitPath } from "../../api";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { above, docs, treeOf } from "../../docs";
import type { Leaf, Twig, WikiPage } from "../../docs";
import { TransferMenu, download } from "../../exporting";
import { useDebounced, useLeaveWarning, useTitle } from "../../hooks";
import { LineSkeletons, PanelSkeleton } from "../../loading";
import { WriteButton } from "../../ai/Write";
import { Markdown } from "../../Markdown";
import { MentionBox } from "../../MentionBox";
import { mentionedIn } from "../../mentions";
import { changeNow } from "../../pending";
import { SearchSelect } from "../../SearchSelect";
import { ConfirmButton, Empty, ErrorText, Field, Modal, useCloseModal } from "../../ui";

const PageImport = lazy(() => import("../../imports").then((all) => ({ default: all.PageImport })));

const useBase = () => `/o/${useProject().path.replace("/", "/p/")}/docs`;

function useMovePage() {
  const { path } = useProject();
  const client = useQueryClient();
  const queryKey = ["pages", path];
  return useMutation({
    mutationFn: ({ id, parent, before }: { id: string; parent: string | null; before?: string }) => docs.update(path, id, { parent, before }),
    onMutate: ({ id, parent, before }) => changeNow<Leaf[]>(client, queryKey, (all) => {
      const page = all.find((p) => p.id === id);
      if (!page) return all;
      const others = all.filter((p) => p.id !== id);
      const index = before ? others.findIndex((p) => p.id === before) : others.length;
      return others.toSpliced(index, 0, { ...page, parent });
    }),
    onError: (error, _move, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });
}

export function Docs() {
  const { path, project, canEdit } = useProject();
  const base = useBase();
  const { page: id } = useParams();
  const [params, setParams] = useSearchParams();
  const [search, setSearch] = useState("");
  const [creating, setCreating] = useState<{ parent: string | null } | null>(null);
  const [importing, setImporting] = useState(false);
  const q = useDebounced(search.trim());
  const pages = useQuery({ queryKey: ["pages", path], queryFn: () => docs.list(path) });
  const found = useQuery({ queryKey: ["pages", path, "search", q], queryFn: () => docs.search(path, q), enabled: q !== "" });
  const open = id ?? pages.data?.[0]?.id;
  useTitle("Docs", project.name);
  if (pages.isPending) return <PanelSkeleton />;
  if (!pages.data) return <ErrorText>{pages.error.message}</ErrorText>;
  const dialog = importing
    ? <Suspense><PageImport pages={pages.data} onClose={() => setImporting(false)} /></Suspense>
    : creating && <Modal title="New page" onClose={() => setCreating(null)}><NewPageForm pages={pages.data} parent={creating.parent} /></Modal>;
  if (pages.data.length === 0) {
    return (
      <div className="text-sm">
        <Empty>
          <span className="grid justify-items-center gap-3">
            <BookOpenIcon className="size-8 text-muted-foreground/60" />
            Write down how things work, where the whole project can find it.
            {canEdit && <span className="flex flex-wrap justify-center gap-2"><Button onClick={() => setCreating({ parent: null })}>Write the first page</Button><Button variant="outline" onClick={() => setImporting(true)}><FileUpIcon /> Import Markdown files</Button></span>}
          </span>
        </Empty>
        {dialog}
      </div>
    );
  }
  const trail = open ? above(pages.data, open) : [];
  return (
    <div className="grid items-start gap-6 text-sm lg:grid-cols-[17rem_minmax(0,1fr)]">
      <nav aria-label="Pages" className="space-y-3 lg:sticky lg:top-0">
        <div className="flex gap-2">
          <Input type="search" aria-label="Search pages" placeholder="Search pages" value={search} onChange={(e) => setSearch(e.target.value)} />
          <TransferMenu>
            {canEdit && <DropdownMenuItem onSelect={() => setImporting(true)}><FileUpIcon /> Import Markdown files</DropdownMenuItem>}
            <DropdownMenuItem onSelect={() => download(`${projectAt(path)}/pages/export`)}><DownloadIcon /> Export as Markdown</DropdownMenuItem>
          </TransferMenu>
          {canEdit && <Button size="icon" aria-label="New page" onClick={() => setCreating({ parent: null })}><PlusIcon /></Button>}
        </div>
        {q ? (
          found.isPending ? <LineSkeletons /> : found.data?.length ? (
            <ul className="space-y-1">
              {found.data.map((hit) => (
                <li key={hit.id}><Link to={`${base}/${hit.id}`} onClick={() => setSearch("")} className="grid gap-0.5 rounded-lg px-2.5 py-1.5 transition-colors hover:bg-muted"><span className="font-medium">{hit.title}</span><span className="line-clamp-2 text-xs text-muted-foreground">{hit.part}</span></Link></li>
              ))}
            </ul>
          ) : <p className="px-2.5 text-muted-foreground">No page says “{q}”.</p>
        ) : <Branch twigs={treeOf(pages.data)} trail={trail.map((p) => p.id)} open={open} onAdd={(parent) => setCreating({ parent })} />}
      </nav>
      {open && <OnePage key={open} id={open} trail={trail} pages={pages.data} editing={params.has("edit")} onEdit={(on) => setParams(on ? { edit: "1" } : {}, { replace: true })} />}
      {dialog}
    </div>
  );
}

function Branch({ twigs, trail, open, onAdd }: { twigs: Twig[]; trail: string[]; open?: string; onAdd: (parent: string) => void }) {
  return <ul className="space-y-0.5">{twigs.map((twig, i) => <Item key={twig.id} twig={twig} previous={twigs[i - 1]} next={twigs[i + 1]} last={twigs[i + 2]} trail={trail} open={open} onAdd={onAdd} />)}</ul>;
}

function Item({ twig, previous, next, last, trail, open, onAdd }: { twig: Twig; previous?: Twig; next?: Twig; last?: Twig; trail: string[]; open?: string; onAdd: (parent: string) => void }) {
  const { canEdit } = useProject();
  const base = useBase();
  const move = useMovePage();
  const [chosen, setChosen] = useState<boolean | null>(null);
  const unfolded = chosen ?? (trail.includes(twig.id) || twig.id === open);
  const { id, parent } = twig;
  return (
    <li>
      <div className={cn("group/page flex items-center rounded-lg pr-1 transition-colors hover:bg-muted", id === open && "bg-primary/10 hover:bg-primary/15")}>
        {twig.children.length > 0
          ? <Button variant="ghost" size="icon-xs" aria-expanded={unfolded} aria-label={`Pages under ${twig.title}`} onClick={() => setChosen(!unfolded)}><ChevronRightIcon className={cn("transition-transform", unfolded && "rotate-90")} /></Button>
          : <span className="grid size-6 shrink-0 place-items-center"><FileTextIcon className="size-3.5 text-muted-foreground/60" aria-hidden="true" /></span>}
        <NavLink to={`${base}/${id}`} className={cn("min-w-0 flex-1 truncate py-1.5", id === open && "font-medium text-primary")}>{twig.title}</NavLink>
        {canEdit && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild><Button variant="ghost" size="icon-xs" aria-label={`Actions for ${twig.title}`} className="opacity-0 group-hover/page:opacity-100 focus-visible:opacity-100 aria-expanded:opacity-100 pointer-coarse:opacity-100"><EllipsisIcon /></Button></DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="w-48">
              <DropdownMenuItem onSelect={() => onAdd(id)}><PlusIcon /> Page under this</DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem disabled={!previous} onSelect={() => move.mutate({ id, parent, before: previous!.id })}><ArrowUpIcon /> Move up</DropdownMenuItem>
              <DropdownMenuItem disabled={!next} onSelect={() => move.mutate({ id, parent, before: last?.id })}><ArrowDownIcon /> Move down</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>
      {unfolded && twig.children.length > 0 && <div className="ml-3 animate-in border-l pl-1 duration-150 fade-in-0 slide-in-from-top-1"><Branch twigs={twig.children} trail={trail} open={open} onAdd={onAdd} /></div>}
    </li>
  );
}

function NewPageForm({ pages, parent }: { pages: Leaf[]; parent: string | null }) {
  const { path } = useProject();
  const base = useBase();
  const client = useQueryClient();
  const navigate = useNavigate();
  const close = useCloseModal();
  const [under, setUnder] = useState(parent ?? "");
  const create = useMutation({
    mutationFn: (title: string) => docs.create(path, { title, body: "", parent: under || null }),
    onSuccess: (page) => {
      client.setQueryData(["page", path, page.id], page);
      client.setQueryData<Leaf[]>(["pages", path], (all) => all && [...all, page]);
      client.invalidateQueries({ queryKey: ["pages", path] });
      close();
      navigate(`${base}/${page.id}?edit=1`);
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    create.mutate(String(new FormData(event.currentTarget).get("title")));
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Title"><Input name="title" required maxLength={200} autoComplete="off" /></Field>
      {pages.length > 0 && <Field label="Under"><SearchSelect label="Under" growing value={under} onChange={setUnder} options={[{ value: "", label: "Top level" }, ...pages.map((p) => ({ value: p.id, label: p.title }))]} /></Field>}
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={create.isPending}>Create page</Button>
    </form>
  );
}

function OnePage({ id, trail, pages, editing, onEdit }: { id: string; trail: Leaf[]; pages: Leaf[]; editing: boolean; onEdit: (on: boolean) => void }) {
  const { path, project, canEdit } = useProject();
  const base = useBase();
  const client = useQueryClient();
  const navigate = useNavigate();
  const move = useMovePage();
  const queryKey = ["page", path, id];
  const [history, setHistory] = useState(false);
  const query = useQuery({ queryKey, queryFn: () => docs.page(path, id) });
  const remove = useMutation({
    mutationFn: () => docs.remove(path, id),
    onSuccess: () => {
      navigate(trail.length ? `${base}/${trail.at(-1)!.id}` : base, { replace: true });
      client.invalidateQueries({ queryKey: ["pages", path] });
      toast.success("Page deleted");
    },
    onError: (error) => toast.error(error.message),
  });
  useTitle(query.data?.title ?? "Page", "Docs", project.name);
  if (query.isPending) return <PanelSkeleton />;
  if (!query.data) return query.error instanceof ApiError && query.error.status === 404 ? <Empty>This page was deleted.</Empty> : <ErrorText>{query.error.message}</ErrorText>;
  const page = query.data;
  if (editing && canEdit) return <Editor page={page} onDone={() => onEdit(false)} />;
  // Not under itself, nor under anything below it.
  const places = pages.filter((p) => p.id !== id && !above(pages, p.id).some((a) => a.id === id));
  return (
    <article className="min-w-0">
      {trail.length > 0 && <nav aria-label="Above this page" className="mb-1 flex flex-wrap gap-1.5 text-muted-foreground">{trail.map((p) => <span key={p.id}><Link to={`${base}/${p.id}`} className="hover:text-foreground hover:underline">{p.title}</Link> /</span>)}</nav>}
      <header className="mb-5 flex flex-wrap items-start gap-3 border-b pb-3">
        <div className="min-w-60 flex-1">
          <h1 className="text-2xl font-semibold break-words">{page.title}</h1>
          <p className="text-xs text-muted-foreground">Changed <time dateTime={page.updated_at} title={formatMoment(page.updated_at)}>{formatAgo(page.updated_at)}</time> by {page.updated_by_name}</p>
        </div>
        <div className="flex flex-wrap items-center gap-1">
          <Button variant="ghost" size="sm" aria-pressed={history} onClick={() => setHistory(!history)}><HistoryIcon /> History</Button>
          {canEdit && (
            <>
              <SearchSelect label="Move under" size="sm" growing value={page.parent ?? ""} onChange={(parent) => move.mutate({ id, parent: parent || null }, { onSuccess: (moved) => client.setQueryData(queryKey, moved) })} options={[{ value: "", label: "Top level" }, ...places.map((p) => ({ value: p.id, label: p.title }))]} />
              <ConfirmButton label="Delete" title={`Delete ${page.title}?`} action="Delete page" description="Its earlier versions are deleted too, and this can't be undone. Pages under it move up." onConfirm={() => remove.mutate()} />
              <Button size="sm" onClick={() => onEdit(true)}><PencilIcon /> Edit</Button>
            </>
          )}
        </div>
      </header>
      {history ? <History page={page} onClose={() => setHistory(false)} /> : page.body
        ? <Markdown path={path} people={project.members} resolve={(to) => to} className="max-w-4xl">{page.body}</Markdown>
        : <Empty>This page is empty.{canEdit && <> <button type="button" className="text-primary underline" onClick={() => onEdit(true)}>Write something</button></>}</Empty>}
    </article>
  );
}

function Split({ children }: { children: ReactNode }) {
  return <div className="grid gap-4 xl:grid-cols-2">{children}</div>;
}

function Editor({ page, onDone }: { page: WikiPage; onDone: () => void }) {
  const { path, project } = useProject();
  const client = useQueryClient();
  // The version the change is made to stays the same, however often others save meanwhile.
  const [base] = useState(page);
  const [title, setTitle] = useState(page.title);
  const [body, setBody] = useState(page.body);
  const changed = title !== base.title || body !== base.body;
  useLeaveWarning(changed);
  const save = useMutation({
    mutationFn: () => docs.update(path, page.id, { rev: base.rev, title, body, mentions: mentionedIn(body, project.members) }),
    onSuccess: (saved) => {
      client.setQueryData(["page", path, page.id], saved);
      for (const name of ["pages", "page"]) client.invalidateQueries({ queryKey: [name, path] });
      onDone();
    },
  });
  const overtaken = page.rev !== base.rev;
  const send = () => (changed ? save.mutate() : onDone());
  return (
    <form className="min-w-0 animate-in space-y-4 duration-150 fade-in-0" onSubmit={(e) => { e.preventDefault(); send(); }}>
      <div className="flex flex-wrap gap-2">
        <Input aria-label="Title" required maxLength={200} value={title} onChange={(e) => setTitle(e.target.value)} className="min-w-60 flex-1 font-medium" />
        <WriteButton org={splitPath(path).org} part="docs" kind="page" about={() => ({ project: project.key, title })} current={body} onUse={setBody} hint="What should the page explain, and to whom?" className="self-center" />
        <Button type="submit" pending={save.isPending}>Save page</Button>
        <Button variant="ghost" onClick={onDone}>{changed ? "Discard" : "Close"}</Button>
      </div>
      {overtaken && <ErrorText>{page.updated_by_name} saved this page while you were editing. Copy what you wrote, discard, and add it to the new version.</ErrorText>}
      {save.isError && !overtaken && <ErrorText>{save.error.message}</ErrorText>}
      <Split>
        <MentionBox aria-label="Text" rows={24} maxLength={200000} className="min-h-[60dvh] font-mono text-xs leading-5" placeholder={`Markdown works here: # Heading, **bold**, - list, [link](address). ${project.key}-12 links a work item, @ mentions someone.`} value={body} people={project.members} onChange={setBody} onSubmit={send} />
        <section aria-label="Preview" className="min-h-40 rounded-lg border p-4">{body.trim() ? <Markdown path={path} people={project.members}>{body}</Markdown> : <p className="text-muted-foreground">What you write appears here.</p>}</section>
      </Split>
    </form>
  );
}

function History({ page, onClose }: { page: WikiPage; onClose: () => void }) {
  const { path, project, canEdit } = useProject();
  const client = useQueryClient();
  const [rev, setRev] = useState(page.rev);
  const versions = useQuery({ queryKey: ["page", path, page.id, "versions", page.rev], queryFn: () => docs.versions(path, page.id) });
  const one = useQuery({ queryKey: ["page", path, page.id, "version", rev], queryFn: () => docs.version(path, page.id, rev), staleTime: Infinity });
  const restore = useMutation({
    mutationFn: () => docs.update(path, page.id, { rev: page.rev, title: one.data!.title, body: one.data!.body }),
    onSuccess: (saved) => {
      client.setQueryData(["page", path, page.id], saved);
      client.invalidateQueries({ queryKey: ["pages", path] });
      toast.success(`Version ${rev} is back`);
      onClose();
    },
    onError: (error) => toast.error(error.message),
  });
  return (
    <div className="grid items-start gap-5 md:grid-cols-[15rem_minmax(0,1fr)]">
      {versions.isPending ? <LineSkeletons /> : (
        <ol className="max-h-[70dvh] space-y-0.5 overflow-y-auto">
          {versions.data?.map((v) => (
            <li key={v.rev}>
              <button type="button" aria-current={v.rev === rev} onClick={() => setRev(v.rev)} className={cn("grid w-full rounded-lg px-2.5 py-1.5 text-left transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50", v.rev === rev && "bg-primary/10")}>
                <span className="font-medium">{v.rev === page.rev ? "Now" : `Version ${v.rev}`}</span>
                <span className="text-xs text-muted-foreground">{v.by_name}, {formatAgo(v.at)}</span>
              </button>
            </li>
          ))}
        </ol>
      )}
      <div className="min-w-0 space-y-4">
        {canEdit && rev !== page.rev && one.data && <Button variant="outline" pending={restore.isPending} onClick={() => restore.mutate()}>Bring this version back</Button>}
        {one.isPending ? <LineSkeletons count={6} /> : one.data ? <><h2 className="text-lg font-semibold">{one.data.title}</h2><Markdown path={path} people={project.members} className="max-w-4xl">{one.data.body ?? ""}</Markdown></> : <ErrorText>{one.error?.message}</ErrorText>}
      </div>
    </div>
  );
}
