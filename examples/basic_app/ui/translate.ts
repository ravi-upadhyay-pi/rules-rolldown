import messages from "virtual:messages";

/** Looks up a message; the `messages` plugin gathers every `t("…")` at build time. */
export function t(message: string): string {
  return messages[message] ?? message;
}
