import { useState } from "react";
import type { Lookups } from "../App";
import { api, money } from "../api";

const KIND_LABEL: Record<string, string> = {
  checking: "Conta corrente",
  savings: "Poupança",
  credit_card: "Cartão de crédito",
  investment: "Investimentos",
  loan: "Empréstimo",
};

export function Settings({ ctx }: { ctx: Lookups }) {
  const [error, setError] = useState<string | null>(null);
  const run = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
      setError(null);
      await ctx.reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };
  const rename = (current: string, fn: (name: string) => Promise<unknown>) => {
    const name = prompt("Novo nome", current);
    if (name && name.trim() && name !== current) run(() => fn(name.trim()));
  };

  const [newCat, setNewCat] = useState({ name: "", parent: "", kind: "expense" });
  const [newCc, setNewCc] = useState("");
  const roots = ctx.categories.filter((c) => c.parent_id === null);

  return (
    <section>
      <h1>Cadastros</h1>
      {error && <div className="alert error">{error}</div>}
      <div className="grid2">
        <div className="card">
          <h2>Categorias</h2>
          <ul className="tree">
            {roots.map((r) => (
              <li key={r.id}>
                <span>
                  {r.name}
                  {r.kind !== "expense" && <span className="badge">{r.kind === "income" ? "receita" : "transferência"}</span>}
                </span>
                <span className="row-actions">
                  <button className="link" onClick={() => rename(r.name, (n) => api.renameCategory(r.id, n))}>
                    renomear
                  </button>
                  <button
                    className="link danger"
                    onClick={() => confirm(`Apagar a categoria "${r.name}"?`) && run(() => api.deleteCategory(r.id))}
                  >
                    apagar
                  </button>
                </span>
                <ul>
                  {ctx.categories
                    .filter((c) => c.parent_id === r.id)
                    .map((c) => (
                      <li key={c.id}>
                        <span>{c.name}</span>
                        <span className="row-actions">
                          <button className="link" onClick={() => rename(c.name, (n) => api.renameCategory(c.id, n))}>
                            renomear
                          </button>
                          <button
                            className="link danger"
                            onClick={() => confirm(`Apagar a subcategoria "${c.name}"?`) && run(() => api.deleteCategory(c.id))}
                          >
                            apagar
                          </button>
                        </span>
                      </li>
                    ))}
                </ul>
              </li>
            ))}
          </ul>
          <div className="inline">
            <input placeholder="Nova categoria" value={newCat.name} onChange={(e) => setNewCat({ ...newCat, name: e.target.value })} />
            <select value={newCat.parent} onChange={(e) => setNewCat({ ...newCat, parent: e.target.value })}>
              <option value="">(principal)</option>
              {roots.map((r) => (
                <option key={r.id} value={r.id}>
                  dentro de {r.name}
                </option>
              ))}
            </select>
            {!newCat.parent && (
              <select value={newCat.kind} onChange={(e) => setNewCat({ ...newCat, kind: e.target.value })}>
                <option value="expense">despesa</option>
                <option value="income">receita</option>
                <option value="transfer">transferência</option>
              </select>
            )}
            <button
              className="primary"
              disabled={!newCat.name.trim()}
              onClick={() =>
                run(async () => {
                  const parent = newCat.parent ? Number(newCat.parent) : null;
                  const kind = parent ? (ctx.categories.find((c) => c.id === parent)?.kind ?? "expense") : newCat.kind;
                  await api.createCategory(newCat.name.trim(), parent, kind);
                  setNewCat({ ...newCat, name: "" });
                })
              }
            >
              Adicionar
            </button>
          </div>
        </div>

        <div>
          <div className="card">
            <h2>Centros de custo</h2>
            <p className="muted small">Para quem ou para quê foi o gasto: Pessoal, Casa, Filhos, Empresa…</p>
            <ul className="tree">
              {ctx.costCenters.map((c) => (
                <li key={c.id}>
                  <span>{c.name}</span>
                  <span className="row-actions">
                    <button className="link" onClick={() => rename(c.name, (n) => api.renameCostCenter(c.id, n))}>
                      renomear
                    </button>
                    <button
                      className="link danger"
                      onClick={() => confirm(`Apagar o centro de custo "${c.name}"?`) && run(() => api.deleteCostCenter(c.id))}
                    >
                      apagar
                    </button>
                  </span>
                </li>
              ))}
              {ctx.costCenters.length === 0 && <li className="muted">Nenhum ainda.</li>}
            </ul>
            <div className="inline">
              <input placeholder="Novo centro de custo" value={newCc} onChange={(e) => setNewCc(e.target.value)} />
              <button
                className="primary"
                disabled={!newCc.trim()}
                onClick={() =>
                  run(async () => {
                    await api.createCostCenter(newCc.trim());
                    setNewCc("");
                  })
                }
              >
                Adicionar
              </button>
            </div>
          </div>

          <div className="card">
            <h2>Contas</h2>
            <table className="table compact">
              <tbody>
                {ctx.accounts.map((a) => (
                  <tr key={a.id}>
                    <td>
                      {a.name}
                      <div className="small muted">
                        {KIND_LABEL[a.kind]} · {a.transaction_count} lançamento(s)
                      </div>
                    </td>
                    <td className="num">{money(a.balance_cents)}</td>
                    <td>
                      <button className="link" onClick={() => rename(a.name, (n) => api.renameAccount(a.id, n))}>
                        renomear
                      </button>
                    </td>
                  </tr>
                ))}
                {ctx.accounts.length === 0 && (
                  <tr>
                    <td className="muted">Importe um OFX para criar as contas.</td>
                  </tr>
                )}
              </tbody>
            </table>
            <p className="muted small">O valor ao lado é a soma dos lançamentos importados, não o saldo do banco.</p>
          </div>
        </div>
      </div>
    </section>
  );
}
