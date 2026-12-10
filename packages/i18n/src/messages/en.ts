export const en = {
  "auth.login.title": "Sign in",
  "auth.login.submit": "Sign in",
  "auth.login.switch_to_register": "No account yet? Create one",
  "auth.register.title": "Create an account",
  "auth.register.submit": "Create account",
  "auth.register.switch_to_login": "Already have an account? Sign in",
  "field.email": "Email address",
  "field.password": "Password",
  "field.display_name": "Your name",
  "field.organization_name": "Organization name",
  "field.password.hint": "Use 12 to 128 characters.",
  "error.required": "This field is required.",
  "error.invalid_email": "Enter a valid email address.",
  "error.password_length": "The password must be 12 to 128 characters long.",
  "error.invalid_length": "This value is too long.",
  "error.invalid_credentials": "The email address or password is incorrect.",
  "error.rate_limited": "Too many attempts. Please wait a moment and try again.",
  "error.signup_disabled": "Creating new accounts is currently disabled.",
  "error.email_taken": "An account with this email address already exists.",
  "error.unavailable": "The service is unavailable. Please try again later.",
  "error.unknown_error": "Something went wrong. Please try again.",
  "shell.loading": "Loading…",
  "shell.signed_in": "You are signed in.",
  "shell.sign_out": "Sign out",
  "shell.organization": "Organization",
  "shell.user": "User",
  "shell.app_name_fallback": "Admin",
};

export type MessageKey = keyof typeof en;

export type Messages = Record<MessageKey, string>;
