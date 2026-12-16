// Tab Cijfers op de klantpagina, ingericht naar het onderzoek "Klantcijfers en klantinteracties":
// eerst wat de klant nog moet betalen en hoe oud dat is, dan betaalgedrag t.o.v. de afgesproken termijn, omzet (laatste 12 maanden) met
// het aandeel in je eigen omzet, offertes en de laatste betaling. Elke tegel klikt door naar de documenten of betalingen eronder.
// Acties: rekeningoverzicht, één herinnering voor alle te late facturen, exporteren. Een voorstel van de assistent wordt pas
// uitgevoerd na Accepteren. In de echte app levert de server deze cijfers; hier rekent de pagina ze uit de voorbeelddata.
(function () {
  const panel = document.getElementById("stats");
  if (!panel) return;
  // Demo: je eigen omzet over de laatste 12 maanden (voor "aandeel in je omzet"); in de app komt dit uit je administratie
  const ORG_REVENUE_12M = 182000;
  const MIN_PAID = 3; // minder betaalde facturen: geen betaalgedrag of voorspelling, maar uitleg
  const invoices = DOCS.filter(isInvoice);
  const quotes = DOCS.filter((d) => d.kind === "Offerte");
  const sum = (a, f) => a.reduce((s, x) => s + f(x), 0);
  const today = dnum(TODAY);
  const short = (n) => (n >= 1000 ? `€ ${Math.round(n / 1000).toLocaleString("nl-NL")}k` : eur(n));
  const pct = (a, b) => Math.round((a / Math.max(1, b)) * 100);
  const BTN = "inline-flex h-9 items-center gap-1.5 rounded-md border border-slate-200 bg-white px-3 text-[0.875rem] font-medium text-slate-700 hover:border-slate-300 hover:bg-slate-50 hover:text-slate-900 focus:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500/30";

  // Openstaand en ouderdom (dagen na de vervaldatum)
  const open = invoices.filter((d) => d.open > 0);
  const openAmt = sum(open, (d) => d.open);
  const late = open.filter((d) => d.due && dnum(d.due) < today);
  const BUCKETS = [["Niet vervallen", 0, 0, "bg-slate-300"], ["1–30", 1, 30, "bg-amber-300"], ["31–60", 31, 60, "bg-amber-500"], ["61–90", 61, 90, "bg-rose-400"], ["90+", 91, 1e9, "bg-rose-600"]];
  const daysLate = (d) => Math.max(0, today - dnum(d.due));
  const aging = BUCKETS.map(([label, lo, hi, c]) => [label, c, sum(open.filter((d) => { const x = daysLate(d); return lo === 0 ? x === 0 : x >= lo && x <= hi; }), (d) => d.open)]);
  const oldest = late.reduce((m, d) => Math.max(m, daysLate(d)), 0);

  // Betaalgedrag: dagen na de vervaldatum, gewogen naar bedrag (negatief = eerder dan afgesproken), laatste 3 jaar
  const paid = invoices.filter((d) => d.paid).sort((a, b) => (a.paid < b.paid ? -1 : 1));
  const dbt = (a) => (a.length ? Math.round(sum(a, (d) => d.amount * (dnum(d.paid) - dnum(d.due))) / sum(a, (d) => d.amount)) : 0);
  const recent = paid.filter((d) => d.date >= `${THIS_YEAR - 3}-01-01`);
  const nowDbt = dbt(paid.slice(-12)), prevDbt = dbt(paid.slice(-24, -12));
  const trend = paid.length >= 24 ? nowDbt - prevDbt : null;
  const dagen = (n) => `${n} ${n === 1 ? "dag" : "dagen"}`;
  const lateWord = (n) => (n > 0 ? `${dagen(n)} te laat` : n < 0 ? `${dagen(-n)} te vroeg` : "precies op tijd");

  // Omzet: laatste 12 maanden tegenover de 12 maanden daarvoor, en het aandeel in je eigen omzet
  const inWindow = (from, to) => sum(invoices.filter((d) => dnum(d.date) > today - to && dnum(d.date) <= today - from), (d) => d.amount);
  const rev12 = inWindow(0, 365), revPrev = inWindow(365, 730);
  const growth = revPrev ? Math.round(((rev12 - revPrev) / revPrev) * 100) : null;
  const share = pct(rev12, ORG_REVENUE_12M);

  // Offertes: gewonnen / (gewonnen + verloren); verlopen telt als verloren
  const decided = quotes.filter((d) => ["Geaccepteerd", "Afgewezen", "Verlopen"].includes(d.status));
  const won = decided.filter((d) => d.status === "Geaccepteerd").length;
  const qOpen = quotes.filter((d) => d.status === "Verstuurd");
  const lastPay = PAYS.reduce((m, p) => (!m || p.date > m.date ? p : m), null);

  const sub = (t) => `<div class="mt-1 text-[0.8125rem] text-slate-500">${t}</div>`;
  const tile = (go, label, value, body, tone = "text-slate-900") => `<button type="button" data-go="${go}" class="group flex min-w-0 flex-col rounded-md border border-slate-200 px-4 py-3.5 text-left hover:border-slate-300 hover:bg-slate-50/60 focus:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500/30">
      <span class="flex w-full items-center justify-between text-[0.8125rem] text-slate-500">${label}<span class="text-slate-300 group-hover:text-slate-500" aria-hidden="true">→</span></span>
      <span class="mt-1 text-[1.5rem] font-semibold tracking-tight tabular-nums ${tone}">${value}</span>${body}</button>`;
  const agingBar = openAmt ? `<span class="mt-2.5 flex h-2 w-full gap-0.5 overflow-hidden rounded-full">${aging.filter((a) => a[2]).map(([l, c, v]) => `<span class="${c}" style="width:${(v / openAmt) * 100}%" data-tip="${l === "Niet vervallen" ? l : l + " dagen te laat"}: ${eur(v)}"></span>`).join("")}</span>` : "";
  const arrow = trend == null || trend === 0 ? "" : `<span class="font-medium ${trend > 0 ? "text-rose-700" : "text-emerald-700"}">${trend > 0 ? "▲ trager" : "▼ sneller"} (${Math.abs(trend)} dgn)</span> · `;
  const tiles = [
    tile("open", "Openstaand", eur(openAmt), agingBar + sub(late.length ? `<span class="font-medium text-rose-700">${late.length} te laat</span> · oudste ${dagen(oldest)}` : open.length ? "Nog niets vervallen" : "Alles betaald"), openAmt ? "text-slate-900" : "text-slate-400"),
    recent.length >= MIN_PAID
      ? tile("betalingen", "Betaalt gemiddeld", lateWord(dbt(recent)), sub(`${arrow}${recent.length} facturen, ${pct(recent.filter((d) => d.paid <= d.due).length, recent.length)}% op tijd`), dbt(recent) > 7 ? "text-rose-700" : "text-slate-900")
      : tile("betalingen", "Betaalgedrag", "Nog te weinig", sub(`Pas na ${MIN_PAID} betaalde facturen`), "text-slate-400"),
    tile("alle", "Omzet laatste 12 maanden", eur(rev12), sub(`${growth == null ? "" : `<span class="font-medium ${growth >= 0 ? "text-emerald-700" : "text-rose-700"}">${growth >= 0 ? "▲" : "▼"} ${Math.abs(growth)}%</span> t.o.v. de 12 maanden ervoor · `}${share >= 10 ? `<span class="font-medium text-amber-700" title="Signaal voor de continuïteit, geen oordeel over zelfstandigheid">${share}% van je omzet</span>` : `${share}% van je omzet`}`)),
    tile("offertes", "Offertes gewonnen", decided.length ? `${pct(won, decided.length)}%` : "—", sub(`${won} van ${decided.length}${qOpen.length ? ` · ${qOpen.length} open (${eur(sum(qOpen, (d) => d.amount))})` : ""}`)),
    tile("betalingen", "Laatste betaling", lastPay ? fmtDate(lastPay.date) : "—", sub(lastPay ? `${eur(lastPay.amount)} · ${esc(lastPay.inv)}${lastPay.partial ? " (deel)" : ""}` : "Nog niets ontvangen")),
  ].join("");

  // Voorstel van de assistent: alleen met genoeg historie; label, reden, en de gebruiker beslist
  const expected = late.length && recent.length >= MIN_PAID ? late.map((d) => ({ d, at: iso(Math.max(today + 1, dnum(d.due) + Math.max(dbt(recent), 0) + 7)) })) : [];
  const proposal = recent.length >= MIN_PAID && dbt(recent) > 0
    ? { title: "Herinner eerder: 3 dagen na de vervaldatum", why: `Deze klant betaalt gemiddeld ${lateWord(dbt(recent))} over ${recent.length} facturen; de eerste herinnering gaat nu pas na 14 dagen.` }
    : null;
  const aiCard = proposal || expected.length ? `<section class="min-w-0 rounded-md border border-slate-200 px-5 py-4">
      <h3 class="flex items-center gap-2 text-[0.9375rem] font-semibold text-slate-900"><span class="rounded bg-slate-100 px-1.5 py-0.5 text-[0.75rem] font-medium text-slate-600">Assistent</span>Voorstel</h3>
      ${expected.map(({ d, at }) => `<p class="mt-2 text-[0.875rem] text-slate-700">Verwachte betaling <span class="tabular-nums">${esc(d.no)}</span>: <span class="font-medium">rond ${fmtDate(at)}</span> <span class="text-slate-500">(op basis van het betaalgedrag; schatting)</span></p>`).join("")}
      ${proposal ? `<div id="ai-proposal" class="mt-3 rounded-md bg-slate-50 px-3.5 py-3">
        <p class="text-[0.875rem] font-medium text-slate-900">${proposal.title}</p>
        <p class="mt-0.5 text-[0.8125rem] text-slate-600">${proposal.why}</p>
        <div class="mt-2.5 flex flex-wrap gap-2"><button type="button" data-ai="ok" class="${BTN}">Accepteren</button><button type="button" data-ai="edit" class="${BTN}">Aanpassen</button><button type="button" data-ai="no" class="h-9 px-2 text-[0.875rem] text-slate-500 hover:text-slate-800">Afwijzen</button></div>
      </div>` : ""}
    </section>` : "";

  // Grafiek: gefactureerd per jaar (lopend jaar lichter, "tot nu toe")
  const years = [...new Set(invoices.map((d) => +d.date.slice(0, 4)))].sort();
  const perYear = years.map((y) => ({ y, total: sum(invoices.filter((d) => +d.date.slice(0, 4) === y), (d) => d.amount) }));
  const max1 = Math.max(...perYear.map((p) => p.total)) || 1;
  const yearBars = perYear.map((p) => {
    const h = Math.max(2, Math.round((p.total / max1) * 100)), cur = p.y === THIS_YEAR, label = `${p.y}${cur ? " (tot nu)" : ""}: ${eur(p.total)}`;
    return `<li class="group flex h-full min-w-0 flex-1 flex-col items-center justify-end" data-tip="${esc(label)}" tabindex="0" aria-label="${esc(label)}">
        <span class="mb-1.5 text-[0.75rem] font-medium tabular-nums text-slate-600">${short(p.total)}</span>
        <span class="w-full max-w-[2.75rem] rounded-t ${cur ? "bg-indigo-200 group-hover:bg-indigo-300" : "bg-indigo-500 group-hover:bg-indigo-600"}" style="height:${h}%"></span>
        <span class="mt-2 text-[0.8125rem] tabular-nums ${cur ? "text-slate-400" : "text-slate-600"}">${p.y}</span>
      </li>`;
  }).join("");

  // Grafiek: betaalgedrag per jaar t.o.v. de afgesproken termijn; bij weinig facturen een stip per factuur
  const payRows = years.map((y) => {
    const a = paid.filter((d) => +d.date.slice(0, 4) === y);
    if (!a.length) return "";
    const ok = a.filter((d) => d.paid <= d.due).length, p = pct(ok, a.length);
    const bar = a.length < 6
      ? `<span class="flex items-center gap-1.5">${a.map((d) => `<span class="h-2.5 w-2.5 rounded-full ${d.paid <= d.due ? "bg-emerald-500" : "bg-amber-400"}" data-tip="${esc(d.no)}: ${lateWord(dnum(d.paid) - dnum(d.due))}"></span>`).join("")}</span>`
      : `<span class="flex h-2.5 gap-0.5 overflow-hidden rounded-full"><span class="rounded-l-full bg-emerald-500" style="width:${p}%"></span>${p < 100 ? `<span class="flex-1 rounded-r-full bg-amber-400"></span>` : ""}</span>`;
    const d = dbt(a);
    return `<li class="grid grid-cols-[3rem_minmax(0,1fr)_8rem] items-center gap-3 py-1.5" tabindex="0" data-tip="${y}: ${ok} van ${a.length} op tijd, gemiddeld ${lateWord(d)}" aria-label="${y}: ${ok} van ${a.length} op tijd betaald">
        <span class="text-[0.8125rem] tabular-nums text-slate-600">${y}</span>${bar}
        <span class="text-right text-[0.8125rem] tabular-nums text-slate-500">${p}% · ${d > 0 ? "+" : d < 0 ? "−" : ""}${Math.abs(d)} dgn</span>
      </li>`;
  }).join("");

  const card = (title, body, extra = "") => `<section class="flex min-w-0 flex-col rounded-md border border-slate-200 px-5 py-4 ${extra}"><h3 class="text-[0.9375rem] font-semibold text-slate-900">${title}</h3>${body}</section>`;
  panel.innerHTML = `
    <div class="grid grid-cols-2 gap-3 md:grid-cols-3 2xl:grid-cols-5">${tiles}</div>
    <div class="mt-3 grid grid-cols-1 gap-3 xl:grid-cols-3">
      ${card("Gefactureerd per jaar", `<p class="mt-0.5 text-[0.8125rem] text-slate-500">Incl. btw; ${THIS_YEAR} tot nu toe</p>
        <ol class="mt-4 flex h-[calc(100%-4.5rem)] min-h-44 items-end gap-3 border-b border-slate-200" aria-label="Gefactureerd per jaar">${yearBars}</ol>
        <table class="sr-only"><caption>Gefactureerd per jaar</caption><tr><th>Jaar</th><th>Bedrag</th></tr>${perYear.map((p) => `<tr><td>${p.y}</td><td>${eur(p.total)}</td></tr>`).join("")}</table>`, "xl:col-span-2")}
      <div class="flex min-w-0 flex-col gap-3">
        ${aiCard}
        ${card("Betaalgedrag", `<p class="mt-0.5 text-[0.8125rem] text-slate-500">T.o.v. de afgesproken termijn, gewogen naar bedrag</p>
          <div class="mt-2 flex gap-4 text-[0.75rem] text-slate-500"><span class="inline-flex items-center gap-1.5"><span class="h-2 w-2 rounded-full bg-emerald-500"></span>Op tijd</span><span class="inline-flex items-center gap-1.5"><span class="h-2 w-2 rounded-full bg-amber-400"></span>Te laat</span></div>
          ${payRows ? `<ul class="mt-2">${payRows}</ul>` : `<p class="mt-3 text-[0.8125rem] text-slate-500">Nog geen betaalde facturen. Zodra deze klant betaalt, zie je hier of dat op tijd gebeurt.</p>`}`)}
      </div>
    </div>
    <div id="stats-tip" class="pointer-events-none fixed z-50 hidden rounded-md bg-slate-900 px-2.5 py-1.5 text-[0.8125rem] tabular-nums text-white shadow-lg"></div>`;

  // Acties: in de kaart rechts naast de tabs (zelfde indeling als offertes en facturen)
  document.getElementById("stats-actions").innerHTML = `<button type="button" data-act="statement" class="${BTN}">Rekeningoverzicht</button>
      ${late.length ? `<button type="button" data-act="remind" class="${BTN}">Herinner alle te late (${late.length})</button>` : ""}
      <button type="button" data-act="export" class="${BTN}">Exporteren</button>
      <span id="stats-status" role="status" class="ml-1 text-[0.8125rem] text-emerald-700"></span>`;

  // Klant sinds: naar de kop van de pagina (geen cijfer om op te sturen)
  const firstDoc = DOCS.reduce((m, d) => (d.date < m ? d.date : m), TODAY);
  document.getElementById("client-archived").insertAdjacentHTML("beforebegin", `<span class="text-[0.875rem] text-slate-500">Klant sinds ${fmtDate(firstDoc).replace(/^\d+ /, "")}</span>`);

  // Doorklikken: tegel opent Documenten met het passende filter, of Betalingen
  const status = document.getElementById("stats-status");
  const say = (t) => { status.textContent = t; clearTimeout(say.t); say.t = setTimeout(() => (status.textContent = ""), 3000); };
  document.getElementById("client-body").addEventListener("click", (e) => {
    const g = e.target.closest("[data-go]");
    if (g) {
      if (g.dataset.go === "betalingen") return showTab("betalingen");
      docSt.filter = g.dataset.go; docSt.pages = 1; renderDocs(); return showTab("documenten");
    }
    const a = e.target.closest("[data-act]");
    if (a) return say({ statement: "Demo: rekeningoverzicht met ouderdom klaargezet om te versturen", remind: `Demo: één herinnering met ${late.length} te late ${late.length === 1 ? "factuur" : "facturen"} klaargezet`, export: "Demo: export als Excel/CSV gedownload" }[a.dataset.act]);
    const ai = e.target.closest("[data-ai]");
    if (ai) {
      const box = document.getElementById("ai-proposal");
      box.innerHTML = { ok: `<p class="text-[0.875rem] text-emerald-700">Geaccepteerd: herinneringen voor deze klant gaan voortaan 3 dagen na de vervaldatum. Terug te draaien in Basis → Facturatie.</p>`, edit: `<p class="text-[0.875rem] text-slate-700">Demo: opent de herinneringsinstelling van deze klant om zelf aan te passen.</p>`, no: `<p class="text-[0.875rem] text-slate-500">Afgewezen. De assistent stelt dit niet opnieuw voor.</p>` }[ai.dataset.ai];
    }
  });

  // Eén tooltip voor alle grafieken: volgt de muis, en verschijnt ook bij toetsenbordfocus
  const tip = document.getElementById("stats-tip");
  const show = (el, x, y) => { tip.textContent = el.dataset.tip; tip.classList.remove("hidden"); tip.style.left = x + 12 + "px"; tip.style.top = y - 36 + "px"; };
  panel.addEventListener("mousemove", (e) => { const el = e.target.closest("[data-tip]"); if (el) show(el, e.clientX, e.clientY); else tip.classList.add("hidden"); });
  panel.addEventListener("mouseleave", () => tip.classList.add("hidden"));
  panel.addEventListener("focusin", (e) => { const el = e.target.closest("[data-tip]"); if (!el) return; const r = el.getBoundingClientRect(); show(el, r.left + r.width / 2, r.top); });
  panel.addEventListener("focusout", () => tip.classList.add("hidden"));
})();
