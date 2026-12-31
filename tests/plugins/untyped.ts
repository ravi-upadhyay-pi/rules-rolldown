import { typed } from "./typed";

// @ts-expect-error The typings of a plugin are for targets that attach it, and this one does not.
export type Leaked = Evaluated;

export const label = `label: ${typed}`;
