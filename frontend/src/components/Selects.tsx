import { categoryLabel, sortedCategories, type Category, type CostCenter } from "../api";

type Props<T> = {
  value: number | null;
  onChange: (id: number | null) => void;
  items: T[];
  placeholder?: string;
  className?: string;
};

export function CategorySelect({ value, onChange, items, placeholder = "— categoria —", className }: Props<Category>) {
  return (
    <select className={className} value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
      <option value="">{placeholder}</option>
      {sortedCategories(items).map((c) => (
        <option key={c.id} value={c.id}>
          {categoryLabel(items, c)}
          {c.kind === "transfer" ? " (transferência)" : c.kind === "income" ? " (receita)" : ""}
        </option>
      ))}
    </select>
  );
}

export function CostCenterSelect({ value, onChange, items, placeholder = "— centro de custo —", className }: Props<CostCenter>) {
  return (
    <select className={className} value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
      <option value="">{placeholder}</option>
      {items.map((c) => (
        <option key={c.id} value={c.id}>
          {c.name}
        </option>
      ))}
    </select>
  );
}
