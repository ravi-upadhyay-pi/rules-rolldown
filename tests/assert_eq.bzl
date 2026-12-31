"""Assertion for load-time tests."""

def assert_eq(left, right, label = "assert_eq"):
    """Fails loading unless both values are equal."""
    if left != right:
        fail("{}: {} != {}".format(label, repr(left), repr(right)))
