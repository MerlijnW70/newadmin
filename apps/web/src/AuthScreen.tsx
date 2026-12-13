import { LoginForm, MfaForm, RegisterForm, ResetRequestForm } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { useLoginForm, usePasswordResetRequest, useRegisterForm, type LoginFormView } from "@app/logic";
import { useState } from "react";

export interface AuthScreenProps {
  locale: Locale;
  appName: string;
  unavailable: boolean;
}

const UNAVAILABLE = "unavailable";

export function AuthScreen({ locale, appName, unavailable }: AuthScreenProps) {
  const [mode, setMode] = useState<"login" | "register" | "reset">("login");
  const login = useLoginForm();
  const register = useRegisterForm();
  const reset = usePasswordResetRequest();
  if (mode === "register") {
    return <RegisterForm view={register} locale={locale} appName={appName} onSwitchToLogin={() => setMode("login")} />;
  }
  if (mode === "reset") {
    return <ResetRequestForm view={reset} locale={locale} appName={appName} onBackToLogin={() => setMode("login")} />;
  }
  if (login.step === "mfa") return <MfaForm view={login} locale={locale} appName={appName} />;
  const loginView: LoginFormView = { ...login, formError: login.formError ?? (unavailable ? UNAVAILABLE : undefined) };
  return (
    <LoginForm
      view={loginView}
      locale={locale}
      appName={appName}
      onSwitchToRegister={() => setMode("register")}
      onForgotPassword={() => setMode("reset")}
    />
  );
}
