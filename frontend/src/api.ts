// Cliente da API do backend Kakeibo. Valores sempre em centavos.

export type Account = {
  id: number;
  name: string;
  institution: string | null;
  bank_code: string | null;
  account_number: string;
  kind: "checking" | "savings" | "credit_card" | "investment" | "loan";
  balance_cents: number;
  transaction_count: number;
};

export type Category = { id: number; name: string; parent_id: number | null; kind: "expense" | "income" | "transfer" };
export type CostCenter = { id: number; name: string; description: string | null };

export type Transaction = {
  id: number;
  account_id: number;
  account_name: string;
  posted_at: string;
  amount_cents: number;
  description: string;
  memo: string | null;
  category_id: number | null;
  category_name: string | null;
  cost_center_id: number | null;
  cost_center_name: string | null;
  notes: string | null;
  installment_number: number | null;
  installment_total: number | null;
  classified_by: "rule" | "manual" | null;
};

export type Rule = {
  id: number;
  name: string | null;
  priority: number;
  match_type: "contains" | "starts_with" | "equals" | "regex";
  pattern: string;
  account_id: number | null;
  direction: "any" | "debit" | "credit";
  min_amount_cents: number | null;
  max_amount_cents: number | null;
  category_id: number | null;
  cost_center_id: number | null;
  enabled: boolean;
  category_name: string | null;
  cost_center_name: string | null;
  applied_count: number;
};

export type RuleInput = Partial<Omit<Rule, "id" | "category_name" | "cost_center_name" | "applied_count">> & {
  pattern: string;
};

export type Slice = { id: number | null; name: string; total_cents: number; count: number };
export type Summary = {
  income_cents: number;
  expense_cents: number;
  balance_cents: number;
  transfer_cents: number;
  unclassified_count: number;
  unclassified_cents: number;
  expenses_by_category: Slice[];
  expenses_by_subcategory: Slice[];
  expenses_by_cost_center: Slice[];
  income_by_category: Slice[];
};
export type MonthPoint = { month: string; income_cents: number; expense_cents: number };

export type InstallmentPlan = {
  id: number;
  account_name: string;
  description: string;
  kind: string;
  total_installments: number;
  installment_amount_cents: number;
  start_month: string;
  end_month: string | null;
  paid_installments: number;
  remaining_installments: number;
  remaining_amount_cents: number;
};

async function request<T>(method: string, url: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method };
  if (body instanceof FormData) {
    init.body = body;
  } else if (body !== undefined) {
    init.body = JSON.stringify(body);
    init.headers = { "content-type": "application/json" };
  }
  const res = await fetch(url, init);
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error ?? `Erro ${res.status}`);
  return data as T;
}

const qs = (params: Record<string, string | number | boolean | undefined | null>) => {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  return p.toString();
};

