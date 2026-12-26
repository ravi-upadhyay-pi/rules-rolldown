// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

import { render } from "react";
import { GreetingButton } from "@app/ui";
import { StatusBadge } from "@app/ui/badge";

export function mountApp(): string {
  return render(GreetingButton(StatusBadge("ready")));
}

console.log(mountApp());
