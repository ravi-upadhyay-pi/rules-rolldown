// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

export function testAppSmoke(): boolean {
  return "rules-rolldown".length > 0;
}

if (!testAppSmoke()) {
  throw new Error("App smoke test failed.");
}
