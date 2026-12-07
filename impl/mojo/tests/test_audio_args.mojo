# terminal.md 1 step 1 and conformance 23: the --bufsize arguments.

from check import expect, expect_int, expect_eq
from audio_args import take_device_args


def run(args: List[String]) -> String:
    var d = take_device_args(args)
    var s = String(d.bufsize) + "|" + String(len(d.args))
    for e in d.errors:
        s += "|" + e
    return s


def main() raises:
    expect_eq(run(["maqam-live", "--bufsize=abc"]), "64|1|Failed to parse: invalid digit found in string", "23 --bufsize=abc keeps 64")
    expect_eq(run(["maqam-live", "--bufsize= 128 "]), "128|1", "23 --bufsize= 128  uses 128")
    expect_eq(run(["maqam-live", "--bufsize=-1"]), "64|1|Failed to parse: invalid digit found in string", "23 --bufsize=-1")
    expect_eq(run(["maqam-live", "--bufsize="]), "64|1|Failed to parse: cannot parse integer from empty string", "empty value")
    expect_eq(run(["maqam-live", "--bufsize=4294967296"]), "64|1|Failed to parse: number too large to fit in target type", "too large")
    expect_eq(run(["maqam-live", "--bufsize=+32", "x", "--bufsize=256"]), "256|2", "the last value wins, taken out anywhere")
    expect_eq(run(["maqam-live", "--bufsize", "128"]), "64|3", "--bufsize with a space is not the option")
    print("test_audio_args: ok")
