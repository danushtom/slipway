import { NotebookPenIcon } from "lucide-react";
import { useState } from "react";
import { ReadBox } from "./ai/ReadBox";
import { useAi } from "./ai/api";
import { splitPath } from "./api";
import { Button } from "./components/ui/button";
import { useCreateItem, useProject } from "./data";
import { SuggestedItems } from "./Suggested";
import type { SuggestedItem } from "./Suggested";
import { Modal, useCloseModal } from "./ui";

interface Noted extends SuggestedItem { description: string; assignee: string }

/** Finds what is to be done in the notes of a meeting, and adds what somebody chooses. */
export function FromNotes() {
  const { path } = useProject();
  const { has } = useAi(splitPath(path).org);
  const [open, setOpen] = useState(false);
  if (!has("notes")) return null;
  return (
    <>
      <Button variant="outline" onClick={() => setOpen(true)}><NotebookPenIcon /> From notes</Button>
      {open && <Modal wide title="Items from notes" onClose={() => setOpen(false)}><Notes /></Modal>}
    </>
  );
}

function Notes() {
  const { path, project } = useProject();
  const create = useCreateItem(path);
  const close = useCloseModal();
  const [found, setFound] = useState<Noted[] | null>(null);
  const people = new Map(project.members.map((one) => [one.id, one.name]));
  /** One after the other, so that they stand in the backlog as they stand here. */
  async function add(chosen: Noted[]) {
    for (const one of chosen) {
      await create.mutateAsync({ type: one.type, title: one.title.trim().slice(0, 200), description: one.description.slice(0, 20_000), assignee_id: people.has(one.assignee) ? one.assignee : null });
    }
  }
  if (found) {
    return (
      <SuggestedItems
        items={found} onAdd={add} onClose={close} none={<p className="text-muted-foreground">There is nothing to do in these notes.</p>}
        extra={(one) => people.has(one.assignee) && <span className="font-medium text-foreground">{people.get(one.assignee)}. </span>}
      />
    );
  }
  return (
    <ReadBox<{ items: Noted[] }>
      org={splitPath(path).org} part="notes" kind="notes" about={{ project: project.key }} onRead={({ items }) => setFound(items)}
      title="What did you talk about?" hint="Paste the notes or a message, or choose a photo of the whiteboard. You choose which items to add."
      paste={{ button: "Paste the notes", label: "Notes", placeholder: "Tuesday, with Ada and Sam\n- Login still crashes on Safari, Ada looks at it\n- Invoices need a PDF export before March", action: "Find the items" }}
    />
  );
}
