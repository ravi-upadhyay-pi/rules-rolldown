import assert from "node:assert/strict";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { GreetingButton } from "@app/ui";
import { countPress } from "./counter";

(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
const root = document.getElementById("root")!;

await act(async () => createRoot(root).render(<GreetingButton name="test" />));
assert.equal(root.textContent, "Hello, test! PRESSED: 0");

// The test and the button share one copy of the private counter.
countPress();
await act(async () => root.querySelector("button")!.click());
assert.equal(root.textContent, "Hello, test! PRESSED: 2");
// Incremental benchmark touch.
