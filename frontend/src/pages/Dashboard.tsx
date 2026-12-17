import { useEffect, useState } from "react";
import type { Lookups } from "../App";
import { api, latestMonth, money, monthLabel, shiftMonth, type MonthPoint, type Slice, type Summary } from "../api";

export function Dashboard({ ctx }: { ctx: Lookups }) {
  const [month, setMonth] = useState<string | null>(null);
  const [summary, setSummary] = useState<Summary | null>(null);
  const [series, setSeries] = useState<MonthPoint[]>([]);
  const [view, setView] = useState<"category" | "subcategory" | "cost_center">("category");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (month === null) {
      latestMonth().then(setMonth);
      return;
    }
    Promise.all([api.summary(month), api.months(month, 12)])
      .then(([s, m]) => {
        setSummary(s);
        setSeries(m);
        setError(null);
      })
      .catch((e) => setError(e.message));
  }, [month, ctx.categories]);

  if (month === null) return <section><h1>Painel</h1></section>;

  const slices =
    summary &&
    (view === "category"
      ? summary.expenses_by_category
      : view === "subcategory"
        ? summary.expenses_by_subcategory
        : summary.expenses_by_cost_center);

  return (
    <section>
      <div className="toolbar">
        <h1>Painel</h1>
        <div className="month-picker">
          <button onClick={() => setMonth(shiftMonth(month, -1))} aria-label="Mês anterior">
            ‹
          </button>
          <input type="month" value={month} onChange={(e) => e.target.value && setMonth(e.target.value)} />
          <button onClick={() => setMonth(shiftMonth(month, 1))} aria-label="Próximo mês">
            ›
          </button>
        </div>
      </div>
      {error && <div className="alert error">{error}</div>}
      {ctx.accounts.length === 0 && (
        <div className="alert">
          Nenhuma conta ainda. Comece em <a href="#importar">Importar</a> com um extrato OFX.
        </div>
      )}
      {summary && (
        <>
          <div className="tiles">
            <Tile label="Receitas" value={summary.income_cents} />
            <Tile label="Despesas" value={summary.expense_cents} />
            <Tile label="Saldo do mês" value={summary.balance_cents} signed />
            <a className="tile link" href={`#transacoes?month=${month}&classified_by=none`}>
              <div className="tile-label">Sem categoria</div>
              <div className="tile-value">{summary.unclassified_count}</div>
              <div className="tile-sub">{money(summary.unclassified_cents)} para classificar</div>
            </a>
          </div>
          {summary.transfer_cents > 0 && (
            <p className="muted small">
              {money(summary.transfer_cents)} em transferências e pagamentos de fatura ficaram fora de receitas e despesas.
            </p>
          )}

          <div className="grid2">
            <div className="card">
              <div className="card-head">
                <h2>Despesas do mês</h2>
                <div className="seg">
                  {(
                    [
                      ["category", "Categoria"],
                      ["subcategory", "Subcategoria"],
                      ["cost_center", "Centro de custo"],
                    ] as const
                  ).map(([k, l]) => (
                    <button key={k} className={view === k ? "on" : ""} onClick={() => setView(k)}>
                      {l}
                    </button>
                  ))}
                </div>
              </div>
              <BarList slices={slices ?? []} total={summary.expense_cents} month={month} view={view} />
            </div>
            <div className="card">
              <div className="card-head">
                <h2>Últimos 12 meses</h2>
              </div>
              <MonthChart points={series} onPick={setMonth} selected={month} />
            </div>
          </div>
        </>
      )}
    </section>
  );
}

function Tile({ label, value, signed }: { label: string; value: number; signed?: boolean }) {
  return (
    <div className="tile">
      <div className="tile-label">{label}</div>
      <div className={`tile-value ${signed ? (value < 0 ? "neg" : "pos") : ""}`}>{money(value)}</div>
    </div>
  );
}

/** Barras horizontais de uma série só (sem legenda: o rótulo está na barra). */
function BarList({ slices, total, month, view }: { slices: Slice[]; total: number; month: string; view: string }) {
  if (slices.length === 0) return <p className="muted">Nenhuma despesa neste mês.</p>;
  const max = Math.max(...slices.map((s) => s.total_cents), 1);
  const filterKey = view === "cost_center" ? "cost_center_id" : "category_id";
  return (
    <ul className="barlist">
      {slices.map((s) => {
        const href =
          s.id === null
            ? `#transacoes?month=${month}&classified_by=none`
            : view === "category"
              ? `#transacoes?month=${month}`
              : `#transacoes?month=${month}&${filterKey}=${s.id}`;
        return (
          <li key={`${s.id}-${s.name}`} title={`${s.name}: ${money(s.total_cents)} em ${s.count} lançamento(s)`}>
            <a href={href}>
              <div className="bar-row">
                <span className={`bar-name ${s.id === null ? "muted" : ""}`}>{s.name}</span>
                <span className="bar-value">
                  {money(s.total_cents)}
                  <span className="muted small"> {total > 0 ? Math.round((s.total_cents / total) * 100) : 0}%</span>
                </span>
              </div>
              <div className="bar-track">
                <div
                  className={`bar-fill ${s.id === null ? "unclassified" : ""}`}
                  style={{ width: `${Math.max(0, (s.total_cents / max) * 100)}%` }}
                />
              </div>
            </a>
          </li>
        );
      })}
    </ul>
  );
}

