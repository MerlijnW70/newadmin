import { ApiError, unwrap, type components } from "@app/api-client";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
import type { ErrorCode } from "./form";
import { useApiClient, type ApiClient } from "./provider";
import { useSession } from "./session";

export type ConsentOrganization = components["schemas"]["ConsentOrganization"];
export type ConsentScope = components["schemas"]["AgentScope"];
type ConsentStatus = "loading" | "ready" | "expired" | "error" | "done";

type DecisionBody = components["schemas"]["DecisionBody"];
type TenantId = components["schemas"]["TenantId"];

export interface ConsentView {
  status: ConsentStatus;
  clientName: string;
  redirectHost: string;
  scopes: ConsentScope[];
  organizations: ConsentOrganization[];
  selectedOrganizationId: TenantId | undefined;
  selectOrganization(id: TenantId): void;
  needsPassword: boolean;
  password: string;
  setPassword(value: string): void;
  formError: ErrorCode | undefined;
  submitting: boolean;
  approve(): void;
  deny(): void;
}

interface ConsentOptions {
  navigate(url: string): void;
}

const CONSENT_KEY = "oauth-request";

const GONE = 410;
const REAUTH_REQUIRED = "reauth_required";
const UNAVAILABLE = "unavailable";
const INVALID_REDIRECT = "invalid_redirect";
const SAFE_PROTOCOLS = new Set(["http:", "https:"]);
const NO_ORGANIZATIONS: ConsentOrganization[] = [];
const NO_SCOPES: ConsentScope[] = [];

function isGone(error: unknown): boolean {
  return error instanceof ApiError && error.status === GONE;
}

function isReauthRequired(error: unknown): boolean {
  return error instanceof ApiError && error.code === REAUTH_REQUIRED;
}

function isSafeRedirect(url: string): boolean {
  return URL.canParse(url) && SAFE_PROTOCOLS.has(new URL(url).protocol);
}

function errorCode(error: unknown): ErrorCode {
  if (!(error instanceof ApiError)) return UNAVAILABLE;
  return error.fields[0]?.code ?? error.code;
}

async function loadRequest(client: ApiClient, id: string) {
  return unwrap(await client.GET("/api/v1/oauth/requests/{id}", { params: { path: { id } } }));
}

async function sendDecision(client: ApiClient, id: string, body: DecisionBody): Promise<string> {
  const init = { params: { path: { id } }, body };
  return unwrap(await client.POST("/api/v1/oauth/requests/{id}/decision", init)).redirect_to;
}

async function reauthenticate(client: ApiClient, password: string): Promise<void> {
  unwrap(await client.POST("/api/v1/account/reauth", { body: { password } }));
}

function selectedOrganization(
  organizations: ConsentOrganization[],
  chosen: TenantId | undefined,
  activeId: TenantId | null,
): TenantId | undefined {
  const ids = organizations.map((organization) => organization.id);
  return ids.find((id) => id === chosen) ?? ids.find((id) => id === activeId) ?? ids[0];
}

export function useOauthConsent(requestId: string | null, options: ConsentOptions): ConsentView {
  const client = useApiClient();
  const session = useSession();
  const id = requestId ?? "";
  const query = useQuery({
    queryKey: [CONSENT_KEY, id],
    queryFn: () => loadRequest(client, id),
    enabled: id !== "",
  });
  const [outcome, setOutcome] = useState<"expired" | "done" | undefined>(undefined);
  const [chosen, setChosen] = useState<TenantId | undefined>(undefined);
  const [needsPassword, setNeedsPassword] = useState(false);
  const [password, setPassword] = useState("");
  const [decisionError, setDecisionError] = useState<ErrorCode | undefined>(undefined);
  const [submitting, setSubmitting] = useState(false);
  const inFlight = useRef(false);
  const organizations = query.data?.organizations ?? NO_ORGANIZATIONS;
  const activeId = session.status === "authenticated" ? session.activeOrganizationId : null;
  const selected = selectedOrganization(organizations, chosen, activeId);

  function statusOf(): ConsentStatus {
    if (outcome !== undefined) return outcome;
    if (id === "") return "expired";
    if (query.status === "pending") return "loading";
    if (query.status === "error") return isGone(query.error) ? "expired" : "error";
    return "ready";
  }

  function failDecision(error: unknown) {
    if (isGone(error)) setOutcome("expired");
    else if (isReauthRequired(error)) setNeedsPassword(true);
    else setDecisionError(errorCode(error));
  }

  async function run(body: DecisionBody, attempt: string) {
    if (needsPassword) {
      try {
        await reauthenticate(client, attempt);
      } catch (error) {
        setDecisionError(errorCode(error));
        return;
      }
      setNeedsPassword(false);
    }
    try {
      const redirectTo = await sendDecision(client, id, body);
      if (!isSafeRedirect(redirectTo)) {
        setDecisionError(INVALID_REDIRECT);
        return;
      }
      setOutcome("done");
      options.navigate(redirectTo);
    } catch (error) {
      failDecision(error);
    }
  }

  function decide(body: DecisionBody) {
    if (inFlight.current) return;
    inFlight.current = true;
    const attempt = password;
    setPassword("");
    setDecisionError(undefined);
    setSubmitting(true);
    void run(body, attempt).finally(() => {
      inFlight.current = false;
      setSubmitting(false);
    });
  }

  const status = statusOf();
  return {
    status,
    clientName: query.data?.client_name ?? "",
    redirectHost: query.data?.redirect_host ?? "",
    scopes: query.data?.scopes ?? NO_SCOPES,
    organizations,
    selectedOrganizationId: selected,
    selectOrganization: setChosen,
    needsPassword,
    password,
    setPassword,
    formError: status === "error" ? errorCode(query.error) : decisionError,
    submitting,
    approve() {
      if (selected === undefined) return;
      decide({ approve: true, organization_id: selected });
    },
    deny() {
      decide({ approve: false });
    },
  };
}
