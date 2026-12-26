export function createElement(tag, props, children) {
  return { tag, props: props || {}, children };
}

export function render(node) {
  return `<${node.tag}>${node.children ?? ""}</${node.tag}>`;
}
