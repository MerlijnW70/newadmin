export const LIMITS = {
  password: { min: 12, max: 128 },
  displayName: { min: 1, max: 120 },
  organizationName: { min: 1, max: 120 },
} as const;
