# Shared expectations for the tests: each raises naming the first failed expectation, so a test's
# `def main() raises` exits nonzero with that name.

from num import fixed


def expect(cond: Bool, name: String) raises:
    if not cond:
        raise Error("FAILED: " + name)


def expect_eq(got: String, want: String, name: String) raises:
    if got != want:
        raise Error("FAILED: " + name + "\n  got:  " + got + "\n  want: " + want)


def expect_int(got: Int, want: Int, name: String) raises:
    if got != want:
        raise Error("FAILED: " + name + ": got " + String(got) + ", want " + String(want))


def expect_near(got: Float64, want: Float64, tol: Float64, name: String) raises:
    if not (abs(got - want) <= tol):
        raise Error("FAILED: " + name + ": got " + String(got) + ", want " + String(want) + " +- " + String(tol))


def f4list(xs: List[Float64]) -> String:
    var s = String()
    for i in range(len(xs)):
        if i > 0:
            s += " "
        s += fixed(xs[i], 4)
    return s


def ilist(xs: List[Int]) -> String:
    var s = String()
    for i in range(len(xs)):
        if i > 0:
            s += " "
        s += String(xs[i])
    return s
