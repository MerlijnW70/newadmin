import { LoginForm, RegisterForm } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { useLoginForm, useRegisterForm, type LoginFormView } from "@app/logic";
import { useState } from "react";

export interface AuthScreenProps {
  locale: Locale;
  appName: string;
  unavailable: boolean;
}

const UNAVAILABLE = "unavailable";

export function AuthScreen({ locale, appName, unavailable }: AuthScreenProps) {
  const [mode, setMode] = useState<"login" | "register">("login");
  const login = useLoginForm();
  const register = useRegisterForm();
  if (mode === "register") {
    return <RegisterForm view={register} locale={locale} appName={appName} onSwitchToLogin={() => setMode("login")} />;
  }
  const loginView: LoginFormView = { ...login, formError: login.formError ?? (unavailable ? UNAVAILABLE : undefined) };
  return <LoginForm view={loginView} locale={locale} appName={appName} onSwitchToRegister={() => setMode("register")} />;
}
