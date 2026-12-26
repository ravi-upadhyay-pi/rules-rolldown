// Runs in happy-dom by default.
import { GreetingButton } from "./button.js";

export function testGreetingLabel() {
  return GreetingButton("Buck2").children === "Hello, Buck2!";
}
