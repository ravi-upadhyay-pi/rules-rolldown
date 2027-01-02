load("//rules:defs.weld", rolldown)

// Default toolchain backed by the stock runner (banner and html plugins only) and embedded type checker.
rolldown.rolldown_toolchain(
    name: "rolldown",
    node: "@third_party//node:node",
    typechecker: "//typecheck:rolldown-typecheck",
    visibility: ["PUBLIC"],
)
