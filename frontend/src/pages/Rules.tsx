import { useCallback, useEffect, useState } from "react";
import type { Lookups } from "../App";
import { api, fmtDate, money, parseMoney, type Rule, type RuleInput } from "../api";
import { CategorySelect, CostCenterSelect } from "../components/Selects";

type Form = {
  id: number | null;
  name: string;
  match_type: Rule["match_type"];
  pattern: string;
  account_id: number | null;
  direction: Rule["direction"];
  min: string;
  max: string;
  category_id: number | null;
  cost_center_id: number | null;
  priority: string;
  enabled: boolean;
};

const empty = (pattern = ""): Form => ({
  id: null,
  name: "",
  match_type: "contains",
  pattern,
  account_id: null,
  direction: "any",
  min: "",
  max: "",
  category_id: null,
  cost_center_id: null,
  priority: "100",
  enabled: true,
});

const MATCH: Record<Rule["match_type"], string> = {
  contains: "contém",
  starts_with: "começa com",
  equals: "é igual a",
  regex: "regex",
};
const DIR: Record<Rule["direction"], string> = { any: "entradas e saídas", debit: "só saídas", credit: "só entradas" };

const toInput = (f: Form): RuleInput => ({
  name: f.name || null,
  match_type: f.match_type,
  pattern: f.pattern,
  account_id: f.account_id,
  direction: f.direction,
  min_amount_cents: parseMoney(f.min),
  max_amount_cents: parseMoney(f.max),
  category_id: f.category_id,
  cost_center_id: f.cost_center_id,
  priority: Number(f.priority) || 100,
  enabled: f.enabled,
});

