import { keepPreviousData, useIsMutating, useQuery } from "@tanstack/react-query";
import { BellIcon, BellOffIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { ApiError, api } from "../api";
import type { Activity, Item, ItemDetail, ItemFields, Kind, ProjectPath } from "../api";
import { Attachments } from "../Attachments";
import { useActivity, useAddComment, useComments, useCreateItem, useDeleteItem, useFollow, useItems, useUpdateItem } from "../data";
import type { ProjectContext } from "../data";
import { formatMoment } from "../dates";
import { useDebounced, useGlide, useTitle } from "../hooks";
import { flatten } from "../lists";
import { CommentSkeletons, LineSkeletons, LoadMore, PanelSkeleton } from "../loading";
import { MentionBox } from "../MentionBox";
import { mentionedIn, splitMentions } from "../mentions";
import { cn } from "@/lib/utils";
import { isPending, stableKey } from "../pending";
import { SearchSelect, kindOptions, memberOptions, priorityOptions, sprintOptions, stateOptions } from "../SearchSelect";
import { ConfirmButton, ErrorText, Field, KINDS, KindIcon, PRIORITIES, Person, itemName, kindLabel, kindLevel } from "../ui";
import { OwnFields } from "../OwnFields";
import { StateBadge, canMove, stateName } from "../states";

interface PanelProps {
  number: number;
  context: ProjectContext;
  onClose: () => void;
}

const CLOSING_MS = 150;

export function ItemPanel({ number, context, onClose }: PanelProps) {
  const key = context.path;
  const name = itemName(key, number);
  const saving = useIsMutating({ mutationKey: ["change", key] }) > 0;
  const [closing, setClosing] = useState(false);
  function close() {
    if (closing) return;
    setClosing(true);
    setTimeout(onClose, CLOSING_MS);
  }
  const item = useQuery({ queryKey: ["item", key, number], queryFn: () => api.item(key, number) });
  const follow = useFollow(key, number);
  // Someone else may delete an item while it is open here.
  const gone = item.error instanceof ApiError && item.error.status === 404;
  const data = gone ? undefined : item.data;
  const panel = useRef<HTMLElement>(null);
  useTitle(item.data ? `${name} ${item.data.title}` : name);
  // Opening an item moves the keyboard into it.
  useEffect(() => panel.current?.focus({ preventScroll: true }), []);
  return (
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- only listens for Escape, and has a Close button
    <aside
      ref={panel} tabIndex={-1}
      className={cn("relative w-full shrink-0 space-y-6 overflow-y-auto border-l bg-background p-4 text-sm max-lg:fixed max-lg:inset-y-0 max-lg:right-0 max-lg:z-40 max-lg:shadow-lg sm:w-md outline-none duration-200 ease-out", closing ? "animate-out fade-out-0 slide-out-to-right-8 fill-mode-forwards" : "animate-in fade-in-0 slide-in-from-right-8")} aria-label={`Item ${name}`}
      onKeyDown={(e) => { if (e.key === "Escape" && !e.defaultPrevented) close(); }}
    >
      <header className="flex items-center gap-2">
        {data && <KindIcon kind={data.type} />}
        <span className="text-muted-foreground">{name}</span>
        {saving && <span role="status" className="animate-in text-muted-foreground delay-300 duration-200 fade-in-0 fill-mode-backwards">Saving…</span>}
        {data && (
          <Button variant="ghost" size="sm" className="ml-auto" aria-pressed={data.following} title={data.following ? "You hear about comments and moves" : "Hear about comments and moves"} onClick={() => follow.mutate(!data.following)}>
            {data.following ? <><BellIcon /> Following</> : <><BellOffIcon /> Follow</>}
          </Button>
        )}
        <Button variant="ghost" size="sm" className={cn(!data && "ml-auto")} onClick={close}>Close</Button>
      </header>
      {item.isPending && <PanelSkeleton />}
      {item.isError && <ErrorText>{item.error.message}</ErrorText>}
      {data && (
        <>
          <TextFields item={data} context={context} />
          <Details item={data} context={context} />
          <Attachments item={data} path={key} canEdit={context.canEdit} />
          <Children item={data} context={context} />
          <Comments item={data} context={context} />
          <History item={data} context={context} />
          {context.canEdit && <DeleteItem item={data} context={context} onClose={close} />}
        </>
      )}
    </aside>
  );
}

interface PartProps {
  item: ItemDetail;
  context: ProjectContext;
}

function TextFields({ item, context }: PartProps) {
  const update = useUpdateItem(context.path);
  // `base` is what the text said when editing began, to notice someone else changing it.
  const [draft, setDraft] = useState<{ title: string; description: string; base: ItemDetail } | null>(null);
  const shown = draft ?? item;
  const overtaken = draft && (draft.base.title !== item.title || draft.base.description !== item.description);
  const edit = (change: { title?: string; description?: string }) =>
    setDraft({ title: shown.title, description: shown.description, base: draft?.base ?? item, ...change });

  function onSubmit(event: FormEvent) {
    event.preventDefault();
    if (!draft) return;
    const changes: Partial<ItemFields> = {};
    if (draft.title !== item.title) changes.title = draft.title;
    if (draft.description !== item.description) changes.description = draft.description;
    // Shown as saved at once. If the server refuses, the draft comes back to be fixed.
    setDraft(null);
    update.mutate({ number: item.number, rev: item.rev, changes }, { onError: () => setDraft((typed) => typed ?? draft) });
  }

  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Title">
        <Input required maxLength={200} readOnly={!context.canEdit} value={shown.title} onChange={(e) => edit({ title: e.target.value })} />
      </Field>
      <Field label="Description">
        <Textarea rows={6} maxLength={20000} readOnly={!context.canEdit} value={shown.description} onChange={(e) => edit({ description: e.target.value })} />
      </Field>
      {overtaken && (
        <ErrorText>Someone else changed this text while you were editing. Saving replaces their version; discarding shows it.</ErrorText>
      )}
      {draft && (
        <div className="flex animate-in gap-2 duration-150 fade-in-0 slide-in-from-top-1">
          <Button type="submit" size="sm">Save changes</Button>
          <Button variant="ghost" size="sm" onClick={() => setDraft(null)}>Discard</Button>
        </div>
      )}
    </form>
  );
}

