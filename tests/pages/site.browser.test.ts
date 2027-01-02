/** Opens a page in a frame and waits for the element `selector`. */
async function open(url: string, selector: string): Promise<HTMLElement> {
  const frame = document.createElement("iframe");
  frame.src = url;
  document.body.append(frame);
  for (let attempt = 0; attempt < 200; attempt++) {
    const element = frame.contentDocument?.querySelector<HTMLElement>(selector);
    if (element) return element;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`${url} has no ${selector}: ${frame.contentDocument?.documentElement.outerHTML}`);
}

async function expectStyle(url: string, selector: string, color: string) {
  const element = await open(url, selector);
  const style = element.ownerDocument.defaultView!.getComputedStyle(element);
  if (style.color !== color) throw new Error(`${url}: ${selector} is ${style.color}`);
  if (style.width !== "10px") throw new Error(`${url}: ${selector} lacks the shared style`);
  const image = style.backgroundImage.slice(5, -2);
  for (const file of [image, element.dataset.image!]) {
    if (!(await fetch(file)).ok) throw new Error(`${url}: no ${file}`);
  }
}

for (const site of ["/absolute", "/relative", "/script"]) {
  await expectStyle(`${site}/index.html`, ".app", "rgb(2, 2, 2)");
  await expectStyle(`${site}/index.html`, ".lazy", "rgb(3, 3, 3)");
}
for (const site of ["/absolute", "/relative"]) {
  await expectStyle(`${site}/admin/index.html`, ".admin", "rgb(4, 4, 4)");
}

// The color was right when the element was added, not only after a while.
const lazy = await open("/absolute/index.html", ".lazy");
if (lazy.dataset.color !== "rgb(3, 3, 3)") throw new Error(`flashed as ${lazy.dataset.color}`);
