import type { FieldDef, FieldValue, Item, ItemDetail } from "./api";
import { Input } from "./components/ui/input";
import { formatDay } from "./dates";
import { SearchSelect } from "./SearchSelect";
import { Field } from "./ui";

export const fieldsFor = (fields: FieldDef[], item: Pick<Item, "type">) =>
  fields.filter((f) => f.types.length === 0 || f.types.includes(item.type));

/** A value the way people read it, or null when there is none. */
export function showValue(field: FieldDef, value: FieldValue | undefined): string | null {
  if (value === undefined) return null;
  if (field.kind === "choice") return field.options.find((o) => o.id === value)?.name ?? null;
  return field.kind === "date" ? formatDay(String(value)) : String(value);
}

/** The fields a project added itself, in the item panel. */
export function OwnFields(props: { item: ItemDetail; fields: FieldDef[]; canEdit: boolean; onChange: (fields: Record<string, FieldValue | null>) => void }) {
  const { item, canEdit, onChange } = props;
  const fields = fieldsFor(props.fields, item);
  if (fields.length === 0) return null;
  return (
    <fieldset className="grid min-w-0 grid-cols-2 gap-4" disabled={!canEdit}>
      <legend className="sr-only">This project's fields</legend>
      {fields.map((field) => {
        const value = item.fields[field.id];
        const save = (next: FieldValue | null) => { if (next !== (value ?? null)) onChange({ [field.id]: next }); };
        return (
          <Field key={field.id} label={field.name}>
            {field.kind === "choice" ? (
              <SearchSelect
                label={field.name} value={value === undefined ? "" : String(value)} onChange={(id) => save(id || null)}
                options={[{ value: "", label: "None" }, ...field.options.map((o) => ({ value: o.id, label: o.name }))]}
              />
            ) : (
              <Input
                key={String(value)} type={field.kind} step="any" maxLength={500} defaultValue={value ?? ""}
                onBlur={(e) => {
                  if (!e.target.validity.valid) return;
                  const text = e.target.value.trim();
                  save(text === "" ? null : field.kind === "number" ? e.target.valueAsNumber : text);
                }}
              />
            )}
          </Field>
        );
      })}
    </fieldset>
  );
}
