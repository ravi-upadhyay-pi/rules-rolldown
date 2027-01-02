import { greeting, sum, view } from "./evaluated";
import { typed } from "./typed";
import { label } from "./untyped";

const own: Evaluated = <i>own</i>;
const actual = [sum, greeting, view, typed, label, own];
const expected = ["3", "HELLO", "<p>HELLO</p>", "<b>typed</b>", "label: <b>typed</b>", "<i>own</i>"];
if (actual.join() !== expected.join()) throw new Error(`got ${actual.join()}`);
