"""Physical-memory evidence must identify the owned process and valid units."""
import copy
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from mac_process_memory import footprint_summary, require_live_child, require_released_surfaces, sample
from measure_resource_lifecycle import Checkpoints
from test_measure_resource_lifecycle import snapshot


def fixture():
    return dict(unit='byte', **{'bytes per unit': 1}, errors=[], warnings=[],
                processes=[dict(pid=123, name='owned', footprint=100000,
                                categories={'IOSurface': dict(dirty=4096, swapped=0,
                                    clean=0, reclaimable=0, wired=0, regions=1)})])


class PhysicalMemory(unittest.TestCase):
    def test_closed_surface_check_rejects_incomplete_accounting_and_missing_samples(self):
        rows = [dict(cycle=1, physical_memory=dict(categories={})),
                dict(cycle=2, physical_memory=dict(categories={}))]
        require_released_surfaces(rows)
        with self.assertRaises(ValueError):
            require_released_surfaces([])
        for field in ('regions', 'dirty', 'swapped', 'wired', 'reclaimable', 'clean'):
            bad = copy.deepcopy(rows)
            bad[0]['physical_memory']['categories']['IOSurface'] = {field: 1}
            with self.assertRaisesRegex(ValueError, 'Unsupported IOSurface accounting fields'):
                require_released_surfaces(bad)

    def test_empty_mappings_are_distinct_from_bytes_and_cannot_grow(self):
        empty = dict(dirty=0, swapped=0, clean=0, reclaimable=0, wired=0, regions=4)
        rows = [dict(cycle=i, physical_memory=dict(categories={'IOSurface': dict(empty)})) for i in range(1, 5)]
        require_released_surfaces(rows)
        for field in ('dirty', 'swapped', 'clean', 'reclaimable', 'wired'):
            bad = copy.deepcopy(rows)
            bad[-1]['physical_memory']['categories']['IOSurface'][field] = 1
            with self.assertRaisesRegex(ValueError, 'bytes remain'):
                require_released_surfaces(bad)
        bad = copy.deepcopy(rows)
        bad[-1]['physical_memory']['categories']['IOSurface']['regions'] = 5
        with self.assertRaisesRegex(ValueError, 'mappings grew'):
            require_released_surfaces(bad)

    def test_identity_units_diagnostics_and_categories_are_required(self):
        good = fixture()
        result = footprint_summary(good, 123)
        self.assertEqual(result['footprint_bytes'], 100000)
        self.assertEqual(result['categories']['IOSurface']['dirty'], 4096)
        changes = [lambda r: r.update(unit='KiB'),
                   lambda r: r.update({'bytes per unit': True}),
                   lambda r: r.update(errors=['denied']),
                   lambda r: r.pop('warnings'),
                   lambda r: r.update(warnings=['partial']),
                   lambda r: r['processes'].append(copy.deepcopy(r['processes'][0])),
                   lambda r: r['processes'][0].update(pid=124),
                   lambda r: r['processes'][0].update(footprint=-1),
                   lambda r: r['processes'][0].update(categories={}),
                   lambda r: r['processes'][0]['categories']['IOSurface'].update(dirty=-1),
                   lambda r: r['processes'][0]['categories']['IOSurface'].pop('wired')]
        for change in changes:
            bad = copy.deepcopy(good)
            change(bad)
            with self.assertRaises(ValueError):
                footprint_summary(bad, 123)

    def test_raw_outputs_retained_and_vmmap_identity_checked(self):
        with tempfile.TemporaryDirectory() as tmp:
            for pid in (123, 124):
                directory = Path(tmp) / str(pid)
                def run(args, *, stdout, stderr, timeout):
                    if args[0] == '/usr/bin/footprint':
                        self.assertEqual(timeout, 6)
                        self.assertEqual(args[1:3], ['-p', '123'])
                        Path(args[-1]).write_text(json.dumps(fixture()))
                        stdout.write(b'raw footprint output\n')
                    else:
                        self.assertEqual(timeout, 12)
                        self.assertEqual(args, ['/usr/bin/vmmap', '-summary', '123'])
                        stdout.write(f'Process: owned [{pid}]\nPhysical footprint: 100K\n'.encode())
                    return SimpleNamespace(returncode=0)
                with patch('mac_process_memory.subprocess.run', side_effect=run):
                    if pid == 123:
                        result = sample(123, directory)
                        self.assertEqual(result['footprint_bytes'], 100000)
                        self.assertIn('vmmap.stdout', result['artifacts'])
                    else:
                        with self.assertRaisesRegex(ValueError, 'exact owned process'):
                            sample(123, directory)
                self.assertTrue((directory / 'tools.json').exists())
                self.assertTrue((directory / 'footprint.json').exists())

    def test_timeout_keeps_partial_output_and_does_not_acknowledge_child(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / 'application.log'
            log.write_text(f'GPUIO_LIFECYCLE checkpoint (1 {snapshot()})\n')
            samples = []
            checkpoints = Checkpoints(log, samples, cycles=4, physical_memory=True)
            child = SimpleNamespace(pid=123, stdin=io.BytesIO())
            def timeout(args, *, stdout, stderr, timeout):
                stdout.write(b'partial diagnostic\n')
                raise subprocess.TimeoutExpired(args, timeout)
            with patch('measure_resource_lifecycle.subprocess.check_output', return_value='100'), \
                    patch('mac_process_memory.subprocess.run', side_effect=timeout):
                with self.assertRaises(subprocess.TimeoutExpired):
                    checkpoints(child)
            self.assertEqual(child.stdin.getvalue(), b'')
            self.assertEqual(len(samples), 1)
            directory = root / 'physical-memory' / 'cycle-001'
            self.assertEqual((directory / 'footprint.stdout').read_text(), 'partial diagnostic\n')
            self.assertIsNone(json.loads((directory / 'tools.json').read_text())[0]['returncode'])

    def test_vmmap_slow_success_and_invalid_samples_at_checkpoint(self):
        for outcome in ('slow', 'timeout', 'malformed', 'deadline'):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as tmp:
                log = Path(tmp) / 'application.log'
                log.write_text(f'GPUIO_LIFECYCLE checkpoint (1 {snapshot()})\n')
                child = SimpleNamespace(pid=123, stdin=io.BytesIO())
                samples = []
                now = 100

                def rss(_args, *, text, timeout):
                    nonlocal now
                    self.assertEqual(timeout, 2)
                    now += 1
                    return '100'

                def run(args, *, stdout, stderr, timeout):
                    nonlocal now
                    self.assertEqual(child.stdin.getvalue(), b'')
                    if args[0] == '/usr/bin/footprint':
                        self.assertEqual(timeout, 6)
                        now += 2
                        Path(args[-1]).write_text(json.dumps(fixture()))
                    else:
                        self.assertEqual(args, ['/usr/bin/vmmap', '-summary', '123'])
                        self.assertEqual(timeout, 5 if outcome == 'deadline' else 12)
                        stdout.write(b'Process: owned [123]\n')
                        if outcome in ('timeout', 'deadline'):
                            now += timeout
                            raise subprocess.TimeoutExpired(args, timeout)
                        now += 9
                        if outcome == 'slow':
                            stdout.write(b'Physical footprint: 100K\n')
                    return SimpleNamespace(returncode=0)

                with patch('mac_process_memory.time.monotonic', side_effect=lambda: now), \
                        patch('measure_resource_lifecycle.subprocess.check_output', side_effect=rss), \
                        patch('mac_process_memory.subprocess.run', side_effect=run) as commands:
                    checkpoint = Checkpoints(log, samples, cycles=4, physical_memory=True,
                                             timeout=8 if outcome == 'deadline' else 120)
                    if outcome in ('timeout', 'deadline'):
                        with self.assertRaises(subprocess.TimeoutExpired):
                            checkpoint(child)
                    elif outcome == 'malformed':
                        with self.assertRaisesRegex(ValueError, 'exact owned process and footprint'):
                            checkpoint(child)
                    else:
                        checkpoint(child)
                    self.assertEqual(commands.call_count, 2)
                directory = log.parent / 'physical-memory/cycle-001'
                footprint, vmmap = json.loads((directory / 'tools.json').read_text())
                self.assertEqual(footprint['returncode'], 0)
                if outcome == 'slow':
                    self.assertEqual(vmmap['elapsed_seconds'], 9)
                    self.assertEqual(child.stdin.getvalue(), b'continue 1\n')
                    self.assertEqual(samples[0]['physical_memory']['footprint_bytes'], 100000)
                else:
                    self.assertEqual(child.stdin.getvalue(), b'')
                    self.assertNotIn('physical_memory', samples[0])
                    self.assertEqual((directory / 'vmmap.stdout').read_bytes(), b'Process: owned [123]\n')

    def test_audit_finishes_before_acknowledgement(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / 'application.log'
            log.write_text(f'GPUIO_LIFECYCLE checkpoint (1 {snapshot()})\n')
            samples = []
            checkpoints = Checkpoints(log, samples, cycles=4, physical_memory=True)
            child = SimpleNamespace(pid=123, stdin=io.BytesIO())
            def memory(pid, path, *, deadline, admit_retry):
                self.assertEqual(pid, 123)
                self.assertEqual(child.stdin.getvalue(), b'')
                return dict(footprint_bytes=1000)
            with patch('measure_resource_lifecycle.subprocess.check_output', return_value='100'), \
                    patch('mac_process_memory.sample', side_effect=memory):
                checkpoints(child)
            self.assertEqual(samples[0]['physical_memory']['footprint_bytes'], 1000)
            self.assertEqual(child.stdin.getvalue(), b'continue 1\n')

    def test_slow_result_validation_cannot_ack_past_workload_deadline(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / 'application.log'
            log.write_text(f'GPUIO_LIFECYCLE checkpoint (1 {snapshot()})\n')
            child = SimpleNamespace(pid=123, stdin=io.BytesIO())
            now = 100

            def delayed_sample(_pid, _path, *, deadline, admit_retry):
                nonlocal now
                now = deadline
                return dict(footprint_bytes=1000)

            with patch('mac_process_memory.time.monotonic', side_effect=lambda: now), \
                    patch('measure_resource_lifecycle.subprocess.check_output', return_value='100'), \
                    patch('mac_process_memory.sample', side_effect=delayed_sample):
                checkpoint = Checkpoints(log, [], cycles=4, physical_memory=True, timeout=20)
                with self.assertRaisesRegex(TimeoutError, 'Lifecycle deadline expired'):
                    checkpoint(child)
            self.assertEqual(child.stdin.getvalue(), b'')

    def test_retry_only_for_verified_timeout_on_held_checkpoint(self):
        diagnostic = (
            b'collectVMpageStatistics: error in mach_vm_page_range_query (ipc/send) invalid destination port\n'
            b"mapped_memory_resume_target: can't suspend failed  (ipc/mig) server died\n"
            b'vmmap[456]: task_stop_peeking failed. ((ipc/mig) server died)\n'
        )
        warning = (
            b"2026-12-05 03:52:40.745 vmmap[456:789] *** task_malloc_get_all_zones: "
            b"can't get target task symbolicator\n"
        )
        for outcome, error, attempts in (
            ('recovered', None, 3),
            ('recovered_with_warning', None, 3),
            ('wrong_warning_pid', subprocess.TimeoutExpired, 2),
            ('wrong_pid', ValueError, 2),
            ('missing_footprint', ValueError, 2),
            ('unknown_diagnostic', subprocess.TimeoutExpired, 2),
            ('retained_surface', ValueError, 2),
            ('exited_before', RuntimeError, 2),
            ('exited_after', RuntimeError, 3),
            ('retry_tainted', ValueError, 3),
            ('wrong_retry_pid', ValueError, 3),
            ('retry_timeout', subprocess.TimeoutExpired, 3),
            ('used_budget', subprocess.TimeoutExpired, 2),
        ):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as tmp:
                log = Path(tmp) / 'application.log'
                log.write_text(f'GPUIO_LIFECYCLE checkpoint (1 {snapshot()})\n')
                samples = []
                checkpoint = Checkpoints(log, samples, cycles=4, physical_memory=True)
                checkpoint.vmmap_retried = outcome == 'used_budget'
                child = SimpleNamespace(pid=123, stdin=io.BytesIO())
                vmmap_count = 0
                preface = {
                    'recovered_with_warning': warning * 4,
                    'wrong_warning_pid': warning + warning.replace(b'[456:', b'[457:'),
                }.get(outcome, b'')
                diagnostic_bytes = preface + diagnostic
                if outcome == 'unknown_diagnostic':
                    diagnostic_bytes += b'Unknown inspection error\n'

                def run(args, *, stdout, stderr, timeout):
                    nonlocal vmmap_count
                    self.assertEqual(child.stdin.getvalue(), b'')
                    if args[0] == '/usr/bin/footprint':
                        report = fixture()
                        if outcome != 'retained_surface':
                            report['processes'][0]['categories']['IOSurface']['dirty'] = 0
                        Path(args[-1]).write_text(json.dumps(report))
                    else:
                        vmmap_count += 1
                        retry = vmmap_count == 2
                        self.assertEqual(timeout, 6 if retry else 12)
                        wrong_pid = (outcome == 'wrong_pid' or (retry and outcome == 'wrong_retry_pid'))
                        pid = 124 if wrong_pid else 123
                        stdout.write(f'Process: owned [{pid}]\n'.encode())
                        if outcome != 'missing_footprint':
                            stdout.write(b'Physical footprint: 100K\n')
                        if not retry:
                            stderr.write(diagnostic_bytes)
                            raise subprocess.TimeoutExpired(args, timeout)
                        if outcome == 'retry_tainted':
                            stderr.write(b'Unknown inspection error\n')
                        if outcome == 'retry_timeout':
                            raise subprocess.TimeoutExpired(args, timeout)
                    return SimpleNamespace(returncode=0)

                liveness = {'exited_before': [RuntimeError('Child exited')],
                            'exited_after': [None, RuntimeError('Child exited')]}
                with patch('measure_resource_lifecycle.subprocess.check_output', return_value='100'), \
                        patch('mac_process_memory.subprocess.run', side_effect=run) as tools, \
                        patch('mac_process_memory.require_live_child', side_effect=liveness.get(outcome)) as live:
                    if error is None:
                        checkpoint(child)
                        self.assertEqual(live.call_args_list[0].args, (123,))
                        self.assertEqual(live.call_args_list[1].args, (123,))
                        self.assertEqual(live.call_count, 2)
                    else:
                        with self.assertRaises(error):
                            checkpoint(child)
                    self.assertEqual(tools.call_count, attempts)
                directory = log.parent / 'physical-memory/cycle-001'
                self.assertEqual((directory / 'vmmap.stderr').read_bytes(), diagnostic_bytes)
                tools = json.loads((directory / 'tools.json').read_text())
                self.assertTrue(tools[1]['timed_out'])
                self.assertNotIn('timed_out', tools[0])
                if outcome == 'retry_timeout':
                    self.assertTrue(tools[2]['timed_out'])
                if error is None:
                    self.assertEqual(child.stdin.getvalue(), b'continue 1\n')
                    accepted = samples[0]['physical_memory']['artifacts']
                    self.assertIn('footprint.json', accepted)
                    self.assertIn('vmmap-retry/vmmap.stdout', accepted)
                    self.assertNotIn('vmmap.stdout', accepted)
                    self.assertEqual([tool['returncode'] for tool in tools], [0, None, 0])
                    self.assertNotIn('timed_out', tools[2])
                    self.assertTrue(checkpoint.vmmap_retried)
                else:
                    self.assertEqual(child.stdin.getvalue(), b'')
                    self.assertNotIn('physical_memory', samples[0])

    def test_owned_child_liveness_observation_does_not_reap(self):
        with subprocess.Popen([sys.executable, '-c', 'input(); raise SystemExit(17)'],
                              stdin=subprocess.PIPE) as child:
            require_live_child(child.pid)
            child.stdin.write(b'finish\n')
            child.stdin.close()
            deadline = time.monotonic() + 5
            with self.assertRaisesRegex(RuntimeError, 'owned checkpoint process exited'):
                while True:
                    require_live_child(child.pid)
                    if time.monotonic() >= deadline:
                        self.fail('The released child never reported exit')
                    time.sleep(0.005)
            with self.assertRaisesRegex(RuntimeError, 'owned checkpoint process exited'):
                require_live_child(child.pid)
            pid, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            self.assertEqual(pid, child.pid)
            self.assertEqual(child.returncode, 17)
            self.assertGreater(usage.ru_maxrss, 0)


if __name__ == '__main__':
    unittest.main()
