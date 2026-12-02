import unittest

from bench_profile import ctxt_switches, summarize_strace

LINES = [
    '[pid 10] write(7, "\\0\\0\\0"..., 32768) = 32768\n',
    '[pid 10] write(7, "\\0\\0\\0"..., 32768) = 32768\n',
    '10 sendto(8, "ab", 2, 0, NULL, 0) = 2\n',
    '[pid 11] write(7, "x"..., 100) = -1 EAGAIN (Resource temporarily unavailable)\n',
    "[pid 11] write(7, \"x\"..., 4096 <unfinished ...>\n",
    '[pid 11] <... write resumed>) = 4096\n',
    '10 read(5, "", 65536) = 0\n',
    "+++ exited with 0 +++\n",
]


class SummarizeStrace(unittest.TestCase):
    def test_counts_successful_calls_per_syscall_and_size(self):
        got = summarize_strace(LINES)
        self.assertEqual(got["write"]["count"], 3)
        self.assertEqual(got["write"]["bytes"], 32768 * 2 + 4096)
        self.assertEqual(got["write"]["sizes"][32768], 2)
        self.assertEqual(got["write"]["sizes"][4096], 1)
        self.assertEqual(got["sendto"]["sizes"], {2: 1})

    def test_ignores_failed_and_empty_calls(self):
        got = summarize_strace(LINES)
        self.assertNotIn(100, got["write"]["sizes"])
        self.assertNotIn("read", got)


class CtxtSwitches(unittest.TestCase):
    def test_reads_voluntary_and_nonvoluntary_counts(self):
        status = "Name:\tchisel\nvoluntary_ctxt_switches:\t120\nnonvoluntary_ctxt_switches:\t7\n"
        self.assertEqual(ctxt_switches(status), (120, 7))


if __name__ == "__main__":
    unittest.main()
