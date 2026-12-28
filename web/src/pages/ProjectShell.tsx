import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { SparklesIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link, Outlet, useLocation, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { AssistantButton, AssistantPanel } from "../ai/Panel";
import { useAi } from "../ai/api";
import { WriteButton, useDraft } from "../ai/Write";
import { api, splitPath, uploadFile } from "../api";
import type { ItemFields, Kind, Project, ProjectPath, Sprint, User } from "../api";
import { ProjectProvider, useCreateItem } from "../data";
import type { NewItemFields, ProjectContext } from "../data";
import { sortSprints } from "../dates";
import { AttachButton, WaitingFiles, useWaitingFiles } from "../files";
import { useDebounced, useToday } from "../hooks";
import { ProjectSkeleton } from "../loading";
import { MentionBox } from "../MentionBox";
import { mentionedIn } from "../mentions";
import { SearchSelect, kindOptions, memberOptions, priorityOptions, sprintOptions } from "../SearchSelect";
import { SideNav, sectionsFor } from "../SideNav";
import { TabNav } from "../TabNav";
import { ErrorText, Field, KindIcon, Modal, ProjectKey, itemName, useCloseModal } from "../ui";
import { ItemPanel } from "./ItemPanel";
import { useRememberOrg } from "./OrgShell";
import { TopBar } from "./TopBar";

let drafts = 0;

interface NewItemProps {
  path: ProjectPath;
  project: Project;
  sprints: Sprint[];
  defaults: Partial<ItemFields>;
  onSubmit: (item: NewItemFields, files: File[]) => void;
}

function NewItemForm(props: NewItemProps) {
  const close = useCloseModal();
  const [kind, setKind] = useState<Kind>(props.defaults.type ?? "story");
  const [assignee, setAssignee] = useState(props.defaults.assignee_id ?? "");
  const [sprint, setSprint] = useState(props.defaults.sprint_id ?? "");
  const [title, setTitle] = useState(props.defaults.title ?? "");
  const [description, setDescription] = useState(props.defaults.description ?? "");
  const [priority, setPriority] = useState(String(props.defaults.priority ?? 3));
  const [points, setPoints] = useState(String(props.defaults.points ?? ""));
  const [tags, setTags] = useState((props.defaults.tags ?? []).join(", "));
  const { files, setFiles, add, dropping, target } = useWaitingFiles();
  function fill(found: SuggestedFields) {
    setKind(found.type);
    setPriority(String(found.priority));
    if (found.points > 0) setPoints(String(found.points));
    if (props.project.members.some((one) => one.id === found.assignee)) setAssignee(found.assignee);
    if (found.tags.length > 0) setTags(found.tags.join(", "));
  }
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    props.onSubmit({
      ...props.defaults,
      type: kind,
      title,
      description,
      mentions: mentionedIn(description, props.project.members),
      assignee_id: assignee || null,
      sprint_id: sprint || null,
      priority: Number(priority),
      points: points === "" ? null : Number(points),
      tags: tags.split(",").map((tag) => tag.trim()).filter(Boolean),
    }, files);
    close();
  }
  return (
      <form onSubmit={onSubmit} className={cn("grid gap-4 rounded-lg transition-shadow duration-150", dropping && "ring-2 ring-primary ring-offset-8")} {...target}>
        <Field label="Title"><Input value={title} onChange={(e) => setTitle(e.target.value)} required maxLength={200} /></Field>
        <SimilarItems path={props.path} title={title} />
        <div className="grid gap-4 sm:grid-cols-3">
          <Field label="Type">
            <SearchSelect label="Type" value={kind} onChange={(value) => setKind(value as Kind)} options={kindOptions()} />
          </Field>
          <Field label="Assignee">
            <SearchSelect
              label="Assignee" growing value={assignee} onChange={setAssignee}
              options={[{ value: "", label: "Unassigned" }, ...memberOptions(props.project.members)]}
            />
          </Field>
          <Field label="Sprint">
            <SearchSelect
              label="Sprint" growing value={sprint} onChange={setSprint}
              options={[{ value: "", label: "Backlog" }, ...sprintOptions(props.sprints)]}
            />
          </Field>
          <Field label="Priority"><SearchSelect label="Priority" value={priority} onChange={setPriority} options={priorityOptions} /></Field>
          <Field label="Points"><Input type="number" min={0} max={1000} step="any" value={points} onChange={(e) => setPoints(e.target.value)} /></Field>
          <Field label="Tags"><Input value={tags} onChange={(e) => setTags(e.target.value)} placeholder="login, mobile" /></Field>
        </div>
        <SuggestFields org={splitPath(props.path).org} about={{ project: props.project.key, title, text: description }} onFill={fill} />
        <div className="grid gap-1.5">
          <div className="flex min-h-7 items-center justify-between gap-2"><label htmlFor="new-description" className="font-medium">Description (optional)</label><WriteButton org={splitPath(props.path).org} part="items" kind="item" about={() => ({ project: props.project.key, type: kind, title, text: description })} current={description} onUse={setDescription} hint="What do you know already? Such as: happens on phones, since the last release" /></div>
          <MentionBox id="new-description" rows={5} maxLength={20000} placeholder="Type @ to mention someone." value={description} people={props.project.members} onChange={setDescription} />
        </div>
        <WaitingFiles files={files} onRemove={(file) => setFiles((all) => all.filter((f) => f !== file))} />
        <div className="flex items-center justify-between gap-2">
          <AttachButton onFiles={add} />
          <Button type="submit">Create item</Button>
        </div>
      </form>
  );
}

