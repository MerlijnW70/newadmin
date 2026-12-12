import { ApiError, unwrap } from "@app/api-client";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { formErrorFrom, type ErrorCode } from "./form";
import { useApiClient, type ApiClient } from "./provider";
import { SESSION_KEY, type SessionState } from "./session";

export type VerifyEmailStatus = "verifying" | "verified" | "invalid" | "error";

export interface VerifyEmailView {
  status: VerifyEmailStatus;
  continueToApp(): void;
}

export interface ResendVerificationView {
  sent: boolean;
  formError: ErrorCode | undefined;
  submitting: boolean;
  resend(): void;
}

export interface NavigateOptions {
  navigate(url: string): void;
}

export const HOME_PATH = "/";

const BAD_REQUEST = 400;
const TOKEN_INVALID = "token_invalid";
const EMAIL_ALREADY_VERIFIED = "email_already_verified";

export function isTokenInvalid(error: unknown): boolean {
  return error instanceof ApiError && error.status === BAD_REQUEST && error.code === TOKEN_INVALID;
}

export function useRefreshSession(): () => void {
  const queryClient = useQueryClient();
  return () => {
    if (queryClient.getQueryData<SessionState>(SESSION_KEY)?.status !== "authenticated") return;
    void queryClient.invalidateQueries({ queryKey: SESSION_KEY });
  };
}

async function verify(client: ApiClient, token: string): Promise<VerifyEmailStatus> {
  try {
    unwrap(await client.POST("/api/v1/auth/verify-email", { body: { token } }));
  } catch (error) {
    return isTokenInvalid(error) ? "invalid" : "error";
  }
  return "verified";
}

export function useVerifyEmail(token: string | undefined, options: NavigateOptions): VerifyEmailView {
  const client = useApiClient();
  const refreshSession = useRefreshSession();
  const [outcome, setOutcome] = useState<VerifyEmailStatus | undefined>(undefined);
  const started = useRef(false);
  useEffect(() => {
    if (token === undefined || started.current) return;
    started.current = true;
    void verify(client, token).then((status) => {
      if (status === "verified") refreshSession();
      setOutcome(status);
    });
  }, [client, token, refreshSession]);
  return {
    status: token === undefined ? "invalid" : (outcome ?? "verifying"),
    continueToApp: () => options.navigate(HOME_PATH),
  };
}

export function useResendVerification(): ResendVerificationView {
  const client = useApiClient();
  const refreshSession = useRefreshSession();
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const mutation = useMutation({
    mutationFn: async () => {
      unwrap(await client.POST("/api/v1/account/verify-email/resend"));
    },
    onError: (error) => {
      if (error instanceof ApiError && error.code === EMAIL_ALREADY_VERIFIED) refreshSession();
      else setFormError(formErrorFrom(error));
    },
  });
  return {
    sent: mutation.isSuccess,
    formError,
    submitting: mutation.isPending,
    resend() {
      setFormError(undefined);
      mutation.mutate();
    },
  };
}
