// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

import { createElement } from "react";
import { formatGreeting } from "../shared/format";
import { tagLabel } from "./internal";

declare const __DEV__: boolean;

export function GreetingButton(name: string) {
  const modeLabel = __DEV__ ? "dev" : "prod";
  return createElement(
    "button",
    { mode: modeLabel },
    tagLabel(modeLabel, formatGreeting(name)),
  );
}
