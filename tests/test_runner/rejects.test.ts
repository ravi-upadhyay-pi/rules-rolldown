import { fail } from "./failing_code";

Promise.resolve().then(() => fail("nobody handles this"));
