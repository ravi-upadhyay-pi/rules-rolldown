import { mountApp } from "./main.js";

export function testAppMounts() {
  return mountApp().includes("rules-rolldown");
}
