import { tagLabel } from "./internal";

export function StatusBadge(status: string): string {
  return tagLabel("badge", status);
}
