"""Explicit macOS OS-memory audit of a collector-owned, checkpointed process.

Keep this outside responsiveness measurements. These tools may suspend/sample
the process. Their categories are OS accounting, not a complete Metal census.
"""
from contextlib import closing
import hashlib
import json
import math
import os
from pathlib import Path
import re
import select
import subprocess
import time


def footprint_summary(document, pid):
    if (document.get('unit') != 'byte' or type(document.get('bytes per unit')) is not int
            or document['bytes per unit'] != 1):
        raise ValueError('Unsupported footprint units')
    if document.get('errors') != [] or document.get('warnings') != []:
        raise ValueError('Footprint reported errors/warnings or omitted diagnostics')
    processes = document.get('processes', [])
    if len(processes) != 1 or type(processes[0].get('pid')) is not int or processes[0]['pid'] != pid:
        raise ValueError('Footprint did not identify the exact owned process')
    process = processes[0]
    value = process.get('footprint')
    if type(value) is not int or value <= 0:
        raise ValueError('Missing positive physical footprint')
    categories = process.get('categories')
    if not isinstance(categories, dict) or not categories:
        raise ValueError('Missing footprint categories')
    for name, values in categories.items():
        if not name or not isinstance(values, dict):
            raise ValueError('Invalid footprint category')
        for field in ('dirty', 'swapped', 'clean', 'reclaimable', 'wired', 'regions'):
            if type(values.get(field)) is not int or values[field] < 0:
                raise ValueError('Missing or invalid footprint category accounting')
    return dict(pid=pid, name=process.get('name'), footprint_bytes=value, categories=categories)


def require_released_surfaces(samples):
    """Require zero IOSurface bytes and no growth in empty mapping counts.

    The macOS15 CI runner reports fixed zero-byte mappings after close.
    Regions count address-space mappings, not resident/dirty/wired bytes.
    Retain those counts and reject growth; neither result is a complete census
    of GPU allocations or proof of native object retirement by itself.
    """
    if not samples:
        raise ValueError('No closed-window physical-memory samples')
    fields = ('dirty', 'swapped', 'clean', 'reclaimable', 'wired')
    baseline_regions = None
    for sample in samples:
        regions = 0
        for name, values in sample['physical_memory']['categories'].items():
            if 'iosurface' not in name.lower():
                continue
            if set(values) != {*fields, 'regions'}:
                raise ValueError('Unsupported IOSurface accounting fields')
            if any(type(values[key]) is not int or values[key] < 0 for key in (*fields, 'regions')):
                raise ValueError('Invalid IOSurface accounting values')
            if any(values[key] for key in fields):
                raise ValueError(f'IOSurface bytes remain after closing cycle {sample["cycle"]}')
            regions += values['regions']
        if baseline_regions is None:
            baseline_regions = regions
        elif regions > baseline_regions:
            raise ValueError(f'Empty IOSurface mappings grew after closing cycle {sample["cycle"]}')


