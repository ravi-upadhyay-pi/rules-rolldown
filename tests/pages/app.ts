import { add } from "./shared";
import "./app.css";

add("app");
import("./lazy").then(({ show }) => show());
