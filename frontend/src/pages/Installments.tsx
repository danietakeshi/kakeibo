import { useEffect, useState } from "react";
import type { Lookups } from "../App";
import { api, currentMonth, money, monthLabel, parseMoney, type InstallmentPlan } from "../api";

const KIND: Record<string, string> = {
  card_purchase: "Compra parcelada",
  loan: "Empréstimo",
  financing: "Financiamento",
  other: "Outro",
};

export function Installments({ ctx }: { ctx: Lookups }) {
  const [plans, setPlans] = useState<InstallmentPlan[]>([]);
  const [showDone, setShowDone] = useState(false);
  const [form, setForm] = useState({ account_id: "", description: "", kind: "loan", total: "", amount: "", start: currentMonth() });
  const [error, setError] = useState<string | null>(null);

  const load = () => api.installments().then(setPlans).catch((e) => setError(e.message));
  useEffect(() => {
    load();
  }, []);

  const active = plans.filter((p) => p.remaining_installments > 0);
  const visible = showDone ? plans : active;
  const totalDebt = active.reduce((s, p) => s + p.remaining_amount_cents, 0);
  const monthly = active.reduce((s, p) => s + p.installment_amount_cents, 0);

  const create = async () => {
    const amount = parseMoney(form.amount);
    if (!form.account_id || !form.description || !Number(form.total) || !amount) {
      setError("Preencha conta, descrição, nº de parcelas e valor.");
      return;
    }
    try {
      await api.createInstallment({
        account_id: Number(form.account_id),
        description: form.description,
        kind: form.kind,
        total_installments: Number(form.total),
        installment_amount_cents: amount,
        start_month: form.start,
      });
      setForm({ ...form, description: "", total: "", amount: "" });
      setError(null);
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <section>
      <div className="toolbar">
        <h1>Parcelamentos</h1>
        <label className="check">
          <input type="checkbox" checked={showDone} onChange={(e) => setShowDone(e.target.checked)} /> mostrar quitados
        </label>
      </div>
      <div className="tiles">
        <div className="tile">
          <div className="tile-label">Saldo devedor em parcelas</div>
          <div className="tile-value">{money(totalDebt)}</div>
        </div>
        <div className="tile">
          <div className="tile-label">Comprometido por mês</div>
          <div className="tile-value">{money(monthly)}</div>
        </div>
        <div className="tile">
          <div className="tile-label">Parcelamentos ativos</div>
          <div className="tile-value">{active.length}</div>
        </div>
      </div>
      <p className="muted small">
        Parcelas são detectadas sozinhas pela descrição (“PARC 03/10”, “PARCELA 12 DE 48”). O saldo considera a última parcela
        que apareceu num extrato.
      </p>
      {error && <div className="alert error">{error}</div>}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Descrição</th>
              <th>Tipo</th>
              <th>Conta</th>
              <th className="num">Parcela</th>
              <th>Progresso</th>
              <th>Termina</th>
              <th className="num">Saldo devedor</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((p) => (
              <tr key={p.id}>
                <td>{p.description}</td>
                <td className="small">{KIND[p.kind] ?? p.kind}</td>
                <td className="small muted">{p.account_name}</td>
                <td className="num">{money(p.installment_amount_cents)}</td>
                <td>
                  <div className="progress" title={`${p.paid_installments} de ${p.total_installments}`}>
                    <div style={{ width: `${(p.paid_installments / p.total_installments) * 100}%` }} />
                  </div>
                  <span className="small muted">
                    {p.paid_installments}/{p.total_installments}
                  </span>
                </td>
                <td className="small">{p.end_month ? monthLabel(p.end_month) : "—"}</td>
                <td className="num">{money(p.remaining_amount_cents)}</td>
              </tr>
            ))}
            {visible.length === 0 && (
              <tr>
                <td colSpan={7} className="muted center">
                  Nenhum parcelamento {showDone ? "" : "ativo"}.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      <div className="card form">
        <h2>Cadastrar financiamento ou empréstimo</h2>
        <div className="form-grid">
          <label>
            Conta onde é debitado
            <select value={form.account_id} onChange={(e) => setForm({ ...form, account_id: e.target.value })}>
              <option value="">— escolha —</option>
              {ctx.accounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Descrição
            <input value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} placeholder="ex.: Financiamento carro" />
          </label>
          <label>
            Tipo
            <select value={form.kind} onChange={(e) => setForm({ ...form, kind: e.target.value })}>
              {Object.entries(KIND).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
          <label>
            Nº de parcelas
            <input type="number" min={1} value={form.total} onChange={(e) => setForm({ ...form, total: e.target.value })} />
          </label>
          <label>
            Valor da parcela
            <input inputMode="decimal" value={form.amount} onChange={(e) => setForm({ ...form, amount: e.target.value })} placeholder="850,00" />
          </label>
          <label>
            Mês da 1ª parcela
            <input type="month" value={form.start} onChange={(e) => setForm({ ...form, start: e.target.value })} />
          </label>
        </div>
        <div className="actions">
          <button className="primary" onClick={create}>
            Cadastrar
          </button>
        </div>
      </div>
    </section>
  );
}
