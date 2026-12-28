import { ClipboardPasteIcon, FileScanIcon } from "lucide-react";
import { useRef, useState } from "react";
import { Button } from "../components/ui/button";
import { Textarea } from "../components/ui/textarea";
import { focusFirst } from "../hooks";
import { cn } from "../lib/utils";
import { ErrorText } from "../ui";
import { useAi } from "./api";
import { prepareFile } from "./file";
import { useDraft } from "./Write";

/** A place for a photo or PDF that the AI reads into the fields of the page. With `paste` it takes a
 *  text too, such as the message of a customer. */
export function ReadBox<T>({ org, part, kind, about, title, hint, paste, onRead, className }: {
  org: string;
  part: string;
  kind: string;
  about?: object;
  title: string;
  hint: string;
  paste?: { button: string; label: string; placeholder: string; action: string };
  onRead: (fields: T) => void;
  className?: string;
}) {
  const { has } = useAi(org);
  const { busy, wrong, draft } = useDraft(org);
  const [problem, setProblem] = useState<string | null>(null);
  const [reading, setReading] = useState("");
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [over, setOver] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  if (!has(part)) return null;

  async function read(what: string, material: () => Promise<object>) {
    if (busy) return;
    setProblem(null);
    setReading(what);
    try {
      const fields = await draft<T>(kind, { ...about, ...(await material()) });
      if (!fields) return;
      setOpen(false);
      setText("");
      onRead(fields);
    } catch (error) {
      setProblem(error instanceof Error ? error.message : "The file can't be read.");
    }
  }
  const take = (file: File | undefined) => { if (file) void read(file.name, () => prepareFile(file)); };

  return (
    <div
      onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)} onDrop={(e) => { e.preventDefault(); setOver(false); take(e.dataTransfer.files[0]); }}
      className={cn("grid gap-3 rounded-xl border border-dashed bg-card p-4 text-sm transition-colors duration-150", over && "border-primary bg-primary/5", className)}
    >
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <span className={cn("grid size-10 place-items-center rounded-full bg-primary/10 text-primary", busy && "animate-pulse")}><FileScanIcon className="size-5" aria-hidden="true" /></span>
        <div className="min-w-0 flex-1 basis-56" aria-live="polite">
          <p className="font-medium break-words">{busy ? `Reading ${reading}` : title}</p>
          <p className="text-muted-foreground">{busy ? "This takes a few seconds." : hint}</p>
        </div>
        {paste && !open && <Button type="button" variant="outline" disabled={busy} onClick={() => setOpen(true)}><ClipboardPasteIcon /> {paste.button}</Button>}
        <Button type="button" variant="outline" pending={busy && !open} disabled={busy} onClick={() => picker.current?.click()}>Choose a file</Button>
        <input ref={picker} type="file" accept="application/pdf,image/jpeg,image/png,image/webp" className="hidden" aria-label={title} onChange={(e) => { const file = e.target.files?.[0]; e.target.value = ""; take(file); }} />
      </div>
      {paste && open && (
        <div className="grid animate-in gap-2 duration-200 fade-in-0 slide-in-from-top-1">
          <Textarea ref={focusFirst} rows={5} maxLength={20_000} value={text} onChange={(e) => setText(e.target.value)} aria-label={paste.label} placeholder={paste.placeholder} />
          <div className="flex gap-2">
            <Button type="button" pending={busy} disabled={!text.trim()} onClick={() => void read("the text", () => Promise.resolve({ text }))}>{paste.action}</Button>
            <Button type="button" variant="ghost" disabled={busy} onClick={() => setOpen(false)}>Cancel</Button>
          </div>
        </div>
      )}
      {(problem ?? wrong) && <ErrorText>{problem ?? wrong}</ErrorText>}
    </div>
  );
}
