import { punctuate } from "./punctuate.js";

export function greet(name: string): string {
  return punctuate(`Hello, ${name}`);
}