export function Rules({ ctx }: { ctx: Lookups }) {
  const [rules, setRules] = useState<Rule[]>([]);
  const prefill = new URLSearchParams(location.hash.split("?")[1] ?? "").get("pattern");
  const [form, setForm] = useState<Form | null>(prefill ? empty(prefill) : null);
  const [preview, setPreview] = useState<Awaited<ReturnType<typeof api.previewRule>> | null>(null);
  const [msg, setMsg] = useState<{ kind: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(() => api.rules().then(setRules).catch((e) => setMsg({ kind: "error", text: e.message })), []);
  useEffect(() => {
    load();
  }, [load]);

  // Preview ao vivo enquanto edita.
  useEffect(() => {
    if (!form || !form.pattern.trim() || (form.category_id === null && form.cost_center_id === null)) {
      setPreview(null);
      return;
    }
    const t = setTimeout(() => {
      api
        .previewRule(toInput(form))
        .then(setPreview)
        .catch(() => setPreview(null));
    }, 300);
    return () => clearTimeout(t);
  }, [form]);

  const save = async () => {
    if (!form) return;
    try {
      if (form.id) await api.updateRule(form.id, toInput(form));
      else await api.createRule(toInput(form));
      setMsg({ kind: "ok", text: "Regra salva e aplicada às transações que não foram classificadas à mão." });
      setForm(null);
      if (location.hash.includes("?")) history.replaceState(null, "", "#regras");
      load();
    } catch (e) {
      setMsg({ kind: "error", text: (e as Error).message });
    }
  };

  const remove = async (r: Rule) => {
    if (!confirm(`Apagar a regra "${r.name ?? r.pattern}"? O que ela classificou volta a ficar sem classificação.`)) return;
    try {
      await api.deleteRule(r.id);
      load();
    } catch (e) {
      setMsg({ kind: "error", text: (e as Error).message });
    }
  };

  const reapply = async () => {
    const r = await api.applyRules("all_automatic");
    setMsg({ kind: "ok", text: `${r.classified} de ${r.examined} transação(ões) automáticas classificadas.` });
    load();
  };

  const edit = (r: Rule) =>
    setForm({
      id: r.id,
      name: r.name ?? "",
      match_type: r.match_type,
      pattern: r.pattern,
      account_id: r.account_id,
      direction: r.direction,
      min: r.min_amount_cents !== null ? String(r.min_amount_cents / 100).replace(".", ",") : "",
      max: r.max_amount_cents !== null ? String(r.max_amount_cents / 100).replace(".", ",") : "",
      category_id: r.category_id,
      cost_center_id: r.cost_center_id,
      priority: String(r.priority),
      enabled: r.enabled,
    });

  const set = <K extends keyof Form>(k: K, v: Form[K]) => form && setForm({ ...form, [k]: v });

  return (
    <section>
      <div className="toolbar">
        <h1>Regras de classificação</h1>
        <div className="actions">
          <button onClick={reapply}>Reaplicar todas</button>
          <button className="primary" onClick={() => setForm(empty())}>
            Nova regra
          </button>
        </div>
      </div>
      <p className="muted">
        As regras rodam em ordem de prioridade (menor primeiro). A primeira que casar define o que tem; as seguintes só
        preenchem o que ficou vazio. O que você classificar à mão nunca é alterado por regra.
      </p>
      {msg && (
        <div className={`alert ${msg.kind === "error" ? "error" : "ok"}`} onClick={() => setMsg(null)}>
          {msg.text}
        </div>
      )}

      {form && (
        <div className="card form">
          <h2>{form.id ? "Editar regra" : "Nova regra"}</h2>
          <div className="form-grid">
            <label>
              Descrição
              <div className="inline">
                <select value={form.match_type} onChange={(e) => set("match_type", e.target.value as Rule["match_type"])}>
                  {Object.entries(MATCH).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v}
                    </option>
                  ))}
                </select>
                <input autoFocus value={form.pattern} onChange={(e) => set("pattern", e.target.value)} placeholder="ex.: IFOOD" />
              </div>
            </label>
            <label>
              Categoria
              <CategorySelect value={form.category_id} onChange={(v) => set("category_id", v)} items={ctx.categories} placeholder="— não mudar —" />
            </label>
            <label>
              Centro de custo
              <CostCenterSelect
                value={form.cost_center_id}
                onChange={(v) => set("cost_center_id", v)}
                items={ctx.costCenters}
                placeholder="— não mudar —"
              />
            </label>
            <label>
              Conta
              <select value={form.account_id ?? ""} onChange={(e) => set("account_id", e.target.value ? Number(e.target.value) : null)}>
                <option value="">Qualquer conta</option>
                {ctx.accounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Sentido
              <select value={form.direction} onChange={(e) => set("direction", e.target.value as Rule["direction"])}>
                {Object.entries(DIR).map(([k, v]) => (
                  <option key={k} value={k}>
                    {v}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Valor entre
              <div className="inline">
                <input inputMode="decimal" placeholder="mín." value={form.min} onChange={(e) => set("min", e.target.value)} />
                <input inputMode="decimal" placeholder="máx." value={form.max} onChange={(e) => set("max", e.target.value)} />
              </div>
            </label>
            <label>
              Nome (opcional)
              <input value={form.name} onChange={(e) => set("name", e.target.value)} />
            </label>
            <label>
              Prioridade
              <input type="number" value={form.priority} onChange={(e) => set("priority", e.target.value)} />
            </label>
            <label className="check">
              <input type="checkbox" checked={form.enabled} onChange={(e) => set("enabled", e.target.checked)} /> Ativa
            </label>
          </div>
          {preview && (
            <div className="preview">
              <strong>
                Pegaria {preview.matched} transação(ões)
                {preview.manual_kept > 0 && `, das quais ${preview.manual_kept} classificadas à mão (ficam como estão)`}.
              </strong>
              <ul>
                {preview.sample.slice(0, 8).map((s) => (
                  <li key={s.id}>
                    {fmtDate(s.posted_at)} · {s.description} · {money(s.amount_cents)}
                  </li>
                ))}
              </ul>
            </div>
          )}
          <div className="actions">
            <button className="primary" onClick={save} disabled={!form.pattern.trim() || (form.category_id === null && form.cost_center_id === null)}>
              Salvar e aplicar
            </button>
            <button onClick={() => setForm(null)}>Cancelar</button>
          </div>
        </div>
      )}

      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th className="num">Prior.</th>
              <th>Quando a descrição…</th>
              <th>Filtros</th>
              <th>Define</th>
              <th className="num">Classificou</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rules.map((r) => (
              <tr key={r.id} className={r.enabled ? "" : "disabled"}>
                <td className="num">{r.priority}</td>
                <td>
                  {r.name && <div className="small muted">{r.name}</div>}
                  {MATCH[r.match_type]} <code>{r.pattern}</code>
                </td>
                <td className="small muted">
                  {[
                    r.account_id && ctx.accounts.find((a) => a.id === r.account_id)?.name,
                    r.direction !== "any" && DIR[r.direction],
                    r.min_amount_cents !== null && `≥ ${money(r.min_amount_cents)}`,
                    r.max_amount_cents !== null && `≤ ${money(r.max_amount_cents)}`,
                  ]
                    .filter(Boolean)
                    .join(" · ") || "—"}
                </td>
                <td>
                  {r.category_name && <div>{r.category_name}</div>}
                  {r.cost_center_name && <div className="muted">{r.cost_center_name}</div>}
                </td>
                <td className="num">{r.applied_count}</td>
                <td className="nowrap">
                  <button className="link" onClick={() => edit(r)}>
                    editar
                  </button>{" "}
                  <button className="link danger" onClick={() => remove(r)}>
                    apagar
                  </button>
                </td>
              </tr>
            ))}
            {rules.length === 0 && (
              <tr>
                <td colSpan={6} className="muted center">
                  Nenhuma regra ainda.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}
