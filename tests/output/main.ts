import { useState } from "react";
import { Size } from "./size";

export const unused = "unused export";

if (process.env.NODE_ENV !== "production") console.log("development checks");
console.log(typeof useState, String(Size.Large));
