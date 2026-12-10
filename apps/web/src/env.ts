import { loadEnv } from "vite";

export interface WebEnv {
  APP_BACKEND_URL: string;
}

export const DEFAULT_BACKEND_URL = "http://127.0.0.1:8080";

export function readEnv(mode: string, envDir: string): WebEnv {
  const backendUrl = loadEnv(mode, envDir, "APP_")["APP_BACKEND_URL"];
  return { APP_BACKEND_URL: backendUrl === undefined || backendUrl === "" ? DEFAULT_BACKEND_URL : backendUrl };
}
