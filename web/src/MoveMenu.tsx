import { ArrowDownIcon, ArrowUpIcon, EllipsisVerticalIcon } from "lucide-react";
import { toast } from "sonner";
import type { Beside, Item } from "./api";
import { Button } from "./components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "./components/ui/dropdown-menu";
import { cn } from "./lib/utils";
import { useProject } from "./data";
import { StateIcon, canMove } from "./states";

/** Does with a menu what dragging does, for keyboards, touch screens and screen readers. */
export function MoveMenu(props: {
  name: string;
  item: Item;
  previous?: Item;
  next?: Item;
  onMove: (state: string, beside: Beside) => void;
  withStates?: boolean;
  className?: string;
}) {
  const { name, item, previous, next, onMove } = props;
  const { states } = useProject().project;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost" size="icon-xs" aria-label={`Move ${name}`}
          className={cn("text-muted-foreground opacity-0 group-hover/item:opacity-100 focus-visible:opacity-100 aria-expanded:opacity-100 pointer-coarse:opacity-100", props.className)}
        >
          <EllipsisVerticalIcon />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-44">
        <DropdownMenuItem disabled={!previous} onSelect={() => previous && onMove(item.state, { before: previous.number })}><ArrowUpIcon /> Move up</DropdownMenuItem>
        <DropdownMenuItem disabled={!next} onSelect={() => next && onMove(item.state, { after: next.number })}><ArrowDownIcon /> Move down</DropdownMenuItem>
        {props.withStates && (
          <>
            <DropdownMenuSeparator />
            {states.filter((s) => s.id !== item.state && canMove(states, item.state, s.id)).map((s) => (
              <DropdownMenuItem
                key={s.id}
                onSelect={() => {
                  onMove(s.id, {});
                  toast.success(`${name} moved to ${s.name}`);
                }}
              >
                <StateIcon state={s} /> Move to {s.name}
              </DropdownMenuItem>
            ))}
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
