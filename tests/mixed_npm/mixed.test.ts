import { src } from "gen_src";
import { manifest } from "gen_manifest";

if (src !== "from generated src") {
  throw new Error(`unexpected src: ${src}`);
}
if (manifest !== "from checked-in src") {
  throw new Error(`unexpected manifest: ${manifest}`);
}
