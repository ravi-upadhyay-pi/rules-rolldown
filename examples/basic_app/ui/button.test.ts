// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

// Runs in happy-dom by default.
import { tagLabel } from "./internal";

export function testInternalTag(): boolean {
  return tagLabel("unit", "ok") === "[rules-rolldown:unit] ok";
}

if (!testInternalTag()) {
  throw new Error("Expected internal tag helper to format label.");
}
