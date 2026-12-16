// Verstuurde herinneringen per factuur en opvolgmails per offerte (OF-…), gedeeld door de lijsten, het documentscherm en het verzendscherm.
// Demo: vaste voorbeelden plus wat in dit tabblad is verstuurd (sessionStorage). In de echte app komt dit van de server.
window.Reminders = (() => {
  const TODAY = "2026-12-14";
  const GAP = 10;
  const NAMES = { 1: "1e herinnering", 2: "2e herinnering", 3: "Aanmaning" };
  const SEED = {
    "F-2026-0007": [{ level: 1, date: "2026-11-17" }, { level: 2, date: "2026-12-01" }],
    "F-2026-0009": [{ level: 1, date: "2026-11-30" }, { level: 2, date: "2026-12-10" }],
    "F-2026-0011": [{ level: 1, date: "2026-12-02" }],
    "OF-2026-0002": [{ level: 1, date: "2026-12-08" }],
  };
  const KEY = "newadmin.reminders";
  const MONTHS = ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"];
  const DAY = 86400000;
  const stored = () => { try { return JSON.parse(sessionStorage.getItem(KEY) || "{}"); } catch (_) { return {}; } };
  const sent = (nr) => [...(SEED[nr] || []), ...(stored()[nr] || [])];
  function add(nr, level) {
    const all = stored();
    (all[nr] = all[nr] || []).push({ level, date: TODAY });
    sessionStorage.setItem(KEY, JSON.stringify(all));
  }
  function dropLast(nr) {
    const all = stored();
    (all[nr] || []).pop();
    sessionStorage.setItem(KEY, JSON.stringify(all));
  }
  const shortDate = (iso) => { const [, m, d] = iso.split("-").map(Number); return d + " " + MONTHS[m - 1]; };
  const addDays = (iso, n) => new Date(Date.parse(iso + "T00:00:00Z") + n * DAY).toISOString().slice(0, 10);
  const daysBetween = (a, b) => Math.round((Date.parse(b + "T00:00:00Z") - Date.parse(a + "T00:00:00Z")) / DAY);
  const whenSent = (iso) => iso === TODAY ? "vandaag" : daysBetween(iso, TODAY) === 1 ? "gisteren" : "op " + shortDate(iso);
  const whenShort = (iso) => iso === TODAY ? "vandaag" : daysBetween(iso, TODAY) === 1 ? "gisteren" : shortDate(iso);
  const isQuote = (nr) => /^OF-/.test(nr || "");
  const label = (nr, level) => isQuote(nr) ? "Opgevolgd" : NAMES[level];
  return { TODAY, GAP, NAMES, label, isQuote, sent, add, dropLast, shortDate, addDays, whenSent, whenShort };
})();
