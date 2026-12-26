// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

// Unexported internal helper protected by the `exports` boundary of `@app/ui`.
export const UI_PREFIX: string = "rules-rolldown";

export function tagLabel(kind: string, label: string): string {
  return `[${UI_PREFIX}:${kind}] ${label}`;
}
