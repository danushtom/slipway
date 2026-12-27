import {
  ArrowDownIcon, ArrowUpIcon, BookmarkIcon, BugIcon, FlameIcon, MinusIcon, MountainIcon, PuzzleIcon, SquareCheckBigIcon,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { createContext, useContext, useState } from "react";
import type { ReactNode } from "react";
import { splitPath } from "./api";
import type { Kind, ProjectPath, User } from "./api";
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

export function PriorityIcon({ priority }: { priority: number }) {
  const found = PRIORITIES[priority - 1];
  return found ? <found.icon className={cn("size-4 shrink-0", found.color)} aria-hidden="true" /> : null;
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
      <AvatarFallback className="text-[0.7em] text-neutral-600">
        {/* As a decoration, so that voice control goes by the name. */}
        <span aria-hidden="true" data-initials={initials.toUpperCase()} className="before:content-[attr(data-initials)]" />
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

/** A box of a page, with what it is about at the top. */
export function Panel({ title, aside, className, children }: { title?: string; aside?: ReactNode; className?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className={cn("min-w-0 rounded-xl border bg-card p-4 text-sm shadow-xs", className)}>
      {title && <div className="mb-3 flex min-h-7 flex-wrap items-center justify-between gap-2"><h2 className="font-semibold">{title}</h2>{aside}</div>}
      {children}
    </section>
  );
}

export function Tick({ label, hint, onChange, ...rest }: { label: string; hint?: string; checked?: boolean; defaultChecked?: boolean; name?: string; disabled?: boolean; onChange?: (on: boolean) => void }) {
  return (
    <label className={cn("flex items-start gap-2 text-sm", rest.disabled && "opacity-60")}>
      <input type="checkbox" className="mt-0.5 size-4 shrink-0 accent-primary" {...rest} onChange={onChange && ((e) => onChange(e.target.checked))} />
      <span>{label}{hint && <span className="block text-muted-foreground">{hint}</span>}</span>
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

export function Modal(props: { title: string; wide?: boolean; onClose: () => void; children: ReactNode }) {
  const [open, setOpen] = useState(true);
  function close() {
    if (!open) return;
    setOpen(false);
    setTimeout(props.onClose, CLOSING_MS);
  }
  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent
        className={cn("max-h-[calc(100dvh-2rem)] overflow-y-auto p-5", props.wide ? "sm:max-w-3xl" : "sm:max-w-xl")} aria-describedby={undefined}
        // While a text box shows suggestions, Escape closes those and not the dialog.
        onEscapeKeyDown={(event) => {
          if (event.target instanceof Element && event.target.hasAttribute("aria-activedescendant")) event.preventDefault();
        }}
      >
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
