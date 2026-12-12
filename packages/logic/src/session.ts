import { ApiError, unwrap, type components } from "@app/api-client";
import { hashKey, useMutation, useQuery, useQueryClient, type UseMutationResult } from "@tanstack/react-query";
import { useApiClient, type ApiClient } from "./provider";

type Account = components["schemas"]["Account"];
type TenantId = components["schemas"]["TenantId"];
type IssuedBody = components["schemas"]["IssuedBody"];

type SessionBody = components["schemas"]["SessionBody"];

export type SessionSource = Pick<SessionBody, "account" | "active_organization_id"> &
  Partial<Pick<SessionBody, "email_verified">>;

export type SessionState =
  | { status: "loading" }
  | { status: "anonymous" }
  | {
      status: "authenticated";
      account: Account;
      activeOrganizationId: TenantId | null;
      emailVerified: boolean | undefined;
    }
  | { status: "error"; error: ApiError };

type SessionData = Extract<SessionState, { status: "anonymous" | "authenticated" }>;

export const SESSION_KEY = ["session"] as const;

const UNAUTHORIZED = 401;
const NETWORK_FAILURE_STATUS = 0;
const LOADING: SessionState = { status: "loading" };
const ANONYMOUS: SessionData = { status: "anonymous" };

function authenticated(source: SessionSource): SessionData {
  return {
    status: "authenticated",
    account: source.account,
    activeOrganizationId: source.active_organization_id ?? null,
    emailVerified: source.email_verified,
  };
}

function asApiError(error: Error): ApiError {
  return error instanceof ApiError ? error : ApiError.from(NETWORK_FAILURE_STATUS, undefined);
}

async function fetchSession(client: ApiClient): Promise<SessionData> {
  const result = await client.GET("/api/v1/auth/session");
  if (result.response.status === UNAUTHORIZED) return ANONYMOUS;
  return authenticated(unwrap(result));
}

function useSetSession(): (source: SessionSource) => void {
  const queryClient = useQueryClient();
  return (source) => {
    queryClient.setQueryData<SessionData>(SESSION_KEY, authenticated(source));
  };
}

export function useWriteSession(): (source: SessionSource) => void {
  const queryClient = useQueryClient();
  const setSession = useSetSession();
  return (source) => {
    setSession(source);
    void queryClient.invalidateQueries({ queryKey: SESSION_KEY });
  };
}

export function useSession(): SessionState {
  const client = useApiClient();
  const query = useQuery({ queryKey: SESSION_KEY, queryFn: () => fetchSession(client) });
  switch (query.status) {
    case "success":
      return query.data;
    case "error":
      return { status: "error", error: asApiError(query.error) };
    case "pending":
      return LOADING;
  }
}

export function useLogout(): UseMutationResult<void, Error, void> {
  const client = useApiClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async () => {
      unwrap(await client.POST("/api/v1/auth/logout"));
    },
    onSuccess: () => {
      const sessionHash = hashKey(SESSION_KEY);
      queryClient.removeQueries({ predicate: (query) => query.queryHash !== sessionHash });
      queryClient.setQueryData<SessionData>(SESSION_KEY, ANONYMOUS);
    },
  });
}

export function useSwitchOrganization(): UseMutationResult<IssuedBody, Error, TenantId> {
  const client = useApiClient();
  const setSession = useSetSession();
  return useMutation({
    mutationFn: async (organizationId: TenantId) =>
      unwrap(await client.POST("/api/v1/auth/switch-organization", { body: { organization_id: organizationId } })),
    onSuccess: setSession,
  });
}
