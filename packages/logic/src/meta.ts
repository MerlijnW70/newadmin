import { unwrap, type components } from "@app/api-client";
import { useQuery } from "@tanstack/react-query";
import { useApiClient } from "./provider";

type MetaBody = components["schemas"]["MetaBody"];

export interface AppMeta {
  name: MetaBody["name"] | undefined;
  version: MetaBody["version"] | undefined;
  businessTimeZone: MetaBody["business_time_zone"] | undefined;
}

export const META_KEY = ["meta"] as const;

export function useAppMeta(): AppMeta {
  const client = useApiClient();
  const query = useQuery({
    queryKey: META_KEY,
    queryFn: async () => unwrap(await client.GET("/api/v1/meta")),
    staleTime: Infinity,
  });
  return { name: query.data?.name, version: query.data?.version, businessTimeZone: query.data?.business_time_zone };
}
