import { useState } from "react";
import type { Lookups } from "../App";
import { api, fmtDate, money } from "../api";

export function Import({ ctx }: { ctx: Lookups }) {
  const [ofxFiles, setOfxFiles] = useState<File[]>([]);
  const [ofxResult, setOfxResult] = useState<string[] | null>(null);
  const [pdf, setPdf] = useState<File | null>(null);
  const [cardId, setCardId] = useState<string>("");
  const [cardName, setCardName] = useState("");
  const [due, setDue] = useState("");
  const [password, setPassword] = useState("");
  const [pdfResult, setPdfResult] = useState<Awaited<ReturnType<typeof api.importCardPdf>> | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cards = ctx.accounts.filter((a) => a.kind === "credit_card");

  const sendOfx = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await api.importOfx(ofxFiles);
      setOfxResult(
        res.map(
          (r, i) =>
            `${ofxFiles[i]?.name}: ${r.inserted} nova(s), ${r.skipped_duplicates} já existiam, ${r.auto_classified} classificada(s) por regra` +
            (r.statements.some((s) => s.account_created)
              ? ` · conta criada: ${r.statements.filter((s) => s.account_created).map((s) => s.account_name).join(", ")}`
              : ""),
        ),
      );
      setOfxFiles([]);
      await ctx.reload();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const sendPdf = async () => {
    if (!pdf) return;
    setBusy(true);
    setError(null);
    try {
      const r = await api.importCardPdf(pdf, {
        account_id: cardId && cardId !== "new" ? Number(cardId) : undefined,
        card_name: cardId === "new" || !cardId ? cardName : undefined,
        due_date: due || undefined,
        password: password || undefined,
      });
      setPdfResult(r);
      setPdf(null);
      await ctx.reload();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section>
      <h1>Importar</h1>
      {error && <div className="alert error">{error}</div>}
      <div className="grid2">
        <div className="card">
          <h2>Extratos OFX</h2>
          <p className="muted">
            Baixe o extrato em OFX no internet banking (Itaú, Bradesco, BTG…). A conta é criada sozinha e importar o mesmo
            período de novo não duplica nada.
          </p>
          <input type="file" accept=".ofx,.OFX" multiple onChange={(e) => setOfxFiles([...(e.target.files ?? [])])} />
          <div className="actions">
            <button className="primary" disabled={busy || ofxFiles.length === 0} onClick={sendOfx}>
              Importar {ofxFiles.length > 1 ? `${ofxFiles.length} arquivos` : ""}
            </button>
          </div>
          {ofxResult && (
            <div className="alert ok">
              {ofxResult.map((l) => (
                <div key={l}>{l}</div>
              ))}
              <div>
                <a href="#transacoes?month=">Ver todas as transações →</a> ·{" "}
                <a href="#transacoes?month=&classified_by=none">Classificar o que ficou sem categoria →</a>
              </div>
            </div>
          )}
        </div>

        <div className="card">
          <h2>Fatura do cartão em PDF</h2>
          <p className="muted">
            Use o PDF original baixado do app ou do site do banco (um PDF gerado por “Imprimir como PDF” não tem texto
            para ler). Traz os lançamentos detalhados da fatura. Itens que já vieram pelo OFX do cartão não são duplicados, e o
            pagamento da fatura na conta corrente é marcado como “Pagamento de fatura”.
          </p>
          <input type="file" accept="application/pdf,.pdf" onChange={(e) => setPdf(e.target.files?.[0] ?? null)} />
          <div className="form-grid">
            <label>
              Cartão
              <select value={cardId} onChange={(e) => setCardId(e.target.value)}>
                <option value="">— escolha —</option>
                {cards.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
                <option value="new">+ novo cartão…</option>
              </select>
            </label>
            {(cardId === "new" || (cardId === "" && cards.length === 0)) && (
              <label>
                Nome do novo cartão
                <input value={cardName} onChange={(e) => setCardName(e.target.value)} placeholder="ex.: Itaú Personnalité Visa" />
              </label>
            )}
            <label>
              Senha do PDF (se o banco protegeu)
              <input type="password" autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="ex.: 5 primeiros dígitos do CPF" />
            </label>
            <label>
              Vencimento (se não for lido do PDF)
              <input type="date" value={due} onChange={(e) => setDue(e.target.value)} />
            </label>
          </div>
          <div className="actions">
            <button className="primary" disabled={busy || !pdf || (!cardId && !cardName) || (cardId === "new" && !cardName)} onClick={sendPdf}>
              Importar fatura
            </button>
          </div>
          {pdfResult && (
            <div className={`alert ${pdfResult.difference_cents === 0 ? "ok" : "warn"}`}>
              <div>
                <strong>{pdfResult.account_name}</strong> · vencimento {fmtDate(pdfResult.due_date)} · total {money(pdfResult.total_cents)}
              </div>
              <div>
                {pdfResult.items_found} lançamento(s) lidos: {pdfResult.inserted} novo(s), {pdfResult.already_present} já existiam,{" "}
                {pdfResult.auto_classified} classificado(s) por regra.
              </div>
              {pdfResult.difference_cents !== 0 && (
                <div>
                  A soma lida ({money(pdfResult.items_total_cents)}) difere do total impresso em {money(pdfResult.difference_cents)}. Pode
                  haver lançamentos que o leitor não reconheceu (IOF, encargos, compras internacionais).
                </div>
              )}
              <div>
                {pdfResult.payment_transaction_id
                  ? "Pagamento encontrado na conta corrente e marcado como “Pagamento de fatura”."
                  : "Pagamento da fatura ainda não encontrado na conta corrente (importe o OFX do mês do vencimento)."}
              </div>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
