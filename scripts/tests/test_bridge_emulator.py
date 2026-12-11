import sys
import unittest
from pathlib import Path
from unittest.mock import patch
from subprocess import CompletedProcess

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import bridge_emulator as bridge


class BridgeCleanupTests(unittest.TestCase):
    def tearDown(self):
        bridge.owned_forwards.clear()

    def test_idle_stop_does_not_run_cleanup_or_signal(self):
        with patch.object(bridge, 'get_running_pid', return_value=None), \
                patch.object(bridge.subprocess, 'run') as run, \
                patch.object(bridge.os, 'kill') as kill:
            bridge.cmd_stop(None)
            run.assert_not_called()
            kill.assert_not_called()

    def test_cleanup_removes_only_matching_owned_forward(self):
        bridge.owned_forwards.update({
            ('emulator-5554', 'tcp:59152', 'tcp:49152'),
            ('emulator-5554', 'tcp:59153', 'tcp:49153'),
        })
        lines = ('emulator-5554 tcp:59152 tcp:49152\n'
                 'emulator-5554 tcp:59153 tcp:9999\n'
                 'emulator-5556 tcp:59154 tcp:49152\n')
        with patch.object(bridge.subprocess, 'run', side_effect=[
            CompletedProcess([], 0, stdout=lines), CompletedProcess([], 0)
        ]) as run:
            bridge.cleanup_local_services()
        self.assertEqual(len(run.call_args_list), 2)
        self.assertEqual(run.call_args.args[0],
                         ['adb', '-s', 'emulator-5554', 'forward', '--remove', 'tcp:59152'])
        self.assertFalse(bridge.owned_forwards)

    def test_forward_requests_no_replace(self):
        with patch.object(bridge.subprocess, 'run',
                          return_value=CompletedProcess([], 0)) as run:
            bridge.add_bridge_adb_forward('emulator-5554', 59152, 49152)
        self.assertIn('--no-rebind', run.call_args.args[0])
        self.assertEqual(bridge.owned_forwards, {('emulator-5554', 'tcp:59152', 'tcp:49152')})

    def test_default_does_not_select_an_attached_physical_device(self):
        result = CompletedProcess([], 0, stdout='List of devices attached\nphysical-tv\tdevice\n')
        with patch.object(bridge.subprocess, 'run', return_value=result):
            self.assertIsNone(bridge.get_target_device())


if __name__ == '__main__':
    unittest.main()
