import assert from "node:assert/strict";
import { clock } from "@demo/clock";
import ms from "ms";
import { useState } from "react";
import { renderToString } from "react-dom/server";

function Counter() {
  const [count] = useState(3);
  return <b>{count}</b>;
}

// Hooks only work when `react-dom` and this file share one `react`.
assert.equal(renderToString(<Counter />), "<b>3</b>");
assert.deepEqual([ms, clock], ["ms 3.0.0", "clock with ms 2.1.3"]);
