# NewAdmin: screen patterns

Status: v1 (2026-12-16). The rules every design mock in `design/` and every React screen follows. Labels in the UI are Dutch (with English i18n keys next to them); this document is in English like the other docs.

Reference screens: `document.html` (+ `body.html`) for a document, `client-detail.html` for a record with tabs, `documents.html` for a list. When this document and a reference screen disagree, fix one of them in the same change.

## 1. Principles

| # | Rule |
|---|---|
| P1 | **Content gets the room.** Full width next to the sidebar; no narrow centred column. Readable at 100% on a 2560×1440 screen: rem sizes, root font scales with the viewport, no text under 12px. |
| P2 | **Minimal distraction.** Show what is needed to work. No explanatory text in the UI (intro lines, hints, tips, "je kunt…"): if something needs explaining, the UI is wrong. Labels, values, states, short errors and a minimal confirm for irreversible actions are fine. Details go in a `title` tooltip. |
| P3 | **No duplicate information.** Show a fact once per screen (client, kind, number, payments). |
| P4 | **One fact per line.** No data lines chained with "·" or commas. Use a figure (label above value) or put each fact on its own line. |
| P5 | **Calm first.** Start a screen from a calm base and add parts back only when they are missed. |
| P6 | **AI proposes, the human decides.** Every AI step is a proposal with a reason and Accepteren / Aanpassen / Afwijzen, and every action also has a manual path. |
| P7 | **Same thing, same look.** A list, menu or message that exists on two screens is the same component with the same filters, columns, actions and texts. |

## 2. Screen layout

- **Page header:** breadcrumb in the top bar; the record name as the page title. Nothing else in the header (no buttons, no "since" lines).
- **Body:** a content card on the left and an action column on the right (`grid-cols-[minmax(0,1fr)_18.5rem]`, `gap-3`), from `xl`. Below `xl` the column drops under the content.
- **Action column:** separate cards (`rounded-md border border-slate-200/90 bg-white p-4 shadow-sm`), buttons stacked and full width. The top card is always there (e.g. Nieuwe offerte / Nieuwe factuur); below it the card for the open tab. No action buttons inside the content card.
- **Scrolling:** from `xl` the page fits the window and only the content scrolls. Cards are as tall as their content, with the window height as maximum (no empty space at the bottom). Scrollbars are hidden; scrolling still works.

## 3. Tabs

- **Order:** by how often they are used, grouped: money first (Cijfers, Documenten), then data (Basis, Contactpersonen, Vestigingen), then history and to-dos (Tijdlijn, Aandacht). A record opens on the first tab.
- **Bar under the tab row:** every tab starts with the same 3.75rem bar (filters, subtabs or empty), so the space between tabs and content never changes. The bar sticks to the top while the content scrolls.
- **Subtabs:** small pill buttons in that bar (selected: `bg-slate-100 text-slate-900`), one group of fields at a time. The chosen tab and subtab are in the URL.
- **Aandacht:** only present when something needs doing; plain link rows saying what needs attention, no buttons or right-hand columns.

## 4. Lists

- **One list component** for documents everywhere (overview and per client): kind switch (Facturen | Offertes), status chips, columns Nummer · Klant or Omschrijving · Datum · Vervaldatum / Geldig tot · Bedrag · Status · ⋮.
- **Per client:** kind and status are one bar: Alle, Facturen, Offertes, a thin divider, then the statuses of that kind (Alle: Concepten, Open, Te laat). Clicking the selected status again turns it off.
- **Status filters:** Facturen: Alle, Concepten, Open, Te laat, Betaald, Creditnota's, Herinneringen. Offertes: Alle, Concepten, Verstuurd, Geaccepteerd, Om te zetten, Afgewezen, Verlopen.
- **Sorting:** every column header sorts (asc, desc, back to default).
- **Status in document lists:** an icon only, one distinct shape per status in its status colour (`design/status-icons.js`); the word is in the tooltip and for screen readers. The status chips show icon and word, so they double as the legend. Nothing else stands next to the status.
- **Rows:** the whole row opens the record; the ⋮ menu holds the actions for that kind and status.
- **Paging:** previous / next with "1–25 van 282"; no "load more".
- **Client lists:** client number (K-1001) as the first column.

## 5. Controls

- **Buttons:** white with a slate border and slate text, small "+" icon for create. No filled blue buttons. A filled dark (`bg-slate-900`) button only for the one decisive action of a dialog (Akkoord geven).
- **Choices:** a small set of options shows as buttons side by side (selected: `bg-slate-900 text-white`); one click saves. Dropdowns only for long lists.
- **Inline editing:** click a value (or its pencil) to edit in place; Enter or Opslaan saves, Escape cancels; one field open at a time; a short "Opgeslagen" after saving.
- **Search:** compact (input height, max ~36rem), magnifier icon, clear placeholder.
- **Corners:** one small radius, `rounded-md`, for cards, panels, menus, buttons and fields. Only dots, avatars and pills are fully round.
- **Messages:** reversible actions do not ask first; they show a message with Ongedaan maken (6 s, stays while hovered).

## 6. Colour

| Colour | Meaning |
|---|---|
| slate | text, borders, neutral states |
| emerald | good: paid, accepted, on time, discount |
| amber | warning: due soon, late payment trend, high share of revenue |
| rose | errors and overdue only (never discount) |
| indigo | charts and the selected item in a choice; never as a button fill |

## 7. Figures and charts

- **Tiles:** label, value, then at most two short lines (one fact each). A tile opens the list behind it.
- **Comparisons:** last 12 months against the 12 before; trends as ▲ / ▼ with colour by meaning (slower payment is bad).
- **Charts:** thin bars, value labels where few, one tooltip that follows mouse and keyboard focus, a screen-reader table for each chart. One series per chart; status colours come with a legend.
- **Little data:** say so in the place of the figure ("Nog te weinig", "Nog geen betaalde facturen"), never show a misleading number.

## 8. Client view (what the customer sees)

- The bar reads "Offerte/Factuur van <afzender>" and collapses the details card.
- Accepting a quote first shows what was chosen (lines, tiers, options, totals), then name and agreement; after acceptance nothing can be changed.
- The PDF shows only the chosen tier and options, and links back to the online view.

## Light and dark

- **Weergave** in the account menu: Licht, Donker, Systeem (default Systeem), stored per browser. `design/theme.js` loads right after Tailwind and turns slate, white, indigo, emerald, rose and amber into CSS variables with a dark set, so screens use the normal classes and never `dark:` variants. Use only these colour families; no hex colours in classes or styles (paper previews such as the PDF pages stay light).
