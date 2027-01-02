import assert from "node:assert/strict";
import { unstable_now } from "scheduler";

assert.equal(typeof unstable_now, "function");
