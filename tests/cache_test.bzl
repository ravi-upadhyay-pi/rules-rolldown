"""Checks which files each action reads, and so which edits invalidate its cache."""

load("@bazel_skylib//lib:unittest.bzl", "analysistest", "asserts")

def _action_inputs_test_impl(ctx):
    env = analysistest.begin(ctx)
    actions = [
        action
        for action in analysistest.target_actions(env)
        if action.mnemonic == ctx.attr.mnemonic
    ]
    asserts.true(env, actions, "no %s action" % ctx.attr.mnemonic)
    for action in actions:
        paths = [file.short_path for file in action.inputs.to_list()]
        for expected in ctx.attr.reads:
            asserts.true(env, _contains(paths, expected), "%s does not read %s" % (ctx.attr.mnemonic, expected))
        for unexpected in ctx.attr.ignores:
            asserts.false(env, _contains(paths, unexpected), "%s reads %s" % (ctx.attr.mnemonic, unexpected))
    return analysistest.end(env)

def _contains(paths, text):
    return any([text in path for path in paths])

action_inputs_test = analysistest.make(
    _action_inputs_test_impl,
    attrs = {
        "mnemonic": attr.string(mandatory = True),
        "reads": attr.string_list(),
        "ignores": attr.string_list(),
    },
)
