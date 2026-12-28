import { DownloadIcon, FileUpIcon } from "lucide-react";
import { Suspense, lazy, useEffect, useState } from "react";
import type { ReactNode } from "react";
import { Link, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { projectAt, query } from "../api";
import type { Filters } from "../api";
import { useProject } from "../data";
import { FromNotes } from "../FromNotes";
import { TransferMenu, download } from "../exporting";
import { isPending } from "../pending";
import { SearchSelect, kindOptions, memberOptions, sprintOptions } from "../SearchSelect";

const ItemImport = lazy(() => import("../imports").then((all) => ({ default: all.ItemImport })));

const NAMES = ["q", "type", "assignee", "sprint"] as const;

/** Filters live in the address, so a filtered view can be bookmarked or shared. */
export function useFilters() {
  const [params, setParams] = useSearchParams();
  const filters: Filters = {};
  for (const name of NAMES) {
    const value = params.get(name);
    if (value) filters[name] = value;
  }
  const set = (values: Partial<Record<(typeof NAMES)[number], string>>) =>
    setParams((current) => {
      for (const [name, value] of Object.entries(values)) {
        if (value) current.set(name, value);
        else current.delete(name);
      }
      return current;
    }, { replace: true });
  return { filters, set, active: Object.keys(filters).length > 0 };
}

/** Opens an item beside the current view, keeping its filters. A link rather than a button
 *  because Firefox does not start a drag from a button; not draggable itself, so that
 *  dragging it picks up the card or row around it. */
export function ItemLink(props: { number: number; className: string; children: ReactNode }) {
  const [params] = useSearchParams();
  // Nothing to open until the server has the item.
  if (isPending(props.number)) return <span className={props.className}>{props.children}</span>;
  const search = new URLSearchParams(params);
  search.set("item", String(props.number));
  return (
    <Link to={{ search: search.toString() }} draggable={false} data-item-link={props.number} className={props.className}>
      {props.children}
    </Link>
  );
}

function ItemTransfer({ filters }: { filters: Filters }) {
  const { path, canEdit } = useProject();
  const [importing, setImporting] = useState(false);
  const some = Object.keys(filters).length > 0;
  return (
    <>
      <TransferMenu>
        {canEdit && <DropdownMenuItem onSelect={() => setImporting(true)}><FileUpIcon /> Import from a file</DropdownMenuItem>}
        <DropdownMenuItem onSelect={() => download(`${projectAt(path)}/items/export${query(filters)}`)}><DownloadIcon /> {some ? "Export these items" : "Export all items"}</DropdownMenuItem>
      </TransferMenu>
      {importing && <Suspense><ItemImport onClose={() => setImporting(false)} /></Suspense>}
    </>
  );
}

export function FilterBar() {
  const { project, sprints, canEdit, newItem } = useProject();
  const { filters, set, active } = useFilters();
  const [search, setSearch] = useState(filters.q ?? "");

  useEffect(() => {
    if (search === (filters.q ?? "")) return;
    const timer = setTimeout(() => set({ q: search }), 250);
    return () => clearTimeout(timer);
  });

  return (
    <div className="mb-4 flex flex-wrap items-center gap-2">
      <Input type="search" className="w-full sm:w-64" aria-label="Search items" placeholder="Search title or number" value={search} onChange={(e) => setSearch(e.target.value)} />
      <SearchSelect
        label="Sprint" growing className="w-36" value={filters.sprint ?? ""} onChange={(sprint) => set({ sprint })}
        options={[{ value: "", label: "All sprints" }, { value: "none", label: "Backlog only" }, ...sprintOptions(sprints)]}
      />
      <SearchSelect
        label="Type" className="w-32" value={filters.type ?? ""} onChange={(type) => set({ type })}
        options={[{ value: "", label: "All types" }, ...kindOptions()]}
      />
      <SearchSelect
        label="Assignee" growing className="w-40" value={filters.assignee ?? ""} onChange={(assignee) => set({ assignee })}
        options={[{ value: "", label: "Everyone" }, { value: "none", label: "Unassigned" }, ...memberOptions(project.members)]}
      />
      {active && (
        <Button variant="ghost" onClick={() => { setSearch(""); set({ q: "", type: "", assignee: "", sprint: "" }); }}>Clear filters</Button>
      )}
      <div className="ml-auto flex gap-2">{canEdit && <FromNotes />}<ItemTransfer filters={filters} /></div>
      {canEdit && (
        <Button
          onClick={() => newItem({ sprint_id: filters.sprint && filters.sprint !== "none" ? filters.sprint : null })}
        >
          New item
        </Button>
      )}
    </div>
  );
}
