"use client";

import { useState } from "react";
import { greet } from "greeting";
import { t } from "./translate";
import { countPress } from "./counter";
import "./button.css";

export function GreetingButton({ name }: { name: string }) {
  const [presses, setPresses] = useState(0);
  return (
    <button className="button" onClick={() => setPresses(countPress())}>
      {greet(name)} {t("Pressed")}: {presses}
    </button>
  );
}