/** Items with a title much like this one, so that nobody reports the same thing twice. */
function SimilarItems({ path, title }: { path: ProjectPath; title: string }) {
  const settled = useDebounced(title.trim(), 350);
  const { org, key } = splitPath(path);
  const found = useQuery({ queryKey: ["similar", path, settled], queryFn: () => api.similar(path, settled), enabled: settled.length >= 4, placeholderData: (old) => old }).data;
  if (!found?.length || settled.length < 4) return null;
  return (
    <section aria-label="Items like it" className="-mt-1 animate-in rounded-lg border border-amber-300 bg-amber-50 px-3 py-2.5 text-amber-950 duration-200 fade-in-0 slide-in-from-top-1">
      <h3 className="mb-1 font-medium">Is it one of these?</h3>
      <ul className="grid gap-1">
        {found.map((one) => (
          <li key={one.number} className="flex min-w-0 items-center gap-2">
            <KindIcon kind={one.type} />
            <a href={`/o/${org}/p/${key}/backlog?item=${one.number}`} target="_blank" rel="noreferrer" className="min-w-0 flex-1 truncate underline-offset-4 hover:underline">{one.title}</a>
            <span className="shrink-0 text-xs">{one.category === "done" ? "Done" : "Open"}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

interface SuggestedFields { type: Kind; priority: number; points: number; assignee: string; tags: string[]; why: string }

/** Fills in the fields below the title, from what it says and how items like it went. */
function SuggestFields({ org, about, onFill }: { org: string; about: { project: string; title: string; text: string }; onFill: (fields: SuggestedFields) => void }) {
  const { has } = useAi(org);
  const { busy, wrong, draft } = useDraft(org);
  const [why, setWhy] = useState("");
  if (!has("fields")) return null;
  async function suggest() {
    const found = await draft<SuggestedFields>("fields", about);
    if (!found) return;
    onFill(found);
    setWhy(found.why);
  }
  return (
    <div className="-mt-2 flex flex-wrap items-center gap-x-3 gap-y-1">
      <Button type="button" variant="ghost" size="sm" className="-ml-2 text-primary hover:text-primary" pending={busy} disabled={!about.title.trim()} onClick={() => void suggest()}><SparklesIcon /> Suggest these fields</Button>
      {why && !busy && <span role="status" className="min-w-0 flex-1 animate-in text-xs text-muted-foreground duration-200 fade-in-0">{why}</span>}
      {wrong && <ErrorText>{wrong}</ErrorText>}
    </div>
  );
}

export function ProjectShell({ me }: { me: User }) {
  const route = useParams();
  const org = (route.org ?? "").toLowerCase();
  const key = (route.key ?? "").toUpperCase();
  const path: ProjectPath = `${org}/${key}`;
  const [params, setParams] = useSearchParams();
  const today = useToday();
  // The pages below this one, such as those of a repository, change without a new entrance.
  const section = useLocation().pathname.split("/").slice(0, 6).join("/");
  const [draft, setDraft] = useState<{ id: number; values: Partial<ItemFields> } | null>(null);
  const create = useCreateItem(path);
  const client = useQueryClient();
  const sendFiles = useMutation({
    mutationFn: async ({ number, files }: { number: number; files: File[] }) => {
      for (const file of files) {
        await uploadFile(path, number, file).catch((error: Error) => toast.error(`${file.name} was not attached: ${error.message}`));
      }
    },
    onSettled: (_none, _error, { number, files }) => {
      if (files.length === 0) return;
      client.invalidateQueries({ queryKey: ["attachments", path, number] });
      client.invalidateQueries({ queryKey: ["items", path] });
    },
  });
  const project = useQuery({ queryKey: ["project", path], queryFn: () => api.project(path) });
  const sprints = useQuery({ queryKey: ["sprints", path], queryFn: () => api.sprints(path) });
  useRememberOrg(project.data && org);

  const error = project.error ?? sprints.error;
  if (error || !project.data || !sprints.data) {
    return (
      <>
        <TopBar me={me} org={org} />
        {error
          ? <p className="p-12 text-center text-sm">{error.message} <Link to="/" className="text-primary underline">Go to your projects</Link></p>
          : <ProjectSkeleton />}
      </>
    );
  }

  const open = Number(params.get("item"));
  const setItem = (number: number | null) =>
    setParams((current) => {
      if (number === null) current.delete("item");
      else current.set("item", String(number));
      return current;
    });
  /** Puts the keyboard back where the item was opened from. */
  function closeItem() {
    const link = document.querySelector<HTMLElement>(`[data-item-link="${open}"]`);
    setItem(null);
    link?.focus();
  }
  const newItem = (values: Partial<ItemFields> = {}) => setDraft({ id: ++drafts, values });
  /** The form closes at once. If the server refuses the item, it comes back as it was. */
  function createItem(values: NewItemFields, files: File[]) {
    create.mutate(values, {
      onSuccess: (item) => {
        sendFiles.mutate({ number: item.number, files });
        toast.success(`${itemName(path, item.number)} created`, { action: { label: "Open", onClick: () => setItem(item.number) } });
      },
      onError: () => newItem(values),
    });
  }
  const isAdmin = project.data.role === "admin";
  const context: ProjectContext = {
    me,
    project: project.data,
    path,
    sprints: sortSprints(sprints.data, today),
    canEdit: project.data.role !== "viewer",
    openItem: setItem,
    newItem,
  };

  return (
    <ProjectProvider value={context}>
    {/* Clipped, or the window gets scrollbars for a moment while a page slides in. */}
    <div className="flex h-dvh flex-col overflow-hidden">
      <TopBar me={me} org={org} tools={<AssistantButton org={org} />}>
        <span className="flex min-w-0 items-center gap-2"><ProjectKey>{key}</ProjectKey><span className="truncate max-sm:sr-only">{project.data.name}</span></span>
        {/* On a narrow screen there is no room for the menu at the side. */}
        <div className="contents lg:hidden"><TabNav label="Project" tabs={sectionsFor(isAdmin).flat().map(({ path: to, label }) => [to, label])} /></div>
      </TopBar>
      <div className="flex min-h-0 flex-1">
        <SideNav isAdmin={isAdmin} />
        <main key={section} id="main" tabIndex={-1} className="relative flex animate-in duration-200 fade-in-0 slide-in-from-bottom-1 min-w-0 flex-1 flex-col overflow-auto p-4 outline-none"><Outlet /></main>
        {Number.isInteger(open) && open > 0 && (
          <ItemPanel key={`${path}-${open}`} number={open} context={context} onClose={closeItem} />
        )}
        <AssistantPanel org={org} />
      </div>
      {draft && (
        <Modal key={draft.id} title="New item" onClose={() => setDraft((current) => (current === draft ? null : current))}>
          <NewItemForm path={path} project={project.data} sprints={context.sprints} defaults={draft.values} onSubmit={createItem} />
        </Modal>
      )}
    </div>
    </ProjectProvider>
  );
}
