import { useCallback, useEffect, useState } from "react";
import { api, type Account, type Category, type CostCenter } from "./api";
import { Dashboard } from "./pages/Dashboard";
import { Transactions } from "./pages/Transactions";
import { Rules } from "./pages/Rules";
import { Import } from "./pages/Import";
import { Settings } from "./pages/Settings";
import { Installments } from "./pages/Installments";

export type Lookups = {
  accounts: Account[];
  categories: Category[];
  costCenters: CostCenter[];
  reload: () => Promise<void>;
};

const PAGES = [
  ["painel", "Painel"],
  ["transacoes", "Transações"],
  ["regras", "Regras"],
  ["parcelamentos", "Parcelamentos"],
  ["importar", "Importar"],
  ["cadastros", "Cadastros"],
] as const;
type Page = (typeof PAGES)[number][0];

const pageFromHash = (): Page => {
  const h = location.hash.replace("#", "").split("?")[0];
  return (PAGES.find(([k]) => k === h)?.[0] ?? "painel") as Page;
};

export function App() {
  const [page, setPage] = useState<Page>(pageFromHash);
  const [hash, setHash] = useState(location.hash);
  const [lookups, setLookups] = useState<Omit<Lookups, "reload">>({ accounts: [], categories: [], costCenters: [] });
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const [accounts, categories, costCenters] = await Promise.all([api.accounts(), api.categories(), api.costCenters()]);
      setLookups({ accounts, categories, costCenters });
      setError(null);
    } catch (e) {
      setError(`Não consegui falar com o servidor: ${(e as Error).message}`);
    }
  }, []);

  useEffect(() => {
    reload();
    const onHash = () => {
      setPage(pageFromHash());
      setHash(location.hash);
    };
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, [reload]);

  const ctx: Lookups = { ...lookups, reload };

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <span className="logo">家</span> Kakeibo
        </div>
        <nav>
          {PAGES.map(([key, label]) => (
            <a key={key} href={`#${key}`} className={page === key ? "active" : ""}>
              {label}
            </a>
          ))}
        </nav>
      </header>
      <main>
        {error && <div className="alert error">{error}</div>}
        {page === "painel" && <Dashboard ctx={ctx} />}
        {page === "transacoes" && <Transactions key={hash} ctx={ctx} />}
        {page === "regras" && <Rules ctx={ctx} />}
        {page === "parcelamentos" && <Installments ctx={ctx} />}
        {page === "importar" && <Import ctx={ctx} />}
        {page === "cadastros" && <Settings ctx={ctx} />}
      </main>
    </div>
  );
}
