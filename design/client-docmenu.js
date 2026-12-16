// Klantpagina, tab Documenten: het ⋮-menu per regel en de melding met "Ongedaan maken", gelijk aan Facturen / Offertes (documents.html).
// Gebruikt DOCS, docSt, docShown, docHref, stOf, renderDocs en esc uit client-detail.html. Demo: acties veranderen alleen de voorbeelddata.
(function () {
  const rowMenu = document.getElementById("row-menu");
  const list = document.getElementById("doc-list");
  if (!rowMenu || !list) return;

  // Wat kan, hangt af van soort en status (zelfde volgorde en teksten als het overzicht)
  function menuItems(d) {
    const qs = new URLSearchParams({ van: "klant", nr: d.no || "concept" }).toString();
    const st = stOf(d);
    const open = { label: "Openen", href: docHref(d) };
    const pdf = { label: "PDF downloaden", act: "pdf" }, dup = { label: "Dupliceren", act: "dup" }, arch = { label: "Archiveren", act: "archive" };
    if (st === "concept") return [open, dup, null, { label: "Verwijderen", act: "delete", danger: true }];
    if (d.kind === "Factuur") {
      if (st === "openstaand" || st === "te-laat") return [open, { label: st === "te-laat" ? "Herinnering sturen" : "Versturen", href: "document-send.html?" + qs }, { label: "Betaling registreren", href: "document-payment.html?" + qs }, pdf, dup, null, { label: "Creditnota", href: "document-payment.html?" + qs + "#credit", danger: true }];
      if (st === "betaald") return [open, pdf, dup, arch];
      return [open, pdf, arch];
    }
    if (st === "verstuurd") return [open, { label: "Opvolgen", href: "document-send.html?" + qs + "&opvolgen=1" }, { label: "Opnieuw versturen", href: "document-send.html?" + qs }, { label: "Accepteren", act: "accept" }, { label: "Afwijzen", act: "reject" }, pdf, dup];
    if (st === "geaccepteerd") return [open, pdf, dup, arch];
    return [open, pdf, dup, arch];
  }

  let menuFor = null, menuBtn = null;
  function closeMenu(refocus) {
    if (rowMenu.hidden) return;
    rowMenu.hidden = true;
    if (menuBtn) { menuBtn.setAttribute("aria-expanded", "false"); if (refocus) menuBtn.focus(); }
    menuFor = menuBtn = null;
  }
  function openMenu(btn, d) {
    closeMenu(false);
    menuFor = d; menuBtn = btn;
    const ITEM = "flex w-full items-center px-3 py-1.5 text-left focus:outline-none";
    const tone = (it) => it.danger ? "text-rose-600 hover:bg-rose-50 focus:bg-rose-50" : "text-slate-700 hover:bg-slate-50 focus:bg-slate-50";
    rowMenu.innerHTML = menuItems(d).map((it) => !it ? `<div role="separator" class="my-1 border-t border-slate-100"></div>`
      : it.href ? `<a role="menuitem" tabindex="-1" href="${esc(it.href)}" class="${ITEM} ${tone(it)}">${esc(it.label)}</a>`
      : `<button type="button" role="menuitem" tabindex="-1" data-act="${it.act}" class="${ITEM} ${tone(it)}">${esc(it.label)}</button>`).join("");
    rowMenu.setAttribute("aria-label", "Acties voor " + (d.no || "concept"));
    rowMenu.hidden = false;
    const r = btn.getBoundingClientRect(), h = rowMenu.offsetHeight, w = rowMenu.offsetWidth;
    rowMenu.style.left = Math.max(8, r.right - w) + "px";
    rowMenu.style.top = (r.bottom + 4 + h > innerHeight - 8 ? Math.max(8, r.top - 4 - h) : r.bottom + 4) + "px";
    btn.setAttribute("aria-expanded", "true");
    rowMenu.querySelector('[role="menuitem"]').focus();
  }
  list.addEventListener("click", (e) => {
    const b = e.target.closest("[data-row-menu]"); if (!b) return;
    const d = docShown[+b.dataset.rowMenu];
    if (menuFor === d) closeMenu(true); else openMenu(b, d);
  });
  rowMenu.addEventListener("keydown", (e) => {
    const items = [...rowMenu.querySelectorAll('[role="menuitem"]')], i = items.indexOf(document.activeElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); items[(i + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus(); }
    else if (e.key === "Home" || e.key === "End") { e.preventDefault(); items[e.key === "Home" ? 0 : items.length - 1].focus(); }
    else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeMenu(true); }
    else if (e.key === "Tab") closeMenu(false);
  });
  document.addEventListener("mousedown", (e) => { if (!rowMenu.hidden && !rowMenu.contains(e.target) && !e.target.closest("[data-row-menu]")) closeMenu(false); });
  document.getElementById("panel-documenten").addEventListener("scroll", () => closeMenu(false), { passive: true });
  addEventListener("resize", () => closeMenu(false));

  let copyNr = 0;
  const concept = (d) => ({ kind: d.kind, no: "", date: TODAY, due: "", amount: Math.abs(d.amount), open: 0, status: "Concept", desc: d.desc, ref: "", id: "kopie-" + ++copyNr });
  const ACTIONS = {
    pdf: (d) => toast(`PDF van ${d.no} gedownload`),
    dup: (d) => { const c = concept(d); DOCS.unshift(c); renderDocs(); toast("Kopie gemaakt als concept", () => { c.gone = true; renderDocs(); }); },
    delete: (d) => { d.gone = true; renderDocs(); toast("Concept verwijderd", () => { d.gone = false; renderDocs(); }); },
    archive: (d) => { d.gone = true; renderDocs(); toast(`${d.no} gearchiveerd`, () => { d.gone = false; renderDocs(); }); },
    accept: (d) => { d.status = "Geaccepteerd"; renderDocs(); toast(`${d.no} geaccepteerd`, () => { d.status = "Verstuurd"; renderDocs(); }); },
    reject: (d) => { d.status = "Afgewezen"; renderDocs(); toast(`${d.no} afgewezen`, () => { d.status = "Verstuurd"; renderDocs(); }); },
  };
  rowMenu.addEventListener("click", (e) => {
    const b = e.target.closest("[data-act]"); if (!b) return;
    const d = menuFor; closeMenu(false);
    ACTIONS[b.dataset.act](d);
  });

  // Melding met "Ongedaan maken" (verdwijnt na 6 seconden, blijft staan zolang de muis erop staat)
  const toastEl = document.getElementById("toast");
  let timer = null, undo = null;
  const showEl = (el, on) => el.classList.toggle("!hidden", !on);
  function hide() { clearTimeout(timer); showEl(toastEl, false); undo = null; }
  function toast(text, u) {
    document.getElementById("toast-text").textContent = text;
    undo = u || null;
    showEl(document.getElementById("toast-undo"), !!u);
    const collapsed = document.querySelector("[data-frame]")?.hasAttribute("data-collapsed");
    toastEl.classList.toggle("lg:left-[16rem]", !collapsed);
    toastEl.classList.toggle("lg:left-[5rem]", !!collapsed);
    showEl(toastEl, true);
    clearTimeout(timer);
    timer = setTimeout(hide, 6000);
  }
  toastEl.addEventListener("mouseenter", () => clearTimeout(timer));
  toastEl.addEventListener("mouseleave", () => { if (!toastEl.classList.contains("!hidden")) timer = setTimeout(hide, 6000); });
  document.getElementById("toast-undo").addEventListener("click", () => { const u = undo; hide(); if (u) u(); });
  document.getElementById("toast-close").addEventListener("click", hide);
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && rowMenu.hidden && !toastEl.classList.contains("!hidden")) hide(); });
})();
