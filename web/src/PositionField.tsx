import type { ComponentProps } from "react";
import { Input } from "./components/ui/input";
import { cn } from "./lib/utils";

const COMMON = [
  "Developer", "Frontend developer", "Backend developer", "Mobile developer", "DevOps engineer", "Tester", "Designer", "Architect", "Data analyst", "Data engineer",
  "Security engineer", "Product owner", "Product manager", "Project manager", "Scrum master", "Team lead", "Technical writer", "Support",
];

/** What someone does in the team. Suggests the usual ones and those in use, but takes any. */
export function PositionField({ used, ...props }: { used: string[] } & ComponentProps<typeof Input>) {
  const all = [...new Set([...used.filter(Boolean), ...COMMON])].sort((a, b) => a.localeCompare(b));
  return (
    <>
      <Input list="positions" maxLength={60} autoComplete="off" placeholder="Developer" {...props} />
      <datalist id="positions">{all.map((position) => <option key={position} value={position}>{position}</option>)}</datalist>
    </>
  );
}

/** One that saves when it is left or when Enter is pressed. Escape takes a change back. */
export function PositionInPlace({ name, value, used, onSave }: { name: string; value: string; used: string[]; onSave: (value: string) => void }) {
  return (
    <PositionField
      key={value} used={used} defaultValue={value} aria-label={`Position of ${name}`} placeholder="Add a position"
      className={cn("w-44 shadow-none max-sm:flex-1 lg:w-full", !value && "border-dashed")}
      onKeyDown={(e) => {
        if (e.key === "Escape") e.currentTarget.value = value;
        if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
      }}
      onBlur={(e) => { const next = e.target.value.trim(); if (next !== value) onSave(next); }}
    />
  );
}
