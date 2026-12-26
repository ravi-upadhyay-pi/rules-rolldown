// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

import { tagLabel } from "./internal";

export function StatusBadge(status: string): string {
  return tagLabel("badge", status);
}
