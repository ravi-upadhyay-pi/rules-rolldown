import { render } from "react";
import { GreetingButton } from "@app/ui";

export function mountApp() {
  return render(GreetingButton("rules-rolldown"));
}
