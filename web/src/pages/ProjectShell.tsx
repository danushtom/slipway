import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link, Outlet, useLocation, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { api } from "../api";
import type { ItemFields, Kind, Project, ProjectPath, Sprint, User } from "../api";
import { ProjectProvider, useCreateItem } from "../data";
import type { NewItemFields, ProjectContext } from "../data";
import { sortSprints } from "../dates";
import { useToday } from "../hooks";
import { ProjectSkeleton } from "../loading";
import { SearchSelect, kindOptions, memberOptions, sprintOptions } from "../SearchSelect";
import { TabNav } from "../TabNav";
import { Field, Modal, ProjectKey, itemName, useCloseModal } from "../ui";
import { ItemPanel } from "./ItemPanel";
import { useRememberOrg } from "./OrgShell";
import { TopBar } from "./TopBar";

const TABS: [string, string][] = [["board", "Board"], ["backlog", "Backlog"], ["sprints", "Sprints"], ["queries", "Queries"], ["dashboard", "Dashboard"], ["people", "People"]];

let drafts = 0;

interface NewItemProps {
  project: Project;
  sprints: Sprint[];
  defaults: Partial<ItemFields>;
  onSubmit: (item: NewItemFields) => void;
}

function NewItemForm(props: NewItemProps) {
  const close = useCloseModal();
  const [kind, setKind] = useState<Kind>(props.defaults.type ?? "story");
  const [assignee, setAssignee] = useState(props.defaults.assignee_id ?? "");
  const [sprint, setSprint] = useState(props.defaults.sprint_id ?? "");
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const read = (name: string) => String(form.get(name) ?? "");
    props.onSubmit({
      ...props.defaults,
      type: kind,
      title: read("title"),
      description: read("description"),
      assignee_id: assignee || null,
      sprint_id: sprint || null,
    });
    close();
  }
  return (
      <form onSubmit={onSubmit} className="grid gap-4">
        <Field label="Title"><Input name="title" defaultValue={props.defaults.title} required maxLength={200} /></Field>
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
        </div>
        <Field label="Description (optional)"><Textarea name="description" defaultValue={props.defaults.description} rows={5} maxLength={20000} /></Field>
        <Button type="submit" className="justify-self-end">Create item</Button>
      </form>
  );
}

export function ProjectShell({ me }: { me: User }) {
  const route = useParams();
  const org = (route.org ?? "").toLowerCase();
  const key = (route.key ?? "").toUpperCase();
  const path: ProjectPath = `${org}/${key}`;
  const [params, setParams] = useSearchParams();
  const today = useToday();
  const { pathname } = useLocation();
  const [draft, setDraft] = useState<{ id: number; values: Partial<ItemFields> } | null>(null);
  const create = useCreateItem(path);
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
  function createItem(values: NewItemFields) {
    create.mutate(values, {
      onSuccess: (item) =>
        toast.success(`${itemName(path, item.number)} created`, { action: { label: "Open", onClick: () => setItem(item.number) } }),
      onError: () => newItem(values),
    });
  }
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
    <div className="flex h-dvh flex-col">
      <TopBar me={me} org={org}>
        <span className="flex min-w-0 items-center gap-2"><ProjectKey>{key}</ProjectKey><span className="truncate max-sm:sr-only">{project.data.name}</span></span>
        <TabNav label="Project" tabs={project.data.role === "admin" ? [...TABS, ["settings", "Settings"]] : TABS} />
      </TopBar>
      <div className="flex min-h-0 flex-1">
        <main key={pathname} id="main" tabIndex={-1} className="relative flex animate-in duration-200 fade-in-0 slide-in-from-bottom-1 min-w-0 flex-1 flex-col overflow-auto p-4 outline-none"><Outlet /></main>
        {Number.isInteger(open) && open > 0 && (
          <ItemPanel key={`${path}-${open}`} number={open} context={context} onClose={closeItem} />
        )}
      </div>
      {draft && (
        <Modal key={draft.id} title="New item" onClose={() => setDraft((current) => (current === draft ? null : current))}>
          <NewItemForm project={project.data} sprints={context.sprints} defaults={draft.values} onSubmit={createItem} />
        </Modal>
      )}
    </div>
    </ProjectProvider>
  );
}
