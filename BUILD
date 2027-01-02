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
    rev: "caa08e435bed3a06bd575de8087b2d8ecf0262e7",
)

git_dep(
    name: "third_party",
    url: "https://github.com/ravi-upadhyay-pi/third-party.git",
    rev: "00cd2aa540692bfc2ab4807b925be01a0069388d",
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
