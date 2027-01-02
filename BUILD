repo(
    name: "rules_rolldown",
    toolchains: [
        "@third_party//:rust",
        "@rules_rolldown//examples/basic_app:toolchain",
        "@rules_rolldown//rules:rolldown",
    ],
    config: {
        rolldown: {
            node: "@third_party//node:node",
        },
    },
)

local_repo(
    name: "rules_rolldown",
    path: ".",
)

git_dep(
    name: "weld_rules",
    url: "https://github.com/ravi-upadhyay-pi/weld.git",
    branch: "main",
)

git_dep(
    name: "third_party",
    url: "https://github.com/ravi-upadhyay-pi/third-party.git",
    rev: "82713ab70a5deee8e6b92112941303ed36c7948e",
)

// Names for other repositories: the npm tool, and the crate that custom plugins are written against.
alias(
    name: "npm",
    actual: "//npm:rolldown-npm",
    visibility: ["PUBLIC"],
)

alias(
    name: "plugin_sdk",
    actual: "//plugin_api:plugin_api",
    visibility: ["PUBLIC"],
)
