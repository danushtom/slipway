import { ChevronsUpDownIcon } from "lucide-react";
import { useState } from "react";
import { Button } from "./components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "./components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "./components/ui/popover";
import { cn } from "./lib/utils";
import type { Option } from "./SearchSelect";

/** A dropdown with a search box in which several options can be chosen. */
export function MultiSelect(props: {
  label: string;
  values: string[];
  options: Option[];
  /** Shown when nothing is chosen, such as "Anywhere". */
  empty: string;
  onChange: (values: string[]) => void;
  className?: string;
  disabled?: boolean;
}) {
  const { label, values, options, empty, onChange } = props;
  const [open, setOpen] = useState(false);
  const chosen = options.filter((o) => values.includes(o.value));
  const text = chosen.length ? chosen.map((o) => o.label).join(", ") : empty;
  return (
    <Popover open={open} onOpenChange={setOpen} modal>
      <PopoverTrigger asChild>
        <Button
          variant="outline" disabled={props.disabled} aria-label={`${label}: ${text}`}
          className={cn("min-w-0 justify-between rounded-lg px-2.5 font-normal shadow-none", props.className)}
        >
          <span className={cn("truncate", chosen.length === 0 && "text-muted-foreground")}>{text}</span>
          <ChevronsUpDownIcon className="text-muted-foreground" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-60 gap-0 p-0">
        <Command label={label} filter={(_value, search, keywords) => (keywords?.join(" ").toLowerCase().includes(search.trim().toLowerCase()) ? 1 : 0)}>
          <CommandInput placeholder="Type to search" />
          <CommandList aria-multiselectable="true">
            <CommandEmpty>Nothing found</CommandEmpty>
            <CommandGroup>
              {options.map((o) => {
                const on = values.includes(o.value);
                return (
                  <CommandItem
                    key={o.value} value={`option-${o.value}`} keywords={[o.label]} data-checked={on}
                    onSelect={() => onChange(on ? values.filter((v) => v !== o.value) : [...values, o.value])}
                  >
                    {o.icon}
                    <span className="min-w-0 break-words">{o.label}</span>
                    {on && <span className="sr-only">, chosen</span>}
                  </CommandItem>
                );
              })}
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