function Details({ item, context }: PartProps) {
  const { project, sprints, canEdit } = context;
  const update = useUpdateItem(context.path);
  const set = (changes: Partial<ItemFields>) => update.mutate({ number: item.number, rev: item.rev, changes });

  return (
    <>
    <fieldset className="grid min-w-0 grid-cols-2 gap-4" disabled={!canEdit}>
      <legend className="sr-only">Details</legend>
      <Field label="State">
        <SearchSelect label="State" value={item.state} onChange={(state) => set({ state })} options={stateOptions(project.states.filter((s) => canMove(project.states, item.state, s.id)))} />
      </Field>
      <Field label="Assignee">
        <SearchSelect
          label="Assignee" growing value={item.assignee_id ?? ""} onChange={(id) => set({ assignee_id: id || null })}
          options={[{ value: "", label: "Unassigned" }, ...memberOptions(project.members)]}
        />
      </Field>
      <Field label="Type">
        <SearchSelect label="Type" value={item.type} onChange={(type) => set({ type: type as Kind })} options={kindOptions()} />
      </Field>
      <Field label="Priority">
        <SearchSelect label="Priority" value={String(item.priority)} onChange={(value) => set({ priority: Number(value) })} options={priorityOptions} />
      </Field>
      <Field label="Sprint">
        <SearchSelect
          label="Sprint" growing value={item.sprint_id ?? ""} onChange={(id) => set({ sprint_id: id || null })}
          options={[{ value: "", label: "Backlog" }, ...sprintOptions(sprints)]}
        />
      </Field>
      <Field label="Points">
        <Input
          key={`points-${item.points}`} type="number" min={0} max={1000} step="any" defaultValue={item.points ?? ""}
          onBlur={(e) => {
            if (!e.target.validity.valid) return;
            const points = e.target.value === "" ? null : e.target.valueAsNumber;
            if (points !== item.points) set({ points });
          }}
        />
      </Field>
      <Field label="Parent">
        <ParentSelect item={item} projectKey={context.path} onChange={(parent) => update.mutate({ number: item.number, rev: item.rev, changes: { parent: parent?.number ?? null }, parentItem: parent })} />
      </Field>
      <Field label="Tags (comma-separated)">
        <Input
          key={`tags-${item.tags.join()}`} defaultValue={item.tags.join(", ")}
          onBlur={(e) => {
            const tags = e.target.value.split(",").map((t) => t.trim()).filter(Boolean);
            if (tags.join() !== item.tags.join()) set({ tags });
          }}
        />
      </Field>
    </fieldset>
    <OwnFields item={item} fields={project.fields} canEdit={canEdit} onChange={(fields) => set({ fields })} />
    </>
  );
}

