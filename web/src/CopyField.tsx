import { CheckIcon, CopyIcon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";

/** A text to copy and use somewhere else. */
export function CopyField({ label, value }: { label: string; value: string }) {
  const [copied, setCopied] = useState(false);
  async function copy() {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      toast.error("The browser didn't allow copying. Select the text and copy it yourself.");
    }
  }
  return (
    <div className="flex gap-1.5">
      <Input readOnly aria-label={label} value={value} className="font-mono text-xs" onFocus={(e) => e.target.select()} />
      <Button variant="outline" size="icon" aria-label={copied ? "Copied" : `Copy ${label}`} onClick={copy}>{copied ? <CheckIcon className="animate-in text-primary zoom-in-50" /> : <CopyIcon />}</Button>
    </div>
  );
}