def command_timeout(limit, deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError('Lifecycle deadline expired while sampling a closed checkpoint')
    return min(limit, remaining)


def require_live_child(pid):
    # The collector still owns this unreaped child, so its PID cannot be reused.
    if hasattr(os, 'waitid'):
        exited = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is not None
    else:
        # Darwin Python 3.12 exposes kqueue but not waitid. NOTE_EXIT also
        # reports an already exited child without consuming wait4's result.
        event = select.kevent(pid, filter=select.KQ_FILTER_PROC,
                              flags=select.KQ_EV_ADD | select.KQ_EV_ONESHOT,
                              fflags=select.KQ_NOTE_EXIT)
        with closing(select.kqueue()) as queue:
            try:
                exited = bool(queue.control([event], 1, 0))
            except ProcessLookupError:
                exited = True
    if exited:
        raise RuntimeError('The owned checkpoint process exited during memory inspection')


def verify_vmmap(path, pid):
    stdout = path.read_text()
    matches = re.findall(r'^Process:[ \t]+.+\[(\d+)\][ \t]*$', stdout, re.MULTILINE)
    footprints = re.findall(
        r'^Physical footprint:[ \t]+([0-9]+(?:\.[0-9]+)?)[ \t]*(?:[KMGTPE]i?B?|B)?[ \t]*$',
        stdout, re.MULTILINE)
    if matches != [str(pid)] or len(footprints) != 1 or float(footprints[0]) <= 0:
        raise ValueError('vmmap did not identify the exact owned process and footprint')


def lost_map_diagnostic(path):
    """Recognize the exact task-port failure seen by Foundation on macOS 15."""
    symbolicator_warning = re.compile(
        rb'[0-9-]+ [0-9:.]+ vmmap\[(\d+):\d+\] \*\*\* '
        rb"task_malloc_get_all_zones: can't get target task symbolicator\n"
    )
    page_error = b'collectVMpageStatistics: error in mach_vm_page_range_query (ipc/send) invalid destination port\n'
    resume_error = b"mapped_memory_resume_target: can't suspend failed  (ipc/mig) server died\n"
    with path.open('rb') as stderr:
        line = stderr.readline()
        warning_pid = None
        # The runner can emit repeated warnings before the task-port
        # diagnostics. The warnings alone never authorize recovery.
        while warning := symbolicator_warning.fullmatch(line):
            if warning_pid is not None and warning_pid != warning[1]:
                return False
            warning_pid = warning[1]
            line = stderr.readline()
        if line != page_error:
            return False
        while line == page_error:
            line = stderr.readline()
        if line != resume_error:
            return False
        stopped = re.fullmatch(rb'vmmap\[(\d+)\]: task_stop_peeking failed\. \(\(ipc/mig\) server died\)\n',
                               stderr.readline())
        return (stopped is not None and (warning_pid is None or stopped[1] == warning_pid)
                and not stderr.read(1))


def sample(pid, directory, *, deadline=math.inf, admit_retry=None):
    """Caller owns pid and holds the lifecycle checkpoint until this returns.

    The serial commands use at most six seconds for footprint and twelve for
    vmmap, with one bounded retry only upon explicit admission. The remaining
    lifecycle time caps each command. The child holds its closed checkpoint.
    Raw stdout/stderr and footprint JSON survive failure as well as success.
    """
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=False)
    started = time.monotonic()
    results = []

    def run(name, args, limit, output):
        timeout = command_timeout(limit, deadline)
        stdout_path, stderr_path = (output / f'{name}.{stream}' for stream in ('stdout', 'stderr'))
        result = dict(tool=name, command=args, timeout_seconds=timeout, returncode=None,
                      stdout=str(stdout_path.relative_to(directory)), stderr=str(stderr_path.relative_to(directory)))
        results.append(result)
        tool_started = time.monotonic()
        with stdout_path.open('xb') as stdout, stderr_path.open('xb') as stderr:
            try:
                completed = subprocess.run(args, stdout=stdout, stderr=stderr, timeout=timeout)
            except subprocess.TimeoutExpired:
                result['timed_out'] = True
                raise
            finally:
                result['elapsed_seconds'] = time.monotonic() - tool_started
        result['returncode'] = completed.returncode
        if completed.returncode != 0:
            raise RuntimeError(f'{name} failed with status {completed.returncode}')
        if stderr_path.read_text().strip():
            raise ValueError(f'{name} reported diagnostic stderr; inspect retained artifacts')
        return stdout_path, stderr_path

    try:
        footprint_json = directory / 'footprint.json'
        footprint_args = ['/usr/bin/footprint', '-p', str(pid), '-j', str(footprint_json)]
        footprint_files = run('footprint', footprint_args, 6, directory)
        summary = footprint_summary(json.loads(footprint_json.read_text()), pid)
        vmmap_args = ['/usr/bin/vmmap', '-summary', str(pid)]
        try:
            vmmap_files = run('vmmap', vmmap_args, 12, directory)
            verify_vmmap(vmmap_files[0], pid)
        except subprocess.TimeoutExpired:
            if admit_retry is None or not lost_map_diagnostic(directory / 'vmmap.stderr'):
                raise
            verify_vmmap(directory / 'vmmap.stdout', pid)
            require_live_child(pid)
            if not admit_retry(summary):
                raise
            retry = directory / 'vmmap-retry'
            retry.mkdir()
            vmmap_files = run('vmmap', vmmap_args, 6, retry)
            verify_vmmap(vmmap_files[0], pid)
            require_live_child(pid)
        artifacts = {str(p.relative_to(directory)): hashlib.sha256(p.read_bytes()).hexdigest()
                     for p in (footprint_json, *footprint_files, *vmmap_files)}
        return dict(**summary, elapsed_seconds=time.monotonic() - started,
                    artifacts=artifacts, directory=directory.name)
    finally:
        (directory / 'tools.json').write_text(json.dumps(results, indent=2) + '\n')
