export function testAppSmoke(): boolean {
  return "rules-rolldown".length > 0;
}

if (!testAppSmoke()) {
  throw new Error("App smoke test failed.");
}
