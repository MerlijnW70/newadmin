// Weergave: Licht, Donker of Systeem (standaard Systeem). Laden direct na de Tailwind-CDN, vóór de pagina tekent.
// De kleuren slate, white, indigo, emerald, rose en amber worden CSS-variabelen; in donker krijgen ze een eigen donkere reeks,
// zodat de schermen zelf geen dark:-klassen nodig hebben. De keuze staat in localStorage en geldt voor alle tabbladen en het regelblok.
(() => {
  const KEY = "weergave";
  const SHADES = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];
  const LIGHT = {
    slate: ["248 250 252", "241 245 249", "226 232 240", "203 213 225", "148 163 184", "100 116 139", "71 85 105", "51 65 85", "30 41 59", "15 23 42", "2 6 23"],
    indigo: ["238 242 255", "224 231 255", "199 210 254", "165 180 252", "129 140 248", "99 102 241", "79 70 229", "67 56 202", "55 48 163", "49 46 129", "30 27 75"],
    emerald: ["236 253 245", "209 250 229", "167 243 208", "110 231 183", "52 211 153", "16 185 129", "5 150 105", "4 120 87", "6 95 70", "6 78 59", "2 44 34"],
    rose: ["255 241 242", "255 228 230", "254 205 211", "253 164 175", "251 113 133", "244 63 94", "225 29 72", "190 18 60", "159 18 57", "136 19 55", "76 5 25"],
    amber: ["255 251 235", "254 243 199", "253 230 138", "252 211 77", "251 191 36", "245 158 11", "217 119 6", "180 83 9", "146 64 14", "120 53 15", "69 26 3"],
  };
  // Donker: slate is een eigen reeks (vlakken donker, tekst licht); de kleurfamilies keren om, zodat lichte tinten donkere vlakken worden en donkere tekst lichte tekst
  const DARK_SLATE = ["15 19 28", "32 38 52", "44 52 68", "62 71 89", "110 120 140", "140 150 168", "170 179 194", "200 207 219", "222 227 235", "236 240 245", "248 250 252"];
  const FLIP = [10, 9, 8, 7, 5, 4, 4, 3, 2, 1, 0];
  const vars = (dark) => {
    let css = `--c-white: ${dark ? "22 27 38" : "255 255 255"};`;
    for (const [name, scale] of Object.entries(LIGHT)) {
      SHADES.forEach((s, i) => { css += `--c-${name}-${s}: ${!dark ? scale[i] : name === "slate" ? DARK_SLATE[i] : scale[FLIP[i]]};`; });
    }
    return css;
  };
  const style = document.createElement("style");
  style.textContent = `:root{${vars(false)}color-scheme:light}html.dark{${vars(true)}color-scheme:dark}html body{background-color:rgb(var(--c-slate-50));color:rgb(var(--c-slate-900))}html.dark .bg-slate-900\\/30,html.dark .bg-slate-900\\/40{background-color:rgb(0 0 0 / .55)}`;
  document.head.appendChild(style);

  const colors = { white: "rgb(var(--c-white) / <alpha-value>)" };
  for (const name of Object.keys(LIGHT)) colors[name] = Object.fromEntries(SHADES.map((s) => [s, `rgb(var(--c-${name}-${s}) / <alpha-value>)`]));
  window.tailwind = window.tailwind || {};
  window.tailwind.config = { ...(window.tailwind.config || {}), theme: { extend: { colors } } };

  const media = matchMedia("(prefers-color-scheme: dark)");
  const get = () => { try { return localStorage.getItem(KEY) || "system"; } catch (_) { return "system"; } };
  function apply() {
    const mode = get();
    document.documentElement.classList.toggle("dark", mode === "dark" || (mode === "system" && media.matches));
    for (const b of document.querySelectorAll("[data-theme-set]")) b.setAttribute("aria-checked", String(b.dataset.themeSet === mode));
  }
  function set(mode) { try { localStorage.setItem(KEY, mode); } catch (_) {} apply(); }
  apply();
  media.addEventListener("change", apply);
  addEventListener("storage", (e) => { if (e.key === KEY) apply(); });
  document.addEventListener("click", (e) => { const b = e.target.closest && e.target.closest("[data-theme-set]"); if (b) set(b.dataset.themeSet); });
  document.addEventListener("DOMContentLoaded", apply);
  window.Theme = { get, set };
})();
