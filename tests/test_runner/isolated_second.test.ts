import "./styled.css";
import assert from "node:assert/strict";

const page = globalThis as Record<string, unknown>;

// The other test ran in the same process, but not in the same window or JavaScript context.
assert.equal(page["shared"], undefined);
assert.equal(document.title, "");
assert.equal("leaked" in [], false);

// Files of the test have the same origin as the page.
const response = await fetch("/data/greeting.txt");
assert.equal(response.status, 200);
assert.equal((await response.text()).trim(), "hello");
assert.equal((await fetch(new URL("missing.txt", location.href))).status, 404);

// Dynamic imports share modules with static ones.
const { count } = await import("./counter");
const again = await Promise.all([import("./counter"), import("./counter")]);
assert.deepEqual([count(), ...again.map((module) => module.count())], [1, 2, 3]);

document.body.innerHTML = '<p class="styled"></p>';
const { color } = getComputedStyle(document.querySelector(".styled")!);
assert.equal(color, process.env["EXPECTED_COLOR"] ?? "red");
