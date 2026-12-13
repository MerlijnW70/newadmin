import { ApiError, type createApiClient } from "@app/api-client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { watchExpiredSession } from "./session";

export type ApiClient = ReturnType<typeof createApiClient>;

export interface ApiProviderProps {
  client: ApiClient;
  queryClient?: QueryClient;
  children: ReactNode;
}

const MAX_RETRIES = 2;
const FIRST_SERVER_ERROR_STATUS = 500;

const ApiClientContext = createContext<ApiClient | undefined>(undefined);

function shouldRetry(failureCount: number, error: Error): boolean {
  if (error instanceof ApiError && error.status < FIRST_SERVER_ERROR_STATUS) return false;
  return failureCount < MAX_RETRIES;
}

function createDefaultQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: shouldRetry, refetchOnWindowFocus: true },
    },
  });
}

export function ApiProvider({ client, queryClient, children }: ApiProviderProps) {
  const [defaultQueryClient] = useState(createDefaultQueryClient);
  const activeQueryClient = queryClient ?? defaultQueryClient;
  useEffect(() => watchExpiredSession(activeQueryClient), [activeQueryClient]);
  return (
    <ApiClientContext value={client}>
      <QueryClientProvider client={activeQueryClient}>{children}</QueryClientProvider>
    </ApiClientContext>
  );
}

export function useApiClient(): ApiClient {
  const client = useContext(ApiClientContext);
  if (client === undefined) throw new Error("useApiClient must be used inside ApiProvider");
  return client;
}
