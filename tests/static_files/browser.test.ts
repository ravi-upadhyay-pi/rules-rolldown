const response = fetch("/add.wasm");
const type = (await response).headers.get("Content-Type");
if (type !== "application/wasm") throw new Error(`unexpected type ${type}`);
const { instance } = await WebAssembly.instantiateStreaming(response);
if ((instance.exports.add as Function)(2, 3) !== 5) throw new Error("wrong sum");

const image = new Image();
image.src = "/img/pixel.webp";
await image.decode();
