// generated from tokens.json by scripts/generate.ts; do not edit
export const tokens = {
  "color": {
    "light": {
      "surface": "#f8fafc",
      "surface-raised": "#ffffff",
      "surface-sunken": "#f1f5f9",
      "text": "#0f172a",
      "text-muted": "#475569",
      "text-inverse": "#f8fafc",
      "border": "#e2e8f0",
      "border-strong": "#94a3b8",
      "accent": "#2563eb",
      "accent-hover": "#1d4ed8",
      "accent-contrast": "#ffffff",
      "danger": "#b91c1c",
      "danger-contrast": "#ffffff",
      "success": "#15803d",
      "success-contrast": "#ffffff",
      "warning": "#b45309",
      "warning-contrast": "#ffffff",
      "focus": "#2563eb"
    },
    "dark": {
      "surface": "#0f172a",
      "surface-raised": "#1e293b",
      "surface-sunken": "#020617",
      "text": "#f1f5f9",
      "text-muted": "#94a3b8",
      "text-inverse": "#0f172a",
      "border": "#334155",
      "border-strong": "#64748b",
      "accent": "#60a5fa",
      "accent-hover": "#93c5fd",
      "accent-contrast": "#0f172a",
      "danger": "#f87171",
      "danger-contrast": "#0f172a",
      "success": "#4ade80",
      "success-contrast": "#0f172a",
      "warning": "#fbbf24",
      "warning-contrast": "#0f172a",
      "focus": "#60a5fa"
    }
  },
  "space": {
    "0": "0rem",
    "1": "0.25rem",
    "2": "0.5rem",
    "3": "0.75rem",
    "4": "1rem",
    "5": "1.25rem",
    "6": "1.5rem",
    "8": "2rem",
    "10": "2.5rem",
    "12": "3rem",
    "16": "4rem"
  },
  "radius": {
    "none": "0",
    "sm": "0.25rem",
    "md": "0.375rem",
    "lg": "0.5rem",
    "full": "9999px"
  },
  "font": {
    "family": {
      "sans": "system-ui, -apple-system, \"Segoe UI\", Roboto, \"Helvetica Neue\", Arial, sans-serif",
      "mono": "ui-monospace, SFMono-Regular, Menlo, Consolas, \"Liberation Mono\", monospace"
    },
    "size": {
      "xs": "0.75rem",
      "sm": "0.875rem",
      "md": "1rem",
      "lg": "1.125rem",
      "xl": "1.25rem",
      "2xl": "1.5rem"
    },
    "weight": {
      "regular": 400,
      "medium": 500,
      "bold": 650
    },
    "leading": {
      "tight": 1.25,
      "normal": 1.5,
      "relaxed": 1.75
    }
  },
  "shadow": {
    "sm": "0 1px 2px 0 rgb(15 23 42 / 0.08)",
    "md": "0 4px 8px -2px rgb(15 23 42 / 0.12), 0 2px 4px -2px rgb(15 23 42 / 0.08)"
  },
  "size": {
    "content-narrow": "26rem",
    "content": "72rem"
  }
} as const;

export type ThemeName = "light" | "dark";

export type ColorToken = "surface" | "surface-raised" | "surface-sunken" | "text" | "text-muted" | "text-inverse" | "border" | "border-strong" | "accent" | "accent-hover" | "accent-contrast" | "danger" | "danger-contrast" | "success" | "success-contrast" | "warning" | "warning-contrast" | "focus";
