import "@app/tokens/tokens.css";
import "@app/design-web/base.css";
import { createApiClient } from "@app/api-client";
import { negotiateLocale } from "@app/i18n";
import { ApiProvider } from "@app/logic";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

const container = document.getElementById("root");
if (container === null) throw new Error("missing #root element");

const client = createApiClient({ baseUrl: "" });
const locale = negotiateLocale(navigator.languages);
document.documentElement.lang = locale;

createRoot(container).render(
  <StrictMode>
    <ApiProvider client={client}>
      <App locale={locale} />
    </ApiProvider>
  </StrictMode>,
);
