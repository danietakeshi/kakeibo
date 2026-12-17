import { useCallback, useEffect, useMemo, useState } from "react";
import type { Lookups } from "../App";
import { api, fmtDate, latestMonth, money, type Transaction } from "../api";
import { CategorySelect, CostCenterSelect } from "../components/Selects";

const PAGE = 100;

function hashParams() {
  const q = location.hash.split("?")[1] ?? "";
  return new URLSearchParams(q);
}

const lastDay = (m: string) => {
  const [y, mm] = m.split("-").map(Number);
  return `${m}-${String(new Date(y, mm, 0).getDate()).padStart(2, "0")}`;
};

export function Transactions({ ctx }: { ctx: Lookups }) {
  const initial = hashParams();
  // Sem mês na URL, abre no mês do lançamento mais recente (null = descobrindo).
  const [month, setMonth] = useState<string | null>(initial.has("month") ? initial.get("month")! : null);
  useEffect(() => {
    if (month === null) latestMonth().then(setMonth);
  }, [month]);
  const [accountId, setAccountId] = useState<number | null>(null);
  const [categoryId, setCategoryId] = useState<number | null>(initial.get("category_id") ? Number(initial.get("category_id")) : null);
  const [costCenterId, setCostCenterId] = useState<number | null>(
    initial.get("cost_center_id") ? Number(initial.get("cost_center_id")) : null,
  );
  const [classifiedBy, setClassifiedBy] = useState(initial.get("classified_by") ?? "");
  const [q, setQ] = useState("");
  const [offset, setOffset] = useState(0);
  const [data, setData] = useState<{ total: number; items: Transaction[] }>({ total: 0, items: [] });
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [bulkCat, setBulkCat] = useState<number | null>(null);
  const [bulkCc, setBulkCc] = useState<number | null>(null);
  const [msg, setMsg] = useState<{ kind: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    if (month === null) return;
    try {
      const res = await api.transactions({
        from: month ? `${month}-01` : undefined,
        to: month ? lastDay(month) : undefined,
        account_id: accountId,
        category_id: categoryId,
        cost_center_id: costCenterId,
        classified_by: classifiedBy || undefined,
        q,
        limit: PAGE,
        offset,
      });
      setData(res);
    } catch (e) {
      setMsg({ kind: "error", text: (e as Error).message });
    }
  }, [month, accountId, categoryId, costCenterId, classifiedBy, q, offset]);

  useEffect(() => {
    const t = setTimeout(load, 200);
    return () => clearTimeout(t);
  }, [load]);

  useEffect(() => {
    setOffset(0);
    setSelected(new Set());
  }, [month, accountId, categoryId, costCenterId, classifiedBy, q]);

  const sums = useMemo(() => {
    let out = 0,
      inc = 0;
    data.items.forEach((t) => (t.amount_cents < 0 ? (out += t.amount_cents) : (inc += t.amount_cents)));
    return { out, inc };
  }, [data]);

  const classify = async (t: Transaction, patch: { category_id?: number | null; cost_center_id?: number | null }) => {
    try {
      await api.classify(t.id, patch);
      await load();
    } catch (e) {
      setMsg({ kind: "error", text: (e as Error).message });
    }
  };

  const applyBulk = async () => {
    if (selected.size === 0 || (bulkCat === null && bulkCc === null)) return;
    const patch: { category_id?: number; cost_center_id?: number } = {};
    if (bulkCat !== null) patch.category_id = bulkCat;
    if (bulkCc !== null) patch.cost_center_id = bulkCc;
    try {
      const r = await api.bulkClassify([...selected], patch);
      setMsg({ kind: "ok", text: `${r.updated} transação(ões) classificada(s).` });
      setSelected(new Set());
      await load();
    } catch (e) {
      setMsg({ kind: "error", text: (e as Error).message });
    }
  };

  const allChecked = data.items.length > 0 && data.items.every((t) => selected.has(t.id));
  const toggleAll = () => setSelected(allChecked ? new Set() : new Set(data.items.map((t) => t.id)));
  const toggle = (id: number) => {
    const s = new Set(selected);
    if (s.has(id)) s.delete(id);
    else s.add(id);
    setSelected(s);
  };

  return (
    <section>
      <div className="toolbar">
        <h1>Transações</h1>
        <span className="muted">
          {data.total} lançamento(s) · saídas {money(sums.out)} · entradas {money(sums.inc)}
          {data.total > PAGE ? " (nesta página)" : ""}
        </span>
      </div>

      <div className="filters">
        <input type="month" value={month ?? ""} onChange={(e) => setMonth(e.target.value)} title="Mês (vazio = todos)" />
        {month && (
          <button onClick={() => setMonth("")} title="Mostrar todos os meses">
            Todos os meses
          </button>
        )}
        <select value={accountId ?? ""} onChange={(e) => setAccountId(e.target.value ? Number(e.target.value) : null)}>
          <option value="">Todas as contas</option>
          {ctx.accounts.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </select>
        <CategorySelect value={categoryId} onChange={setCategoryId} items={ctx.categories} placeholder="Todas as categorias" />
        <CostCenterSelect value={costCenterId} onChange={setCostCenterId} items={ctx.costCenters} placeholder="Todos os centros" />
        <select value={classifiedBy} onChange={(e) => setClassifiedBy(e.target.value)}>
          <option value="">Qualquer situação</option>
          <option value="none">Não classificadas</option>
          <option value="rule">Classificadas por regra</option>
          <option value="manual">Classificadas à mão</option>
        </select>
        <input type="search" placeholder="Buscar descrição…" value={q} onChange={(e) => setQ(e.target.value)} />
      </div>

      {msg && (
        <div className={`alert ${msg.kind === "error" ? "error" : "ok"}`} onClick={() => setMsg(null)}>
          {msg.text}
        </div>
      )}

      {selected.size > 0 && (
        <div className="bulkbar">
          <strong>{selected.size} selecionada(s)</strong>
          <CategorySelect value={bulkCat} onChange={setBulkCat} items={ctx.categories} />
          <CostCenterSelect value={bulkCc} onChange={setBulkCc} items={ctx.costCenters} />
          <button className="primary" onClick={applyBulk} disabled={bulkCat === null && bulkCc === null}>
            Classificar
          </button>
          <button onClick={() => setSelected(new Set())}>Limpar seleção</button>
        </div>
      )}

      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>
                <input type="checkbox" checked={allChecked} onChange={toggleAll} aria-label="Selecionar todas" />
              </th>
              <th>Data</th>
              <th>Descrição</th>
              <th>Conta</th>
              <th className="num">Valor</th>
              <th>Categoria</th>
              <th>Centro de custo</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {data.items.map((t) => (
              <tr key={t.id} className={selected.has(t.id) ? "selected" : ""}>
                <td>
                  <input type="checkbox" checked={selected.has(t.id)} onChange={() => toggle(t.id)} />
                </td>
                <td className="nowrap">{fmtDate(t.posted_at)}</td>
                <td>
                  {t.description}
                  {t.installment_number && (
                    <span className="badge">
                      parcela {t.installment_number}/{t.installment_total}
                    </span>
                  )}
                  {t.memo && t.memo !== t.description && <div className="muted small">{t.memo}</div>}
                </td>
                <td className="muted small">{t.account_name}</td>
                <td className={`num nowrap ${t.amount_cents < 0 ? "neg" : "pos"}`}>{money(t.amount_cents)}</td>
                <td>
                  <CategorySelect
                    className={t.classified_by === "rule" ? "auto" : ""}
                    value={t.category_id}
                    onChange={(id) => classify(t, { category_id: id })}
                    items={ctx.categories}
                  />
                </td>
                <td>
                  <CostCenterSelect
                    className={t.classified_by === "rule" ? "auto" : ""}
                    value={t.cost_center_id}
                    onChange={(id) => classify(t, { cost_center_id: id })}
                    items={ctx.costCenters}
                  />
                </td>
                <td className="nowrap">
                  <a
                    className="small"
                    title="Criar uma regra a partir desta descrição"
                    href={`#regras?pattern=${encodeURIComponent(t.description.replace(/\s+\d{1,2}\/\d{1,2}\s*$/, ""))}`}
                  >
                    + regra
                  </a>
                </td>
              </tr>
            ))}
            {data.items.length === 0 && (
              <tr>
                <td colSpan={8} className="muted center">
                  Nenhuma transação com esses filtros.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      <p className="muted small">Selects em itálico foram preenchidos por regra. Mudar à mão fixa a classificação.</p>
      {data.total > PAGE && (
        <div className="pager">
          <button disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - PAGE))}>
            ‹ Anterior
          </button>
          <span className="muted">
            {offset + 1}–{Math.min(offset + PAGE, data.total)} de {data.total}
          </span>
          <button disabled={offset + PAGE >= data.total} onClick={() => setOffset(offset + PAGE)}>
            Próxima ›
          </button>
        </div>
      )}
    </section>
  );
}
