import * as withDigest from "scheduler-digest";
import * as sha256Only from "scheduler-sha256-only";
import * as legacy from "scheduler-legacy";

for (const [label, mod] of [
  ["scheduler-digest", withDigest],
  ["scheduler-sha256-only", sha256Only],
  ["scheduler-legacy", legacy],
] as const) {
  if (typeof mod.unstable_now !== "function") {
    throw new Error(`${label} did not export unstable_now`);
  }
}
