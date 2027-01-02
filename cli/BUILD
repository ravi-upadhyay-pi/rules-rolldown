load("@weld_rules//rules/rust:defs.weld", rust)

rust.binary(
    name: "rolldown-runner",
    crate: "rolldown_runner",
    root: "src/main.rs",
    srcs: ["src/main.rs"],
    edition: "2024",
    flags: ["-C", "strip=symbols"],
    deps: ["//plugins/banner:banner", "//plugins/html:html", "//runner:runner"],
    visibility: ["PUBLIC"],
)
