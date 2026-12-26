import { createElement } from "react";
import { formatGreeting } from "./format.js";

export function GreetingButton(name) {
  const modeLabel = __DEV__ ? "dev" : "prod";
  return createElement("button", { mode: modeLabel }, formatGreeting(name));
}
