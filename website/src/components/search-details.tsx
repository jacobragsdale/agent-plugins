import { Checkbox, Input, Label, NativeSelect, NativeSelectOption } from "@basis/ui";
import type { ReactElement } from "react";
import { useTaxonomy } from "#api/client.ts";
import { RefreshButton } from "#components/feedback.tsx";
import { sideEffectLabels } from "#search-details.ts";
import type { SearchDetails } from "#search-details.ts";

export function SearchDetailsFields({
  prefix,
  details,
  needed,
  open,
  onOpenChange,
  onChange,
}: {
  readonly prefix: string;
  readonly details: SearchDetails;
  readonly needed: boolean;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onChange: (details: SearchDetails) => void;
}): ReactElement {
  const taxonomy = useTaxonomy();
  const categories = taxonomy.data?.categories ?? [];
  const input = (
    key: "summary" | "capabilities" | "systems" | "roles",
    label: string,
    placeholder: string,
    className?: string,
  ) => (
    <label htmlFor={`${prefix}-${key}`} className={className}>
      {label}
      <Input
        id={`${prefix}-${key}`}
        value={details[key]}
        maxLength={key === "summary" ? 300 : undefined}
        placeholder={placeholder}
        onChange={(e) => onChange({ ...details, [key]: e.target.value })}
      />
    </label>
  );
  return (
    <details open={open} onToggle={(e) => onOpenChange(e.currentTarget.open)}>
      <summary className="cursor-pointer text-sm font-medium">
        Search details ({needed ? "needed to share with groups" : "optional"})
      </summary>
      <div className="mt-4 space-y-3 text-sm">
        <p className="text-muted-foreground">
          Without these, people and agents can find the plugin only by its name and description.
          Fill in all of them.
        </p>
        <div className="grid gap-3 sm:grid-cols-2">
          {input(
            "summary",
            "Summary",
            "Find out why an overnight job failed and who owns it.",
            "sm:col-span-2",
          )}
          <div>
            <label htmlFor={`${prefix}-category`} className="block">
              Category
            </label>
            <NativeSelect
              id={`${prefix}-category`}
              value={details.category}
              onChange={(e) => onChange({ ...details, category: e.target.value })}
            >
              <NativeSelectOption value="">Choose a category</NativeSelectOption>
              {[...new Set([...categories, details.category])].filter(Boolean).map((category) => (
                <NativeSelectOption key={category} value={category}>
                  {category}
                </NativeSelectOption>
              ))}
            </NativeSelect>
            {taxonomy.isError && (
              <div role="alert" className="mt-1.5 flex flex-wrap items-center gap-2">
                Couldn’t load the categories.
                <RefreshButton label="Try again" checks={{ categories: taxonomy.refetch }} />
              </div>
            )}
          </div>
          {input("capabilities", "Capabilities (comma-separated)", "find-failed-job, find-owner")}
          {input("systems", "Systems it uses (comma-separated)", "batch-processing")}
          {input("roles", "Roles it’s for (comma-separated)", "support-analyst, data-engineer")}
        </div>
        <fieldset>
          <legend>Side effects</legend>
          <div className="mt-1.5 flex flex-wrap gap-x-4 gap-y-2">
            {Object.entries(sideEffectLabels).map(([effect, label]) => (
              <Label key={effect} className="gap-1.5 font-normal">
                <Checkbox
                  checked={details.sideEffects.includes(effect)}
                  onCheckedChange={(checked) =>
                    onChange({
                      ...details,
                      sideEffects: checked
                        ? [...details.sideEffects, effect]
                        : details.sideEffects.filter((other) => other !== effect),
                    })
                  }
                />
                {label}
              </Label>
            ))}
          </div>
        </fieldset>
      </div>
    </details>
  );
}
