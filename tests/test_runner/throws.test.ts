import { fail } from "./failing_code";

/** Compiling removes this, so the lines below move. */
interface Answer {
  answer: number;
}

console.log("before", { answer: 42 } satisfies Answer);
fail("expected failure");
