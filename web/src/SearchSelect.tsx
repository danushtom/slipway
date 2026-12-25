import { ChevronsUpDownIcon } from "lucide-react";
import { useState } from "react";
import type { ReactNode } from "react";
import { Button } from "./components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "./components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "./components/ui/popover";
import { LineSkeletons } from "./loading";
import { cn } from "./lib/utils";
import type { Sprint, StateDef, User } from "./api";
import { isPending } from "./pending";
import { KINDS, KindIcon, PRIORITIES, Person, PriorityIcon } from "./ui";
import { StateIcon } from "./states";

export interface Option {
  value: string;
  label: string;
  icon?: ReactNode;
  /** Said more quietly beside the label. It can be searched for too. */
  hint?: string;
}

interface SearchSelectProps {
  /** What is being chosen, such as "Assignee". Read out by screen readers. */
  label: string;
  value: string;
  options: Option[];
  onChange: (value: string) => void;
  /** The chosen option, for when it may not be among the loaded ones. */
  selected?: Option;
  /** Whether the list can grow, so that it keeps its search box while it is still short. */
  growing?: boolean;
  /** Searches on the server instead of within `options`. */
  remote?: { text: string; onText: (text: string) => void; loading: boolean; error?: string };
  onOpenChange?: (open: boolean) => void;
  size?: "sm" | "default";
  className?: string;
  disabled?: boolean;
}

const itemKey = (option: Option) => `option-${option.value}`;

/** Lists up to this long are easy to take in at a glance, so their search box is hidden. */
const SHORT = 6;

/** A dropdown whose options can have icons. Long lists get a search box. In short ones the
 *  box is hidden but still there, so typing the start of an option finds it. */
export function SearchSelect(props: SearchSelectProps) {
  const { label, value, options, remote } = props;
  const [open, setOpen] = useState(false);
  const short = !props.growing && !remote && options.length <= SHORT;
  const [highlighted, setHighlighted] = useState("");
  // The list highlights its first match itself when it does the filtering. Results from the
  // server arrive later, so then it is done here; otherwise Enter would choose nothing.
  const current = options.some((o) => itemKey(o) === highlighted) ? highlighted : options[0] && itemKey(options[0]);
  const control = remote && { value: current ?? "", onValueChange: setHighlighted };
  const selected = options.find((o) => o.value === value) ?? props.selected;

  function change(next: boolean) {
    setOpen(next);
    props.onOpenChange?.(next);
    if (!next) remote?.onText("");
  }

  return (
    // Modal, so that the list can scroll when this sits inside a dialog.
    <Popover open={open} onOpenChange={change} modal>
      <PopoverTrigger asChild>
        <Button
          variant="outline" size={props.size} disabled={props.disabled}
          aria-label={`${label}: ${selected?.label ?? "none"}`}
          className={cn("min-w-0 justify-between rounded-lg px-2.5 font-normal shadow-none", props.className)}
        >
          <span className="flex min-w-0 items-center gap-1.5">{selected?.icon}<span className="truncate">{selected?.label ?? "Choose"}</span></span>
          <ChevronsUpDownIcon className="text-muted-foreground" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className={cn("gap-0 p-0", short ? "w-48" : "w-64")}>
        <Command
          label={label} shouldFilter={!remote} {...control}
          // Matches the visible label only; option values are ids that mean nothing to people.
          filter={(_value, search, keywords) => (keywords?.join(" ").toLowerCase().includes(search.trim().toLowerCase()) ? 1 : 0)}
        >
          <div className={short ? "sr-only" : undefined}>
            <CommandInput placeholder="Type to search" inputMode={short ? "none" : "search"} value={remote?.text} onValueChange={remote?.onText} />
          </div>
          <CommandList>
            {remote?.loading ? (
              <div className="p-3"><LineSkeletons /></div>
            ) : (
              <>
                <CommandEmpty>{remote?.error ?? "Nothing found"}</CommandEmpty>
                <CommandGroup>
                  {options.map((option) => (
                    <CommandItem
                      key={option.value} value={itemKey(option)} keywords={[option.label, option.hint ?? ""]}
                      data-checked={option.value === value}
                      onSelect={() => {
                        change(false);
                        if (option.value !== value) props.onChange(option.value);
                      }}
                    >
                      {option.icon}
                      <span className="min-w-0 break-words">{option.label}{option.hint && <span className="ml-1.5 text-xs text-muted-foreground">{option.hint}</span>}</span>
                    </CommandItem>
                  ))}
                </CommandGroup>
              </>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

export const memberOptions = (members: (User & { position?: string })[]): Option[] =>
  members.filter((m) => !isPending(m.id)).map((m) => ({ value: m.id, label: m.name, hint: m.position, icon: <Person person={m} size="xs" /> }));

export const sprintOptions = (sprints: Sprint[]): Option[] =>
  sprints.filter((s) => !isPending(s.id)).map((s) => ({ value: s.id, label: s.name }));

export const kindOptions = (kinds = KINDS): Option[] =>
  kinds.map((k) => ({ value: k.id, label: k.label, icon: <KindIcon kind={k.id} /> }));

export const stateOptions = (states: StateDef[]): Option[] =>
  states.map((s) => ({ value: s.id, label: s.name, icon: <StateIcon state={s} /> }));

export const priorityOptions: Option[] = PRIORITIES.map(({ label }, i) => ({
  value: String(i + 1),
  label,
  icon: <PriorityIcon priority={i + 1} />,
}));