/** Rótulo curto do eixo: "jan", com o ano em janeiro e no primeiro mês. */
const tick = (m: string, i: number) => {
  const [y, mm] = m.split("-");
  const name = new Date(Number(y), Number(mm) - 1, 1).toLocaleDateString("pt-BR", { month: "short" }).replace(".", "");
  return i === 0 || mm === "01" ? `${name}/${y.slice(2)}` : name;
};

/** Colunas agrupadas receitas x despesas, com tooltip e tabela. */
function MonthChart({ points, onPick, selected }: { points: MonthPoint[]; onPick: (m: string) => void; selected: string }) {
  const [hover, setHover] = useState<number | null>(null);
  const W = 560,
    H = 220,
    pad = { l: 8, r: 8, t: 12, b: 26 };
  const max = Math.max(...points.flatMap((p) => [p.income_cents, p.expense_cents]), 1);
  const slot = (W - pad.l - pad.r) / Math.max(points.length, 1);
  const bw = Math.min(14, slot / 3);
  const y = (v: number) => pad.t + (H - pad.t - pad.b) * (1 - v / max);
  const base = H - pad.b;
  const bar = (x: number, v: number, cls: string) => {
    const top = y(v);
    const h = base - top;
    if (h <= 0) return null;
    const r = Math.min(4, h, bw / 2);
    // Cantos arredondados só no topo; base reta no eixo.
    return (
      <path
        className={cls}
        d={`M${x},${base} V${top + r} Q${x},${top} ${x + r},${top} H${x + bw - r} Q${x + bw},${top} ${x + bw},${top + r} V${base} Z`}
      />
    );
  };
  const hp = hover !== null ? points[hover] : null;
  return (
    <div className="chart">
      <div className="legend">
        <span>
          <i className="sw income" /> Receitas
        </span>
        <span>
          <i className="sw expense" /> Despesas
        </span>
      </div>
      <div className="chart-wrap">
        <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label="Receitas e despesas por mês" onMouseLeave={() => setHover(null)}>
          <line x1={pad.l} x2={W - pad.r} y1={base} y2={base} className="axis" />
          {points.map((p, i) => {
            const cx = pad.l + slot * i + slot / 2;
            return (
              <g key={p.month} onMouseEnter={() => setHover(i)} onClick={() => onPick(p.month)} className="col">
                <rect x={cx - slot / 2} y={pad.t} width={slot} height={base - pad.t} className={`hit ${p.month === selected ? "sel" : ""}`} />
                {bar(cx - bw - 1, p.income_cents, "income")}
                {bar(cx + 1, p.expense_cents, "expense")}
                <text x={cx} y={H - 8} textAnchor="middle" className="tick">
                  {tick(p.month, i)}
                </text>
              </g>
            );
          })}
        </svg>
        {hp && hover !== null && (
          <div className="tooltip" style={{ left: `${((pad.l + slot * hover + slot / 2) / W) * 100}%` }}>
            <strong>{monthLabel(hp.month)}</strong>
            <div>
              <i className="sw income" /> Receitas {money(hp.income_cents)}
            </div>
            <div>
              <i className="sw expense" /> Despesas {money(hp.expense_cents)}
            </div>
            <div className="muted">Saldo {money(hp.income_cents - hp.expense_cents)}</div>
          </div>
        )}
      </div>
      <details>
        <summary className="muted small">Ver tabela</summary>
        <table className="table compact">
          <thead>
            <tr>
              <th>Mês</th>
              <th className="num">Receitas</th>
              <th className="num">Despesas</th>
              <th className="num">Saldo</th>
            </tr>
          </thead>
          <tbody>
            {points.map((p) => (
              <tr key={p.month}>
                <td>{monthLabel(p.month)}</td>
                <td className="num">{money(p.income_cents)}</td>
                <td className="num">{money(p.expense_cents)}</td>
                <td className="num">{money(p.income_cents - p.expense_cents)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </div>
  );
}