/** Finds possible parents on the server, as a project can have thousands of items. */
function ParentSelect(props: { item: ItemDetail; projectKey: ProjectPath; onChange: (parent: ItemDetail["parent_item"]) => void }) {
  const { item, projectKey: key } = props;
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const q = useDebounced(text);
  const type = KINDS.filter((k) => k.level < kindLevel(item.type)).map((k) => k.id).join();
  const found = useQuery({
    queryKey: ["item-search", key, type, q],
    queryFn: ({ signal }) => api.items(key, { q, type }, null, signal),
    enabled: open && type !== "",
    placeholderData: keepPreviousData,
  });
  // Hides the previous results while new ones are on the way, so Enter can't pick from them.
  const waiting = found.isLoading || found.isPlaceholderData || text !== q;
  const option = (i: Pick<Item, "number" | "type" | "title">) => ({
    value: String(i.number),
    label: `${itemName(key, i.number)} ${i.title}`,
    icon: <KindIcon kind={i.type} />,
  });
  const none = { value: "", label: "None" };
  return (
    <SearchSelect
      label="Parent" value={item.parent ? String(item.parent) : ""} disabled={type === ""}
      selected={item.parent_item ? option(item.parent_item) : none}
      options={[...(q ? [] : [none]), ...(found.data?.items.map(option) ?? [])]}
      remote={{ text, onText: setText, loading: waiting, error: found.error?.message }}
      onOpenChange={setOpen}
      onChange={(value) => props.onChange(found.data?.items.find((i) => String(i.number) === value) ?? null)}
    />
  );
}

function Children(props: PartProps) {
  // Tasks are the lowest level, so nothing can sit under them.
  return KINDS.some((k) => k.level > kindLevel(props.item.type)) ? <ChildList {...props} /> : null;
}

function ChildList({ item, context }: PartProps) {
  const { canEdit, openItem } = context;
  const create = useCreateItem(context.path);
  const kinds = KINDS.filter((k) => k.level > kindLevel(item.type));
  const [chosen, setKind] = useState<Kind>("task");
  // The choice can stop being allowed when the type of this item changes.
  const kind = kinds.some((k) => k.id === chosen) ? chosen : kinds[0]!.id;
  const query = useItems(context.path, { parent: String(item.number) });
  const list = useGlide<HTMLUListElement>();

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    const field = element.elements.namedItem("title") as HTMLInputElement;
    const title = field.value;
    create.mutate(
      { type: kind, title, parent: item.number, sprint_id: item.sprint_id },
      { onError: () => { if (!field.value) field.value = title; } },
    );
    field.value = "";
  }

  return (
    <section>
      <h3 className="mb-2 font-medium">Items under this one</h3>
      {query.isPending && <LineSkeletons count={2} />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && <ul ref={list} className="divide-y rounded-lg border empty:hidden">
        {flatten(query.data).map((c) => (
          <li key={stableKey(c.number)} className={cn("flex items-center gap-2 px-3 py-2 transition-[background-color,opacity] hover:bg-muted/50", isPending(c.number) && "opacity-60")}>
            <KindIcon kind={c.type} />
            <button type="button" className="min-w-0 flex-1 text-left break-words hover:underline" disabled={isPending(c.number)} onClick={() => openItem(c.number)}>{c.title}</button>
            <StateBadge id={c.state} />
          </li>
        ))}
      </ul>}
      <LoadMore query={query} skeleton={<LineSkeletons count={2} />} />
      {canEdit && (
        <form className="mt-2 flex gap-2" onSubmit={onSubmit}>
          <SearchSelect label="Type of new item" className="shrink-0" value={kind} onChange={(value) => setKind(value as Kind)} options={kindOptions(kinds)} />
          <Input name="title" className="min-w-0 flex-1" aria-label="Title of new item" placeholder="Title" required maxLength={200} />
          <Button type="submit" variant="outline">Add</Button>
        </form>
      )}
    </section>
  );
}

