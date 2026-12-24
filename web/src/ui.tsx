import {
  ArrowDownIcon, ArrowUpIcon, BookmarkIcon, BugIcon, CircleCheckIcon, CircleDashedIcon, EyeIcon, FlameIcon,
  HammerIcon, MinusIcon, MountainIcon, PuzzleIcon, SquareCheckBigIcon,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { createContext, useContext, useState } from "react";
import type { ReactNode } from "react";
import { splitPath } from "./api";
import type { ItemState, Kind, ProjectPath, User } from "./api";
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
} from "./components/ui/alert-dialog";
import { Avatar, AvatarFallback, AvatarImage } from "./components/ui/avatar";
import { Badge } from "./components/ui/badge";
import { Button } from "./components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "./components/ui/dialog";
import { Input } from "./components/ui/input";
import { cn } from "./lib/utils";

export const STATES: { id: ItemState; label: string; icon: LucideIcon; color: string }[] = [
  { id: "todo", label: "To do", icon: CircleDashedIcon, color: "text-neutral-500" },
  { id: "doing", label: "In progress", icon: HammerIcon, color: "text-sky-600" },
  { id: "review", label: "In review", icon: EyeIcon, color: "text-amber-600" },
  { id: "done", label: "Done", icon: CircleCheckIcon, color: "text-emerald-600" },
];

export const KINDS: { id: Kind; label: string; level: number; icon: LucideIcon; color: string }[] = [
  { id: "epic", label: "Epic", level: 0, icon: MountainIcon, color: "bg-violet-100 text-violet-700" },
  { id: "feature", label: "Feature", level: 1, icon: PuzzleIcon, color: "bg-sky-100 text-sky-700" },
  { id: "story", label: "Story", level: 2, icon: BookmarkIcon, color: "bg-teal-100 text-teal-700" },
  { id: "bug", label: "Bug", level: 2, icon: BugIcon, color: "bg-red-100 text-red-700" },
  { id: "task", label: "Task", level: 3, icon: SquareCheckBigIcon, color: "bg-amber-100 text-amber-800" },
];

/** In order: priority 1 comes first. */
export const PRIORITIES: { label: string; icon: LucideIcon; color: string }[] = [
  { label: "Urgent", icon: FlameIcon, color: "text-red-700" },
  { label: "High", icon: ArrowUpIcon, color: "text-amber-700" },
  { label: "Normal", icon: MinusIcon, color: "text-neutral-500" },
  { label: "Low", icon: ArrowDownIcon, color: "text-sky-700" },
];

/** "WEB-12", or a note while the server has not numbered the item yet. */
export const itemName = (path: ProjectPath, number: number) => (number < 0 ? "Saving…" : `${splitPath(path).key}-${number}`);
export const pointsLabel = (n: number) => `${n} ${n === 1 ? "pt" : "pts"}`;
export const stateLabel = (id: string) => STATES.find((s) => s.id === id)?.label ?? id;
export const kindLabel = (id: string) => KINDS.find((k) => k.id === id)?.label ?? id;
export const kindLevel = (id: Kind) => KINDS.find((k) => k.id === id)!.level;

/** Each type has its own symbol as well as colour, so it can be told apart without colour. */
export function KindIcon({ kind }: { kind: Kind }) {
  const { icon: Icon, label, color } = KINDS.find((k) => k.id === kind)!;
  return (
    <span role="img" aria-label={label} title={label} className={cn("inline-grid size-5 shrink-0 place-items-center rounded-md", color)}>
      <Icon className="size-3.5" aria-hidden="true" />
    </span>
  );
}

export function StateIcon({ state }: { state: ItemState }) {
  const { icon: Icon, color } = STATES.find((s) => s.id === state)!;
  return <Icon className={cn("size-4 shrink-0 transition-colors duration-300", color)} aria-hidden="true" />;
}

export function PriorityIcon({ priority }: { priority: number }) {
  const found = PRIORITIES[priority - 1];
  return found ? <found.icon className={cn("size-4 shrink-0", found.color)} aria-hidden="true" /> : null;
}

