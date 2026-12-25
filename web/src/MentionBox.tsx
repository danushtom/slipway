import { useId, useRef, useState } from "react";
import type { ComponentProps, KeyboardEvent } from "react";
import type { Member } from "./api";
import { Textarea } from "./components/ui/textarea";
import { cn } from "./lib/utils";
import { mentionAt } from "./mentions";
import { Person } from "./ui";

interface MentionBoxProps extends Omit<ComponentProps<"textarea">, "value" | "onChange" | "onSubmit" | "ref"> {
  value: string;
  people: Member[];
  onChange: (value: string) => void;
  /** Called for Ctrl or Command with Enter. */
  onSubmit?: () => void;
}

/** A text box that suggests people after an "@". */
export function MentionBox({ value, people, onChange, onSubmit, ...rest }: MentionBoxProps) {
  const box = useRef<HTMLTextAreaElement>(null);
  const id = useId();
  const [typed, setTyped] = useState<string | null>(null);
  const [picked, setPicked] = useState(0);
  const search = typed?.toLowerCase();
  const found = search === undefined ? [] : people.filter((p) => p.name.toLowerCase().includes(search)).slice(0, 6);
  // Once a whole name is there, nothing is left to suggest.
  const open = found.length > 0 && !found.some((p) => search?.startsWith(p.name.toLowerCase()));

  function look() {
    const element = box.current!;
    setTyped(element.selectionStart === element.selectionEnd ? mentionAt(element.value, element.selectionStart) : null);
    setPicked(0);
  }

  function choose(person: Member) {
    const element = box.current!;
    const start = element.selectionStart - (typed?.length ?? 0);
    const end = start + person.name.length + 1;
    onChange(`${value.slice(0, start)}${person.name} ${value.slice(element.selectionStart)}`);
    setTyped(null);
    // After React has put the new text in.
    requestAnimationFrame(() => {
      element.focus();
      element.setSelectionRange(end, end);
    });
  }

  function onKeyDown(event: KeyboardEvent) {
    if (onSubmit && event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      return onSubmit();
    }
    if (!open) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step) setPicked((picked + step + found.length) % found.length);
    else if (event.key === "Enter" || event.key === "Tab") choose(found[picked]!);
    else if (event.key === "Escape") setTyped(null);
    else return;
    event.preventDefault();
  }

  return (
    <div className="relative">
      <Textarea
        ref={box} value={value} {...rest}
        aria-autocomplete="list" aria-controls={open ? id : undefined} aria-activedescendant={open ? `${id}-${picked}` : undefined}
        onChange={(e) => { onChange(e.target.value); look(); }} onClick={look} onBlur={() => setTyped(null)} onKeyDown={onKeyDown}
      />
      {open && (
        <div id={id} role="listbox" aria-label="People" className="absolute top-full right-0 left-0 z-20 mt-1 animate-in overflow-hidden rounded-lg border bg-popover p-1 shadow-md duration-100 fade-in-0 slide-in-from-top-1">
          {found.map((person, i) => (
            // oxlint-disable-next-line jsx-a11y/click-events-have-key-events -- the text box handles the keys for the whole list
            <div
              key={person.id} id={`${id}-${i}`} role="option" aria-selected={i === picked} tabIndex={-1}
              className={cn("flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5", i === picked && "bg-muted")}
              // Keeps the cursor in the text box.
              onMouseDown={(e) => e.preventDefault()} onMouseMove={() => setPicked(i)} onClick={() => choose(person)}
            >
              <Person person={person} size="xs" /> {person.name}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
