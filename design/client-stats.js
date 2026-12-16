// Tab Cijfers op de klantpagina: kerncijfers en drie rustige grafieken, berekend uit DOCS en PAYS van client-detail.html.
// In de echte app levert de server deze cijfers; hier rekent de pagina ze zelf uit de voorbeelddata.
(function () {
  const panel = document.getElementById("stats");
  if (!panel) return;
  const invoices = DOCS.filter(isInvoice);
  const quotes = DOCS.filter((d) => d.kind === "Offerte");
  const years = [...new Set(invoices.map((d) => +d.date.slice(0, 4)))].sort();
  const sum = (a, f) => a.reduce((s, x) => s + f(x), 0);
  const perYear = years.map((y) => ({ y, total: sum(invoices.filter((d) => +d.date.slice(0, 4) === y), (d) => d.amount) }));
  const paid = invoices.filter((d) => d.paid);
  const recent = paid.filter((d) => d.date >= `${THIS_YEAR - 3}-01-01`);
  const avgDays = Math.round(sum(recent, (d) => dnum(d.paid) - dnum(d.date)) / Math.max(1, recent.length));
  const onTime = (a) => a.filter((d) => d.paid <= d.due).length;
  const openAmt = sum(invoices, (d) => d.open), late = invoices.filter((d) => d.status === "Te laat");
  const decided = quotes.filter((d) => ["Geaccepteerd", "Afgewezen", "Verlopen"].includes(d.status));
  const accepted = decided.filter((d) => d.status === "Geaccepteerd").length;
  const firstDoc = DOCS.reduce((m, d) => (d.date < m ? d.date : m), TODAY);
  const lastFull = perYear.filter((p) => p.y < THIS_YEAR).slice(-1)[0];
  const prevFull = perYear.filter((p) => p.y < THIS_YEAR).slice(-2)[0];
  const growth = lastFull && prevFull && prevFull.total ? Math.round(((lastFull.total - prevFull.total) / prevFull.total) * 100) : null;
  const short = (n) => n >= 1000 ? `€ ${Math.round(n / 1000).toLocaleString("nl-NL")}k` : eur(n);

  const tile = (label, value, sub, tone = "") => `<div class="rounded-md border border-slate-200 px-4 py-3.5">
      <div class="text-[0.8125rem] text-slate-500">${label}</div>
      <div class="mt-1 text-[1.5rem] font-semibold tracking-tight tabular-nums ${tone || "text-slate-900"}">${value}</div>
      <div class="mt-0.5 text-[0.8125rem] text-slate-500">${sub}</div>
    </div>`;
  const tiles = [
    tile("Gefactureerd in " + (lastFull ? lastFull.y : THIS_YEAR), eur(lastFull ? lastFull.total : 0),
      growth == null ? "&nbsp;" : `<span class="${growth >= 0 ? "text-emerald-700" : "text-rose-700"} font-medium">${growth >= 0 ? "▲" : "▼"} ${Math.abs(growth)}%</span> t.o.v. ${prevFull.y}`),
    tile("Openstaand", eur(openAmt), late.length ? `<span class="font-medium text-rose-700">${late.length} te laat</span>` : "Niets te laat", openAmt ? "text-slate-900" : "text-slate-400"),
    tile("Betaalt gemiddeld na", `${avgDays} dagen`, `${Math.round((onTime(recent) / Math.max(1, recent.length)) * 100)}% op tijd, laatste 3 jaar`),
    tile("Offertes geaccepteerd", `${Math.round((accepted / Math.max(1, decided.length)) * 100)}%`, `${accepted} van ${decided.length} beslist`),
    tile("Klant sinds", fmtDate(firstDoc).replace(/^\d+ /, ""), `${invoices.length} facturen, ${eur(sum(invoices, (d) => d.amount))}`),
  ].join("");

  // Grafiek 1: gefactureerd per jaar (één reeks, het lopende jaar als lichter "tot nu toe")
  const max1 = Math.max(...perYear.map((p) => p.total)) || 1;
  const yearBars = perYear.map((p) => {
    const h = Math.max(2, Math.round((p.total / max1) * 100)), cur = p.y === THIS_YEAR;
    const label = `${p.y}${cur ? " (tot nu)" : ""}: ${eur(p.total)}`;
    return `<li class="group relative flex h-full min-w-0 flex-1 flex-col items-center justify-end" data-tip="${esc(label)}" tabindex="0" aria-label="${esc(label)}">
        <span class="mb-1.5 text-[0.75rem] font-medium tabular-nums text-slate-600">${short(p.total)}</span>
        <span class="w-full max-w-[2.75rem] rounded-t ${cur ? "bg-indigo-200 group-hover:bg-indigo-300" : "bg-indigo-500 group-hover:bg-indigo-600"}" style="height:${h}%"></span>
        <span class="mt-2 text-[0.8125rem] tabular-nums ${cur ? "text-slate-400" : "text-slate-600"}">${p.y}</span>
      </li>`;
  }).join("");

  // Grafiek 2: betaalgedrag per jaar, 100%-balk op tijd / te laat
  const payRows = years.map((y) => {
    const a = paid.filter((d) => +d.date.slice(0, 4) === y);
    if (!a.length) return "";
    const ok = onTime(a), pct = Math.round((ok / a.length) * 100);
    const days = Math.round(sum(a, (d) => dnum(d.paid) - dnum(d.date)) / a.length);
    return `<li class="grid grid-cols-[3rem_minmax(0,1fr)_7.5rem] items-center gap-3 py-1.5" tabindex="0" data-tip="${y}: ${ok} van ${a.length} op tijd, gemiddeld ${days} dagen" aria-label="${y}: ${ok} van ${a.length} op tijd betaald">
        <span class="text-[0.8125rem] tabular-nums text-slate-600">${y}</span>
        <span class="flex h-2.5 gap-0.5 overflow-hidden rounded-full"><span class="rounded-l-full bg-emerald-500" style="width:${pct}%"></span>${pct < 100 ? `<span class="flex-1 rounded-r-full bg-amber-400"></span>` : ""}</span>
        <span class="text-right text-[0.8125rem] tabular-nums text-slate-500">${pct}% · ${days} dgn</span>
      </li>`;
  }).join("");

  // Grafiek 3: waar de omzet vandaan komt (top 5 omschrijvingen, alle jaren)
  const byDesc = {};
  invoices.forEach((d) => { byDesc[d.desc] = (byDesc[d.desc] || 0) + d.amount; });
  const top = Object.entries(byDesc).sort((a, b) => b[1] - a[1]).slice(0, 5), max3 = top.length ? top[0][1] : 1;
  const topRows = top.map(([k, v]) => `<li class="py-1.5" tabindex="0" data-tip="${esc(k)}: ${eur(v)}">
      <div class="flex items-baseline justify-between gap-3 text-[0.8125rem]"><span class="min-w-0 truncate text-slate-700">${esc(k)}</span><span class="shrink-0 tabular-nums text-slate-500">${short(v)}</span></div>
      <div class="mt-1 h-1.5 rounded-full bg-slate-100"><div class="h-1.5 rounded-full bg-indigo-400" style="width:${Math.max(2, Math.round((v / max3) * 100))}%"></div></div>
    </li>`).join("");

  // Offertes: hoe ze aflopen (geaccepteerd / afgewezen / verlopen), plus wat nu openstaat
  const qCount = (st) => quotes.filter((d) => d.status === st).length;
  const qParts = [["Geaccepteerd", "bg-emerald-500"], ["Afgewezen", "bg-rose-400"], ["Verlopen", "bg-slate-300"]].map(([st, c]) => [st, c, qCount(st)]);
  const qOpen = quotes.filter((d) => d.status === "Verstuurd");
  const qBody = `<div class="mt-4 flex h-2.5 gap-0.5 overflow-hidden rounded-full">${qParts.filter((p) => p[2]).map(([st, c, n]) => `<span class="${c}" style="width:${(n / Math.max(1, decided.length)) * 100}%" data-tip="${st}: ${n}"></span>`).join("")}</div>
    <dl class="mt-3 space-y-1.5 text-[0.8125rem]">${qParts.map(([st, c, n]) => `<div class="flex items-center gap-2"><span class="h-2 w-2 rounded-full ${c}"></span><dt class="text-slate-600">${st}</dt><dd class="ml-auto tabular-nums text-slate-900">${n}</dd></div>`).join("")}</dl>
    <p class="mt-3 border-t border-slate-100 pt-3 text-[0.8125rem] text-slate-500">${qOpen.length ? `Nu open: ${qOpen.map((d) => `<span class="tabular-nums text-slate-700">${esc(d.no)}</span> (${eur(d.amount)})`).join(", ")}` : "Geen offerte open"}</p>`;
  const card = (title, body, extra = "") => `<section class="min-w-0 rounded-md border border-slate-200 px-5 py-4 ${extra}"><h3 class="text-[0.9375rem] font-semibold text-slate-900">${title}</h3>${body}</section>`;
  panel.innerHTML = `
    <div class="grid grid-cols-2 gap-3 md:grid-cols-3 2xl:grid-cols-5">${tiles}</div>
    <div class="mt-3 grid grid-cols-1 gap-3 xl:grid-cols-3">
      ${card("Gefactureerd per jaar", `<p class="mt-0.5 text-[0.8125rem] text-slate-500">Incl. btw; ${THIS_YEAR} tot nu toe</p>
        <ol class="mt-4 flex h-44 items-end gap-3 border-b border-slate-200 pb-0" aria-label="Gefactureerd per jaar">${yearBars}</ol>
        <table class="sr-only"><caption>Gefactureerd per jaar</caption><tr><th>Jaar</th><th>Bedrag</th></tr>${perYear.map((p) => `<tr><td>${p.y}</td><td>${eur(p.total)}</td></tr>`).join("")}</table>`, "xl:col-span-2")}
      ${card("Betaalgedrag", `<div class="mt-1 flex gap-4 text-[0.75rem] text-slate-500"><span class="inline-flex items-center gap-1.5"><span class="h-2 w-2 rounded-full bg-emerald-500"></span>Op tijd</span><span class="inline-flex items-center gap-1.5"><span class="h-2 w-2 rounded-full bg-amber-400"></span>Te laat</span></div>
        <ul class="mt-3">${payRows}</ul>`)}
      ${card("Waar de omzet vandaan komt", `<p class="mt-0.5 text-[0.8125rem] text-slate-500">Top 5 omschrijvingen, alle jaren</p><ul class="mt-2">${topRows}</ul>`, "xl:col-span-2")}
      ${card("Offertes", qBody)}
    </div>
    <div id="stats-tip" role="status" class="pointer-events-none fixed z-50 hidden rounded-md bg-slate-900 px-2.5 py-1.5 text-[0.8125rem] tabular-nums text-white shadow-lg"></div>`;

  // Eén tooltip voor alle grafieken: volgt de muis, en verschijnt ook bij toetsenbordfocus
  const tip = document.getElementById("stats-tip");
  const show = (el, x, y) => { tip.textContent = el.dataset.tip; tip.classList.remove("hidden"); tip.style.left = x + 12 + "px"; tip.style.top = y - 36 + "px"; };
  panel.addEventListener("mousemove", (e) => { const el = e.target.closest("[data-tip]"); if (el) show(el, e.clientX, e.clientY); else tip.classList.add("hidden"); });
  panel.addEventListener("mouseleave", () => tip.classList.add("hidden"));
  panel.addEventListener("focusin", (e) => { const el = e.target.closest("[data-tip]"); if (!el) return; const r = el.getBoundingClientRect(); show(el, r.left + r.width / 2, r.top); });
  panel.addEventListener("focusout", () => tip.classList.add("hidden"));
})();