export function StateBadge({ state }: { state: ItemState }) {
  return (
    <Badge variant="outline" className="font-normal">
      <StateIcon state={state} />
      {stateLabel(state)}
    </Badge>
  );
}

const SIZES = { xs: "size-5", sm: "size-7", lg: "size-10", xl: "size-20 text-xl" };

/** A round photo, or initials when there is none. `null` stands for someone who has left. */
export function Person(props: { person: Pick<User, "name" | "photo"> | null; size?: keyof typeof SIZES }) {
  const { name, photo } = props.person ?? { name: "Former member", photo: null };
  const words = name.trim().split(/\s+/);
  const initials = (words[0]?.[0] ?? "?") + (words.length > 1 ? (words.at(-1)?.[0] ?? "") : "");
  return (
    <Avatar title={name} className={SIZES[props.size ?? "sm"]}>
      {photo && <AvatarImage src={photo} alt={name} />}
      <AvatarFallback className="text-[0.7em]">
        <span aria-hidden="true">{initials.toUpperCase()}</span>
        <span className="sr-only">{name}</span>
      </AvatarFallback>
    </Avatar>
  );
}

export function ProjectKey({ children }: { children: ReactNode }) {
  return <Badge variant="secondary" className="font-mono">{children}</Badge>;
}

export function Field({ label, className, children }: { label: string; className?: string; children: ReactNode }) {
  return (
    <label className={cn("grid content-start gap-1.5 text-sm", className)}>
      <span className="font-medium">{label}</span>
      {children}
    </label>
  );
}

export function ErrorText({ children }: { children: ReactNode }) {
  return <p role="alert" className="text-sm text-destructive">{children}</p>;
}

export function Empty({ children }: { children: ReactNode }) {
  return <p className="rounded-lg border border-dashed p-8 text-center text-sm text-muted-foreground">{children}</p>;
}

export function PageHead({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
      <h1 className="text-xl font-semibold">{title}</h1>
      {children}
    </div>
  );
}

const CLOSING_MS = 150;
const CloseContext = createContext(() => {});

/** Closes the dialog around this component, with its closing animation. */
export const useCloseModal = () => useContext(CloseContext);

export function Modal(props: { title: string; onClose: () => void; children: ReactNode }) {
  const [open, setOpen] = useState(true);
  function close() {
    if (!open) return;
    setOpen(false);
    setTimeout(props.onClose, CLOSING_MS);
  }
  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto p-5 sm:max-w-xl" aria-describedby={undefined}>
        <DialogHeader><DialogTitle>{props.title}</DialogTitle></DialogHeader>
        <CloseContext value={close}>{props.children}</CloseContext>
      </DialogContent>
    </Dialog>
  );
}

/** A number that gives a small pop when it changes. */
export function Count({ value, className }: { value: ReactNode; className?: string }) {
  return <span key={String(value)} className={cn("inline-block animate-in zoom-in-75 fade-in-0 duration-200", className)}>{value}</span>;
}

/** A button for something that can't be undone. It explains the effect and asks first. */
export function ConfirmButton(props: {
  label: string;
  title: string;
  description: string;
  action: string;
  /** For the biggest deletions: a word to type before the button works. */
  typeToConfirm?: string;
  busy?: boolean;
  onConfirm: () => void;
}) {
  const [typed, setTyped] = useState("");
  const ready = !props.typeToConfirm || typed.trim() === props.typeToConfirm;
  return (
    <AlertDialog onOpenChange={() => setTyped("")}>
      <AlertDialogTrigger asChild>
        <Button variant="ghost" size="sm" className="text-destructive hover:text-destructive" disabled={props.busy}>{props.label}</Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{props.title}</AlertDialogTitle>
          <AlertDialogDescription>{props.description}</AlertDialogDescription>
        </AlertDialogHeader>
        {props.typeToConfirm && (
          <Field label={`Type ${props.typeToConfirm} to confirm`}><Input value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" /></Field>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction variant="destructive" disabled={!ready} onClick={props.onConfirm}>{props.action}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
