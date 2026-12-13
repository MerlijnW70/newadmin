import { ApiError, unwrap, type components } from "@app/api-client";
import { hashKey, useMutation, useQuery, useQueryClient, type QueryClient, type UseMutationResult } from "@tanstack/react-query";
import { formErrorFrom, type ErrorCode } from "./form";
import { META_KEY } from "./meta";
import { useApiClient, type ApiClient } from "./provider";

type Account = components["schemas"]["Account"];
type TenantId = components["schemas"]["TenantId"];
type IssuedBody = components["schemas"]["IssuedBody"];

type SessionBody = components["schemas"]["SessionBody"];

export type SessionSource = Pick<SessionBody, "account" | "active_organization_id"> &
  Partial<Pick<SessionBody, "email_verified" | "password_change_required">>;

export type SessionState =
  | { status: "loading" }
  | { status: "anonymous" }
  | {
      status: "authenticated";
      account: Account;
      activeOrganizationId: TenantId | null;
      emailVerified: boolean | undefined;
      passwordChangeRequired: boolean | undefined;
    }
  | { status: "error"; error: ApiError };

export interface LogoutView {
  logout(): void;
  loggingOut: boolean;
  formError: ErrorCode | undefined;
}

type SessionData = Extract<SessionState, { status: "anonymous" | "authenticated" }>;

export const SESSION_KEY = ["session"] as const;

const UNAUTHORIZED = 401;
const NETWORK_FAILURE_STATUS = 0;
const LOADING: SessionState = { status: "loading" };
const ANONYMOUS: SessionData = { status: "anonymous" };
const KEPT_ON_SWITCH = new Set([hashKey(SESSION_KEY), hashKey(META_KEY)]);

function authenticated(source: SessionSource): SessionData {
  return {
    status: "authenticated",
    account: source.account,
    activeOrganizationId: source.active_organization_id ?? null,
    emailVerified: source.email_verified,
    passwordChangeRequired: source.password_change_required,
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

export function watchExpiredSession(queryClient: QueryClient): () => void {
  const expire = (error: unknown) => {
    if (error instanceof ApiError && error.status === UNAUTHORIZED) {
      queryClient.setQueryData<SessionData>(SESSION_KEY, ANONYMOUS);
    }
  };
  const stopQueries = queryClient.getQueryCache().subscribe((event) => {
    if (event.type === "updated" && event.action.type === "error") expire(event.action.error);
  });
  const stopMutations = queryClient.getMutationCache().subscribe((event) => {
    if (event.type === "updated" && event.action.type === "error") expire(event.action.error);
  });
  return () => {
    stopQueries();
    stopMutations();
  };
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

export function useLogout(): LogoutView {
  const client = useApiClient();
  const queryClient = useQueryClient();
  const mutation = useMutation({
    mutationFn: async () => {
      unwrap(await client.POST("/api/v1/auth/logout"));
    },
    onSuccess: () => {
      const sessionHash = hashKey(SESSION_KEY);
      queryClient.removeQueries({ predicate: (query) => query.queryHash !== sessionHash });
      queryClient.setQueryData<SessionData>(SESSION_KEY, ANONYMOUS);
    },
  });
  return {
    logout: () => mutation.mutate(),
    loggingOut: mutation.isPending,
    formError: mutation.isError ? formErrorFrom(mutation.error) : undefined,
  };
}

export function useSwitchOrganization(): UseMutationResult<IssuedBody, Error, TenantId> {
  const client = useApiClient();
  const queryClient = useQueryClient();
  const setSession = useSetSession();
  return useMutation({
    mutationFn: async (organizationId: TenantId) =>
      unwrap(await client.POST("/api/v1/auth/switch-organization", { body: { organization_id: organizationId } })),
    onSuccess: (source) => {
      queryClient.removeQueries({ predicate: (query) => !KEPT_ON_SWITCH.has(query.queryHash) });
      setSession(source);
    },
  });
}
