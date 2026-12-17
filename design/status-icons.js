// Status als icoon: elke status een eigen vorm in de kleur van de status. De tekst staat in de tooltip en voor schermlezers.
// Gebruikt door de lijsten Facturen / Offertes (documents.html) en de tab Documenten van een klant (client-detail.html).
window.StatusIcons = (() => {
  const PATHS = {
    concept: "M16.862 4.487l1.687-1.688a1.875 1.875 0 1 1 2.652 2.652L10.582 16.07a4.5 4.5 0 0 1-1.897 1.13L6 18l.8-2.685a4.5 4.5 0 0 1 1.13-1.897l8.932-8.931Z",
    openstaand: "M12 6v6h4.5m4.5 0a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z",
    "te-laat": "M12 9v3.75m9-.75a9 9 0 1 1-18 0 9 9 0 0 1 18 0Zm-9 3.75h.008v.008H12v-.008Z",
    betaald: "M9 12.75 11.25 15 15 9.75M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z",
    creditnota: "M9 15 3 9m0 0 6-6M3 9h12a6 6 0 0 1 0 12h-3",
    gecrediteerd: "M18.364 18.364A9 9 0 0 0 5.636 5.636m12.728 12.728A9 9 0 0 1 5.636 5.636m12.728 12.728L5.636 5.636",
    herinnering: "M14.857 17.082a23.848 23.848 0 0 0 5.454-1.31A8.967 8.967 0 0 1 18 9.75V9A6 6 0 0 0 6 9v.75a8.967 8.967 0 0 1-2.312 6.022c1.733.64 3.56 1.085 5.455 1.31m5.714 0a24.255 24.255 0 0 1-5.714 0m5.714 0a3 3 0 1 1-5.714 0",
    verstuurd: "M6 12 3.269 3.125A59.769 59.769 0 0 1 21.485 12 59.768 59.768 0 0 1 3.27 20.875L5.999 12Zm0 0h7.5",
    geaccepteerd: "m4.5 12.75 6 6 9-13.5",
    "om-te-zetten": "m12.75 15 3-3m0 0-3-3m3 3h-7.5M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z",
    afgewezen: "m9.75 9.75 4.5 4.5m0-4.5-4.5 4.5M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z",
    verlopen: "M6.75 3v2.25M17.25 3v2.25M3 18.75V7.5a2.25 2.25 0 0 1 2.25-2.25h13.5A2.25 2.25 0 0 1 21 7.5v11.25m-18 0A2.25 2.25 0 0 0 5.25 21h13.5A2.25 2.25 0 0 0 21 18.75m-18 0v-7.5A2.25 2.25 0 0 1 5.25 9h13.5A2.25 2.25 0 0 1 21 11.25v7.5",
  };
  // Kleur van het icoon in de filterchips (de chips tonen icoon en woord: de legenda van de lijst)
  const TINT = { concept: "text-slate-500", openstaand: "text-amber-600", "te-laat": "text-rose-600", betaald: "text-emerald-600", creditnota: "text-slate-500", gecrediteerd: "text-slate-500", herinnering: "text-slate-500",
    verstuurd: "text-indigo-600", geaccepteerd: "text-emerald-600", "om-te-zetten": "text-slate-500", afgewezen: "text-slate-500", verlopen: "text-slate-500" };
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const svg = (k, cls = "") => PATHS[k] ? `<svg class="h-3.5 w-3.5 shrink-0 ${cls}" fill="none" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="${PATHS[k]}"/></svg>` : "";
  const chip = (k) => svg(k, "mr-1.5 " + (TINT[k] || ""));
  const badge = (k, pillCls, text) => PATHS[k]
    ? `<span title="${esc(text)}" class="inline-flex h-6 w-6 items-center justify-center rounded-full align-middle ${pillCls}">${svg(k, "!h-4 !w-4")}<span class="sr-only">${esc(text)}</span></span>`
    : `<span class="rounded-full px-2 py-0.5 text-[0.75rem] font-medium ${pillCls}">${esc(text)}</span>`;
  return { svg, chip, badge };
})();
