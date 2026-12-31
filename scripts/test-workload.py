"""Check the soak test against a real busy checkout in a disposable repo."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from workload import fixture, isolated, verify


class WorkloadTest(unittest.TestCase):
    def test_busy_checkout_needs_a_strict_recheck(self):
        binary = Path("target/release/wb").resolve(strict=True)
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            root, answers = fixture(base, 10, 1, mixed=True)
            env = isolated(base)
            tree = root / "project-0/linked-5"  # Includes ignored files.

            def scan():
                return json.loads(subprocess.check_output(
                    [binary, "scan", "--sizes", "--json", root], cwd=base, env=env, timeout=30))

            with subprocess.Popen(["sleep", "60"], cwd=tree, env=env) as process:
                try:
                    report = scan()
                    self.assertEqual(verify(report, answers, concurrent=True), {str(tree)})
                    with self.assertRaises(AssertionError):
                        verify(report, answers)
                    row = next(item for item in report["items"] if item["name"] == str(tree))
                    row["reason"] = "locked worktree"
                    with self.assertRaises(AssertionError):
                        verify(report, answers, concurrent=True)
                finally:
                    process.terminate()
            self.assertFalse(verify(scan(), answers))


if __name__ == "__main__":
    unittest.main()
