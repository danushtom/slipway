import {
  ArchiveIcon, BanIcon, CircleCheckIcon, CircleDashedIcon, EyeIcon, FlaskConicalIcon, HammerIcon, InboxIcon,
  MessageCircleQuestionIcon, PackageIcon, PauseIcon, RocketIcon,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { Category, StateDef } from "./api";
import { Badge } from "./components/ui/badge";
import { useProject } from "./data";
import { cn } from "./lib/utils";

/** Icons a project can give its states, by the name they are stored under. */
export const STATE_ICONS: Record<string, LucideIcon> = {
  "circle-dashed": CircleDashedIcon,
  inbox: InboxIcon,
  hammer: HammerIcon,
  eye: EyeIcon,
  flask: FlaskConicalIcon,
  question: MessageCircleQuestionIcon,
  pause: PauseIcon,
  package: PackageIcon,
  rocket: RocketIcon,
  "circle-check": CircleCheckIcon,
  archive: ArchiveIcon,
  ban: BanIcon,
};

export const STATE_COLORS: Record<string, { text: string; swatch: string }> = {
  grey: { text: "text-neutral-500", swatch: "bg-neutral-500" },
  blue: { text: "text-sky-600", swatch: "bg-sky-600" },
  amber: { text: "text-amber-600", swatch: "bg-amber-600" },
  violet: { text: "text-violet-600", swatch: "bg-violet-600" },
  teal: { text: "text-teal-600", swatch: "bg-teal-600" },
  green: { text: "text-emerald-600", swatch: "bg-emerald-600" },
  red: { text: "text-red-600", swatch: "bg-red-600" },
};

export const CATEGORIES: { id: Category; label: string }[] = [
  { id: "todo", label: "Not started" },
  { id: "active", label: "In progress" },
  { id: "done", label: "Finished" },
];

export function StateIcon({ state }: { state: Pick<StateDef, "icon" | "color"> }) {
  const Icon = STATE_ICONS[state.icon] ?? CircleDashedIcon;
  return <Icon className={cn("size-4 shrink-0 transition-colors duration-300", STATE_COLORS[state.color]?.text)} aria-hidden="true" />;
}

export function StateBadge({ id }: { id: string }) {
  const state = useProject().project.states.find((s) => s.id === id);
  if (!state) return null;
  return (
    <Badge variant="outline" className="font-normal">
      <StateIcon state={state} />
      {state.name}
    </Badge>
  );
}

/** Whether a project's workflow lets an item go from one state to another. */
export function canMove(states: StateDef[], from: string, to: string) {
  const next = states.find((s) => s.id === from)?.next ?? [];
  return from === to || next.length === 0 || next.includes(to);
}

/** Older history entries hold the ids of the first four states instead of names. */
const OLD_NAMES: Record<string, string> = { todo: "To do", doing: "In progress", review: "In review", done: "Done" };
export const stateName = (recorded: string) => OLD_NAMES[recorded] ?? recorded;
