"""Physical-memory evidence must identify the owned process and valid units."""
import copy
import io
import json
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from mac_process_memory import footprint_summary, require_released_surfaces, sample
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
            def memory(pid, path, *, deadline):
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

            def delayed_sample(_pid, _path, *, deadline):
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


if __name__ == '__main__':
    unittest.main()