export const api = {
  accounts: () => request<Account[]>("GET", "/api/accounts"),
  renameAccount: (id: number, name: string) => request("PATCH", `/api/accounts/${id}`, { name }),

  categories: () => request<Category[]>("GET", "/api/categories"),
  createCategory: (name: string, parent_id: number | null, kind: string) =>
    request<{ id: number }>("POST", "/api/categories", { name, parent_id, kind }),
  renameCategory: (id: number, name: string) => request("PATCH", `/api/categories/${id}`, { name }),
  deleteCategory: (id: number) => request("DELETE", `/api/categories/${id}`),

  costCenters: () => request<CostCenter[]>("GET", "/api/cost-centers"),
  createCostCenter: (name: string) => request<{ id: number }>("POST", "/api/cost-centers", { name }),
  renameCostCenter: (id: number, name: string) => request("PATCH", `/api/cost-centers/${id}`, { name }),
  deleteCostCenter: (id: number) => request("DELETE", `/api/cost-centers/${id}`),

  transactions: (f: Record<string, string | number | boolean | undefined | null>) =>
    request<{ total: number; items: Transaction[] }>("GET", `/api/transactions?${qs(f)}`),
  classify: (id: number, patch: { category_id?: number | null; cost_center_id?: number | null; notes?: string | null }) =>
    request("PATCH", `/api/transactions/${id}`, patch),
  bulkClassify: (ids: number[], patch: { category_id?: number | null; cost_center_id?: number | null }) =>
    request<{ updated: number }>("POST", "/api/transactions/bulk", { ids, ...patch }),

  rules: () => request<Rule[]>("GET", "/api/rules"),
  createRule: (r: RuleInput) => request<{ id: number }>("POST", "/api/rules", r),
  updateRule: (id: number, r: RuleInput) => request("PATCH", `/api/rules/${id}`, r),
  deleteRule: (id: number) => request("DELETE", `/api/rules/${id}`),
  previewRule: (r: RuleInput) =>
    request<{ matched: number; manual_kept: number; sample: { id: number; posted_at: string; amount_cents: number; description: string }[] }>(
      "POST",
      "/api/rules/preview",
      r,
    ),
  applyRules: (scope: "unclassified" | "all_automatic") =>
    request<{ examined: number; classified: number }>("POST", "/api/rules/apply", { scope }),

  summary: (month: string) => request<Summary>("GET", `/api/summary?month=${month}`),
  months: (until: string, count = 12) => request<MonthPoint[]>("GET", `/api/summary/months?${qs({ until, count })}`),

  installments: () => request<InstallmentPlan[]>("GET", "/api/installments"),
  createInstallment: (b: {
    account_id: number;
    description: string;
    kind: string;
    total_installments: number;
    installment_amount_cents: number;
    start_month: string;
  }) => request("POST", "/api/installments", b),

  importOfx: (files: File[]) => {
    const fd = new FormData();
    files.forEach((f) => fd.append("file", f));
    return request<{ inserted: number; skipped_duplicates: number; auto_classified: number; statements: { account_name: string; account_created: boolean }[] }[]>(
      "POST",
      "/api/imports/ofx",
      fd,
    );
  },
  importCardPdf: (file: File, opts: { account_id?: number; card_name?: string; due_date?: string; password?: string }) => {
    const fd = new FormData();
    fd.append("file", file);
    if (opts.account_id) fd.append("account_id", String(opts.account_id));
    if (opts.card_name) fd.append("card_name", opts.card_name);
    if (opts.due_date) fd.append("due_date", opts.due_date);
    if (opts.password) fd.append("password", opts.password);
    return request<{
      account_name: string;
      due_date: string;
      total_cents: number;
      items_total_cents: number;
      difference_cents: number;
      items_found: number;
      inserted: number;
      already_present: number;
      auto_classified: number;
      payment_transaction_id: number | null;
    }>("POST", "/api/imports/card-pdf", fd);
  },
};

const brl = new Intl.NumberFormat("pt-BR", { style: "currency", currency: "BRL" });
export const money = (cents: number) => brl.format(cents / 100);

/** "1.234,56" ou "1234.56" -> centavos */
export const parseMoney = (s: string): number | null => {
  const t = s.trim().replace(/\s|R\$/g, "");
  if (!t) return null;
  const norm = t.includes(",") ? t.replace(/\./g, "").replace(",", ".") : t;
  const n = Number(norm);
  return Number.isFinite(n) ? Math.round(n * 100) : null;
};

export const fmtDate = (iso: string) => {
  const [y, m, d] = iso.split("-");
  return `${d}/${m}/${y}`;
};

export const currentMonth = () => new Date().toISOString().slice(0, 7);

/** Mês do lançamento mais recente (ou o mês atual, se não houver dados). */
export const latestMonth = async () => {
  try {
    const r = await api.transactions({ limit: 1 });
    return r.items[0]?.posted_at.slice(0, 7) ?? currentMonth();
  } catch {
    return currentMonth();
  }
};

export const monthLabel = (m: string) => {
  const [y, mm] = m.split("-").map(Number);
  return new Date(y, mm - 1, 1).toLocaleDateString("pt-BR", { month: "short", year: "2-digit" });
};

export const shiftMonth = (m: string, delta: number) => {
  const [y, mm] = m.split("-").map(Number);
  const t = y * 12 + (mm - 1) + delta;
  return `${Math.floor(t / 12)}-${String((t % 12) + 1).padStart(2, "0")}`;
};

/** Nome com hierarquia: "Alimentação › Supermercado" */
export const categoryLabel = (cats: Category[], c: Category) => {
  const parent = c.parent_id ? cats.find((p) => p.id === c.parent_id) : undefined;
  return parent ? `${parent.name} › ${c.name}` : c.name;
};

export const sortedCategories = (cats: Category[]) =>
  [...cats].sort((a, b) => categoryLabel(cats, a).localeCompare(categoryLabel(cats, b), "pt-BR"));