function Comments({ item, context }: PartProps) {
  const key = context.path;
  const post = useAddComment(key, item.number, context.me);
  const list = useGlide<HTMLUListElement>();
  const query = useComments(key, item.number);
  const comments = query.data?.pages.flatMap((p) => p.items) ?? [];
  const members = new Map(context.project.members.map((m) => [m.id, m]));
  const [body, setBody] = useState("");
  function send() {
    if (!body.trim()) return;
    setBody("");
    post.mutate({ body, mentions: mentionedIn(body, context.project.members) }, { onError: () => setBody((typed) => typed || body) });
  }
  return (
    <section>
      <h3 className="mb-2 font-medium">Discussion</h3>
      {context.canEdit && (
        <form className="mb-4 grid gap-2" onSubmit={(e) => { e.preventDefault(); send(); }}>
          <MentionBox value={body} people={context.project.members} onChange={setBody} onSubmit={send} />
          <Button type="submit" variant="outline" className="justify-self-start" disabled={!body.trim()}>Post comment</Button>
        </form>
      )}
      {query.isPending && <CommentSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && <ul ref={list} className="space-y-4 empty:hidden">
        {comments.map((c) => (
          <li key={stableKey(c.id)} className={cn("flex gap-2.5 transition-opacity", isPending(c.id) && "opacity-60")}>
            <Person person={members.get(c.author_id) ?? { name: c.author_name, photo: null }} />
            <div className="min-w-0">
              <p><span className="font-medium">{c.author_name}</span> <span className="text-muted-foreground">{formatMoment(c.created_at)}</span></p>
              <p className="break-words whitespace-pre-wrap">
                {splitMentions(c.body, context.project.members.filter((m) => c.mentions.includes(m.id))).map((piece, i) =>
                  piece.person ? <span key={i} className="rounded-sm bg-primary/10 px-0.5 font-medium text-primary">{piece.text}</span> : piece.text,
                )}
              </p>
            </div>
          </li>
        ))}
      </ul>}
      <LoadMore query={query} skeleton={<div className="pt-4"><CommentSkeletons /></div>} />
      {query.data && comments.length === 0 && !context.canEdit && <p className="text-muted-foreground">No comments yet.</p>}
    </section>
  );
}

function describe({ field, from, to }: Activity["changes"][number]) {
  if (field === "description") return "edited the description";
  if (field === "attachment") return to ? `attached ${to}` : `removed the file ${from}`;
  const show = (value: string | null) => {
    if (value === null) return "none";
    if (field === "state") return stateName(value);
    if (field === "type") return kindLabel(value);
    if (field === "priority") return PRIORITIES[Number(value) - 1]?.label ?? value;
    return value;
  };
  return `changed ${field} from ${show(from)} to ${show(to)}`;
}

function History({ item, context }: PartProps) {
  const [open, setOpen] = useState(false);
  const query = useActivity(context.path, item.number, open);
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer font-medium">History</summary>
      <ol className="mt-3 space-y-2">
        {query.data?.pages.flatMap((p) => p.items).map((a) => (
          <li key={a.id} className="break-words">
            <span className="font-medium">{a.actor_name}</span> {a.changes.length ? a.changes.map(describe).join(", ") : "created this item"}
            <span className="text-muted-foreground"> {formatMoment(a.at)}</span>
          </li>
        ))}
      </ol>
      {query.isLoading && <LineSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      <LoadMore query={query} skeleton={<LineSkeletons />} />
    </details>
  );
}

function DeleteItem({ item, context, onClose }: PartProps & { onClose: () => void }) {
  const key = context.path;
  const remove = useDeleteItem(key);
  return (
    <ConfirmButton
      label="Delete item" title={`Delete ${itemName(key, item.number)}?`} action="Delete item"
      description="Its comments, files and history are deleted too, and this can't be undone. Items under it are kept."
      onConfirm={() => { remove.mutate(item.number); onClose(); }}
    />
  );
}
