"""Tests for weave.py, the hub's checker for WeaverOS apps. The same
example apps and conformance files are run by the phone's Rust tests."""

import glob
import os
import unittest

import weave

HERE = os.path.dirname(os.path.abspath(__file__))
APPS = os.path.join(HERE, "..", "weave")


def run_texts(src):
    prog = weave.compile_app(src)
    host = weave.TestHost()
    vm = weave.Vm(prog, host, 1)
    vm.run_top()
    host.drawing = True
    vm.call("draw", [])
    return host.texts


def error_cases():
    with open(os.path.join(APPS, "tests", "errors.txt"), encoding="utf-8") as f:
        text = f.read()
    cases = []
    for line in text.splitlines(keepends=True):
        if line.startswith("=== "):
            cases.append([line[4:].strip(), ""])
        elif cases:
            cases[-1][1] += line
    return cases


class WeaveTest(unittest.TestCase):
    def test_example_apps_pass_the_checker(self):
        paths = sorted(glob.glob(os.path.join(APPS, "*.wapp")) + glob.glob(os.path.join(APPS, "more", "*.wapp")))
        self.assertGreaterEqual(len(paths), 6)
        for p in paths:
            with open(p, encoding="utf-8") as f:
                problem, _ = weave.check(f.read())
            self.assertIsNone(problem, p)

    def test_conformance(self):
        with open(os.path.join(APPS, "tests", "conformance.wapp"), encoding="utf-8") as f:
            got = run_texts(f.read())
        with open(os.path.join(APPS, "tests", "conformance.txt"), encoding="utf-8") as f:
            want = f.read().splitlines()
        self.assertEqual(got, want)

    def test_errors(self):
        for want, src in error_cases():
            problem, _ = weave.check(src)
            self.assertEqual(problem, want, src)

    def test_header(self):
        self.assertEqual(weave.header("// name: Tip calc\nlet x = 1", "name"), "Tip calc")
        self.assertIsNone(weave.header("let x = 1\n// name: no", "name"))


if __name__ == "__main__":
    unittest.main()
