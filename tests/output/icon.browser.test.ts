import { icon, spaced } from "./icon";

if (!icon.startsWith("data:image/svg+xml,")) throw new Error(`not text: ${icon}`);
if (!spaced.startsWith("data:image/svg+xml;base64,")) throw new Error(`not Base64: ${spaced}`);

/** Fails unless `element` shows the whole image, whose size is 24 by 16. */
async function expectImage(context: string, element: HTMLElement) {
  document.body.append(element);
  for (let attempt = 0; attempt < 50; attempt++) {
    const { width, height } = element.getBoundingClientRect();
    if (width === 24 && height === 16) return;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`${context} does not show the image`);
}

function styled(css: string): HTMLElement {
  const element = document.createElement("span");
  element.style.cssText = `display: inline-block; content: ${css}`;
  return element;
}

for (const url of [icon, spaced]) {
  const markup = document.createElement("div");
  markup.innerHTML = `<img src="${url}"><img src='${url}'><img srcset="${url} 1x">`;
  const [double, single, srcset] = [...markup.querySelectorAll("img")];
  await expectImage("src in double quotes", double!);
  await expectImage("src in single quotes", single!);
  await expectImage("srcset", srcset!);
  await expectImage("url() in double quotes", styled(`url("${url}")`));
  await expectImage("url() in single quotes", styled(`url('${url}')`));
  await expectImage("url() without quotes", styled(`url(${url})`));
}
