// generated from tokens.json by scripts/generate.ts; do not edit
export const tokens = {
  "color": {
    "surface": "#f8fafc",
    "surface-raised": "#ffffff",
    "surface-sunken": "#f1f5f9",
    "text": "#0f172a",
    "text-muted": "#64748b",
    "text-inverse": "#f8fafc",
    "border": "#e2e8f0",
    "border-strong": "#64748b",
    "accent": "#4f46e5",
    "accent-hover": "#4338ca",
    "accent-contrast": "#ffffff",
    "danger": "#b91c1c",
    "danger-contrast": "#ffffff",
    "success": "#15803d",
    "success-contrast": "#ffffff",
    "warning": "#b45309",
    "warning-contrast": "#ffffff",
    "focus": "#6366f1",
    "discount": "#be123c",
    "discount-surface": "#fff1f2",
    "optional": "#92400e",
    "optional-surface": "#fffbeb",
    "selected": "#4f46e5",
    "selected-surface": "#eef2ff",
    "selected-contrast": "#ffffff",
    "saving": "#047857",
    "saving-surface": "#ecfdf5"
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
    "xl": "0.75rem",
    "full": "9999px"
  },
  "font": {
    "family": {
      "sans": "Inter, system-ui, -apple-system, \"Segoe UI\", Roboto, \"Helvetica Neue\", Arial, sans-serif",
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
    "content": "72rem",
    "content-wide": "80rem",
    "line-qty": "10.25rem",
    "line-price": "8.125rem",
    "line-vat": "5rem",
    "line-net": "7.75rem",
    "line-action": "2.25rem",
    "line-description-min": "11.25rem",
    "totals": "18.5rem"
  },
  "breakpoint": {
    "narrow": "48rem",
    "wide": "70rem"
  }
} as const;

export type ColorToken = "surface" | "surface-raised" | "surface-sunken" | "text" | "text-muted" | "text-inverse" | "border" | "border-strong" | "accent" | "accent-hover" | "accent-contrast" | "danger" | "danger-contrast" | "success" | "success-contrast" | "warning" | "warning-contrast" | "focus" | "discount" | "discount-surface" | "optional" | "optional-surface" | "selected" | "selected-surface" | "selected-contrast" | "saving" | "saving-surface";
