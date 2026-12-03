#!/usr/bin/env python3
"""Real macOS Japanese IME acceptance in the public gallery and source editor.

Temporarily enables/selects installed Japanese Romaji/Hiragana, then restores the
original input sources. Requires an idle desktop and AX/screen-recording access.
Captures only the owned app's candidate window, never the entire desktop.
"""
import argparse
import ctypes as C
import hashlib
import json
import os
from pathlib import Path
import plistlib
import platform
import re
import signal
import subprocess
import sys
import time

from mac_input_source import Sources, foreground_keys, japanese_source
from test_agent_chat import Mac
from test_gallery import TITLE, expect_field, focus_gallery_control
from test_canvas import screenshot

LABEL = 'Settings workspace name'
COMPOSING = 'Finish composing text before resetting this field.'
RETAINED_TITLE = 'Multi-file source editor'
RETAINED_SEED = 'let title = "café á 界" '


def windows(mac):
    copy = mac.cg.CGWindowListCopyWindowInfo
    copy.restype, copy.argtypes = C.c_void_p, [C.c_uint, C.c_uint]
    encode = mac.cf.CFPropertyListCreateData
    encode.restype, encode.argtypes = C.c_void_p, [C.c_void_p, C.c_void_p, C.c_long, C.c_ulong, C.c_void_p]
    data_len = mac.cf.CFDataGetLength
    data_len.restype, data_len.argtypes = C.c_long, [C.c_void_p]
    data_bytes = mac.cf.CFDataGetBytePtr
    data_bytes.restype, data_bytes.argtypes = C.c_void_p, [C.c_void_p]
    array = copy(1, 0)
    if not array:
        raise RuntimeError('Cannot enumerate visible macOS windows')
    data = None
    try:
        data = encode(None, array, 100, 0, None)
        if not data:
            raise RuntimeError('Cannot encode macOS window metadata')
        return plistlib.loads(C.string_at(data_bytes(data), data_len(data)))
    finally:
        if data:
            mac.release(data)
        mac.release(array)


def composing(mac, stored):
    mac.wait_text(TITLE, COMPOSING)
    mac.wait_text(TITLE, 'Stored name: ' + stored + ' ·')


def committed(mac, expected):
    expect_field(mac, TITLE, LABEL, expected)
    mac.wait_text(TITLE, 'Stored name: ' + expected + ' ·')
    node = mac.find(TITLE, COMPOSING, 'AXStaticText')
    if node:
        mac.release(node)
        raise RuntimeError('Committed field still reports active composition')


def field_bounds(mac, *, label=LABEL, role="AXTextField"):
    class Pair(C.Structure):
        _fields_ = [('x', C.c_double), ('y', C.c_double)]
    get = mac.ax.AXValueGetValue
    get.restype, get.argtypes = C.c_bool, [C.c_void_p, C.c_int, C.c_void_p]
    node = mac.wait_find(TITLE, label, role)
    result = []
    try:
        for name, kind in [('AXPosition', 1), ('AXSize', 2)]:
            value = mac.attr(node, name)
            pair = Pair()
            try:
                if not value or not get(value, kind, C.byref(pair)):
                    raise RuntimeError('Missing native editor geometry: ' + name)
                result.extend([pair.x, pair.y])
            finally:
                if value:
                    mac.release(value)
    finally:
        mac.release(node)
    return result


def capture_candidates(mac, output, initial_ids, *, label=LABEL, role="AXTextField"):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        candidates = [w for w in windows(mac)
                      if w.get('kCGWindowOwnerPID') == mac.pid
                      and w.get('kCGWindowLayer') == 20
                      and w['kCGWindowNumber'] not in initial_ids]
        if candidates:
            break
        time.sleep(.05)
    else:
        raise RuntimeError('No owned OS candidate window appeared after conversion')
    editor = field_bounds(mac, label=label, role=role)
    (output / 'candidate-windows.json').write_text(json.dumps(
        {'editor_bounds': editor, 'windows': candidates}, indent=2) + '\n')
    x, y, width, height = editor
    for i, candidate in enumerate(candidates):
        bounds = candidate['kCGWindowBounds']
        # Coarse physical placement check, not exact candidate/caret-pixel proof.
        if not (bounds['Width'] > 0 and bounds['Height'] > 0
                and x - 20 <= bounds['X'] <= x + width + 20
                and y - bounds['Height'] - 30 <= bounds['Y'] <= y + height + 80):
            raise RuntimeError(f'Candidate window is not near its editor: {bounds}, {editor}')
        subprocess.run(['screencapture', '-x', '-l', str(candidate['kCGWindowNumber']),
                        str(output / f'candidate-{i}.png')], check=True, timeout=10)
    print('IME_CANDIDATES_CAPTURED', len(candidates), flush=True)


def exercise(mac, output):
    mac.press(TITLE, 'Settings')
    focus_gallery_control(mac, LABEL, 'AXTextField')
    # Seed through the public AX editor API; independent of the original layout.
    mac.field(TITLE, LABEL, 'AXTextField', 'a')
    committed(mac, 'a')
    sources = Sources(mac)
    try:
        with japanese_source(sources, output):
            # Input-source selection and OS context activation are asynchronous.
            time.sleep(.5)
            foreground_keys(mac)
            focus_gallery_control(mac, LABEL, 'AXTextField')
            time.sleep(.3)
            initial_ids = {w['kCGWindowNumber'] for w in windows(mac)
                           if w.get('kCGWindowOwnerPID') == mac.pid and w.get('kCGWindowLayer') == 20}
            for code in (45, 34, 4, 31, 45, 5, 31):  # nihongo, physical US keycodes
                mac.key(code)
                time.sleep(.15)
            composing(mac, 'a')
            print('IME_PREEDIT', mac.field(TITLE, LABEL, 'AXTextField'), flush=True)
            for _ in range(2):
                mac.key(49)  # Space: conversion, then OS candidate list.
                time.sleep(.4)
            composing(mac, 'a')
            capture_candidates(mac, output, initial_ids)
            for _ in range(2):
                mac.key(36)  # Accept candidate, then commit remaining live-conversion segment.
                time.sleep(.4)
            value = mac.field(TITLE, LABEL, 'AXTextField')
            if not value or not value.startswith('a') or len(value) < 2 or not all(ord(c) > 127 for c in value[1:]):
                raise RuntimeError('Expected committed Japanese text, received ' + repr(value))
            committed(mac, value)
            print('IME_COMMITTED', value, flush=True)
            mac.key(6, flags=1 << 20)
            committed(mac, 'a')
            mac.key(6, flags=(1 << 20) | (1 << 17))
            committed(mac, value)
            print('IME_UNDO_REDO_OK', flush=True)
            for code in (45, 34):  # A fresh ni composition.
                mac.key(code)
                time.sleep(.15)
            composing(mac, value)
            for _ in range(3):
                mac.key(53)  # Revert conversion, clear preedit; bounded extra Escape is harmless.
                time.sleep(.15)
            committed(mac, value)
            print('IME_CANCEL_OK', flush=True)
    finally:
        sources.close()


def multiline_composing(mac):
    node = mac.find(TITLE, 'Composing text…', 'AXStaticText')
    if node:
        mac.release(node)
        return True
    return False


def wait_multiline_ready(mac):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if not multiline_composing(mac):
            return
        time.sleep(.05)
    raise RuntimeError('Multiline editor still reports active composition')


def exercise_multiline(mac, output):
    label, role = 'Working notes', 'AXTextArea'
    mac.press(TITLE, 'Text editing')
    mac.press(TITLE, 'Multiline & search')
    focus_gallery_control(mac, label, role)
    # Enough lines to require a genuine inner editor scroll; multibyte prefix
    # also exercises source offsets distinct from Unicode/UTF-16 indices.
    prefix = 'Notes 世界 👨‍👩‍👧‍👦\n' + ''.join(f'Line {n:02}: retained context\n' for n in range(1,40))
    seed = prefix + ('A long draft keeps its context while composing. ' * 18) + 'a'
    mac.field(TITLE, label, role, seed)
    expect_field(mac, TITLE, label, seed, role)
    sources = Sources(mac)
    observations = {'seed': seed, 'label': label, 'role': role}
    try:
        with japanese_source(sources, output):
            time.sleep(.5)
            foreground_keys(mac)
            focus_gallery_control(mac, label, role)
            mac.key(125, flags=1 << 20)  # Command-Down: last line, with native reveal.
            time.sleep(.3)
            mac.press(TITLE, 'Inspect view')  # Preserve-focus public viewport query.
            node = mac.wait_find(TITLE, 'Layout covers lines ', 'AXStaticText', contains=True)
            try:
                values = [mac.text(node, name) for name in ('AXTitle','AXDescription','AXValue')]
                viewport = next((value for value in values if value and value.startswith('Layout covers lines ')), '')
            finally:
                mac.release(node)
            match = re.fullmatch(r'Layout covers lines (\d+)–(\d+) · scroll ([\d.-]+) px', viewport)
            if not match or int(match[1]) <= 1 or int(match[2]) < 41 or float(match[3]) <= 0:
                raise RuntimeError('The multiline editor did not scroll to its last line: ' + viewport)
            observations['viewport'] = viewport
            for stage in ('first', 'after-wrap-change'):
                if stage == 'after-wrap-change':
                    from test_gallery import activate
                    activate(mac, mac.wait_find(TITLE, 'Wrap long lines', 'AXCheckBox'))
                    focus_gallery_control(mac, label, role)
                    mac.key(125, flags=1 << 20)
                    time.sleep(.3)
                baseline = mac.field(TITLE, label, role)
                observations[stage] = {'baseline':baseline}
                initial_ids = {w['kCGWindowNumber'] for w in windows(mac)
                               if w.get('kCGWindowOwnerPID') == mac.pid and w.get('kCGWindowLayer') == 20}
                for code in (45,34,4,31,45,5,31):
                    mac.key(code)
                    time.sleep(.15)
                mac.wait_text(TITLE, 'Composing text…')
                preedit = mac.field(TITLE, label, role)
                if not preedit.startswith(baseline) or preedit == baseline:
                    raise RuntimeError('Multiline preedit changed the preceding context')
                observations[stage]['preedit'] = preedit
                for _ in range(2):
                    mac.key(49)
                    time.sleep(.4)
                mac.wait_text(TITLE, 'Composing text…')
                stage_output = output / stage
                stage_output.mkdir()
                capture_candidates(mac, stage_output, initial_ids, label=label, role=role)
                screenshot(mac, stage_output / 'editor.png', title=TITLE)
                # Return commits IME text; another Return would insert a newline
                # in a multiline editor. Observe the public composition snapshot
                # after each key rather than assuming a fixed number of Returns.
                returns = 0
                while multiline_composing(mac) and returns < 3:
                    mac.key(36)
                    returns += 1
                    time.sleep(.4)
                wait_multiline_ready(mac)
                value = mac.field(TITLE, label, role)
                suffix = value[len(baseline):] if value.startswith(baseline) else ''
                if not suffix or not all(ord(c) > 127 for c in suffix) or '\n' in suffix:
                    raise RuntimeError('Expected only the committed Japanese suffix: ' + repr(value))
                observations[stage].update(committed=value,commit_returns=returns)
                mac.key(6, flags=1 << 20)
                expect_field(mac, TITLE, label, baseline, role)
                mac.key(6, flags=(1 << 20) | (1 << 17))
                expect_field(mac, TITLE, label, value, role)
                observations[stage]['undo_redo'] = True
                for code in (45,34):
                    mac.key(code)
                    time.sleep(.15)
                mac.wait_text(TITLE, 'Composing text…')
                observations[stage]['cancel_preedit'] = mac.field(TITLE,label,role)
                for _ in range(3):
                    if not multiline_composing(mac):
                        break
                    mac.key(53)
                    time.sleep(.2)
                wait_multiline_ready(mac)
                expect_field(mac, TITLE, label, value, role)
                observations[stage]['cancel'] = True
                print('MULTILINE_IME_PHASE_OK',stage,'commit_returns=',returns,flush=True)
            # Outside composition, Return must retain multiline semantics.
            final = mac.field(TITLE,label,role)
            # Cancellation restores the prior selection, which redo may leave
            # over the committed phrase. Collapse it explicitly for an append.
            mac.key(125,flags=1 << 20)
            time.sleep(.3)
            mac.key(36)
            expect_field(mac,TITLE,label,final+'\n',role)
            mac.key(6,flags=1 << 20)
            expect_field(mac,TITLE,label,final,role)
            observations['ordinary_newline_and_undo'] = True
    finally:
        (output/'multiline-observations.json').write_text(json.dumps(observations,indent=2,ensure_ascii=False)+'\n')
        sources.close()


def exercise_retained(mac, output, source):
    """Drive the stock sample through the physical input source on an idle test mac."""
    title, label, role = RETAINED_TITLE, 'Source', 'AXTextArea'
    mac.press(title, 'Open source.txt')
    mac.wait_text(title, 'spans · whole file')
    sources = Sources(mac)
    get_boolean = mac.cf.CFBooleanGetValue
    get_boolean.restype, get_boolean.argtypes = C.c_bool, [C.c_void_p]

    def composing():
        node = mac.find(title, 'Composing text', 'AXStaticText')
        if node:
            mac.release(node)
        return bool(node)

    def finish(key):
        for _ in range(3):
            if not composing():
                break
            mac.key(key)
            time.sleep(.4)
        mac.wait_text(title, 'spans · whole file')
        if composing():
            raise RuntimeError('The retained sample did not leave composition')
        return mac.field(title, label, role)

    def type_romaji(keys):
        for code in keys:
            mac.key(code)
            time.sleep(.15)
        mac.wait_text(title, 'Composing text')
        return mac.field(title, label, role)

    def focus():
        window = mac.window(title)
        if not window:
            raise RuntimeError('The test-owned source window is unavailable')
        try:
            mac.set(mac.app, 'AXFrontmost', mac.true)
            mac.perform(window, 'AXRaise')
        finally:
            mac.release(window)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            node = mac.wait_find(title, label, role)
            try:
                mac.set(node, 'AXFocused', mac.true)
                value = mac.attr(node, 'AXFocused')
                try:
                    if value and get_boolean(value):
                        return
                finally:
                    if value:
                        mac.release(value)
            finally:
                mac.release(node)
            time.sleep(.05)
        raise RuntimeError('The retained source editor did not acquire focus')

    try:
        with japanese_source(sources, output):
            time.sleep(.5)
            foreground_keys(mac)
            focus()
            mac.key(125, flags=1 << 20)  # Command-Down to the end of the source.
            preedit = type_romaji((45, 34, 4, 31, 45, 5, 31))
            if not preedit.startswith(RETAINED_SEED) or preedit == RETAINED_SEED:
                raise RuntimeError('Expected Japanese preedit after the committed prefix')
            mac.key(49)  # Request candidate conversion before committing.
            time.sleep(.4)
            committed = finish(36)
            suffix = committed.removeprefix(RETAINED_SEED)
            if (not committed.startswith(RETAINED_SEED) or not suffix
                    or not all(ord(c) > 127 for c in suffix)):
                raise RuntimeError('Expected a committed Japanese suffix')
            cancelled = type_romaji((45, 34))
            if cancelled == committed or finish(53) != committed:
                raise RuntimeError('Escape did not restore the committed draft')
    finally:
        sources.close()
    mac.press(title, 'Save')
    deadline = time.monotonic() + 5
    while source.read_text() != committed:
        if time.monotonic() >= deadline:
            raise RuntimeError('The IME commit was not written to the fixture')
        time.sleep(.05)
    mac.press(title, 'Close tab')
    mac.release(mac.wait_find(title, 'Open source.txt', 'AXButton'))
    (output / 'retained-observations.json').write_text(json.dumps(
        {'seed': RETAINED_SEED, 'preedit': preedit, 'committed': committed,
         'cancel_preedit': cancelled, 'saved': True},
        indent=2, ensure_ascii=False) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--executable', type=Path)
    parser.add_argument('--editor', choices=('settings', 'multiline', 'retained'), default='settings')
    parser.add_argument('--restore', type=Path, help='Recover input sources from a prior original.json; opens no app')
    args = parser.parse_args()
    if sys.platform != 'darwin':
        parser.error('This test requires a real macOS desktop')
    Mac.require_accessibility()
    args.output.mkdir(parents=True, exist_ok=False)
    if args.restore:
        mac = Mac(os.getpid())
        sources = Sources(mac)
        try:
            sources.restore(json.loads(args.restore.read_text()), args.output)
        finally:
            sources.close()
            mac.release(mac.app)
        return
    repo = Path(__file__).resolve().parent.parent
    example = 'multi_file_editor' if args.editor == 'retained' else 'gallery'
    executable = args.executable.resolve() if args.executable else repo / f'_build/default/examples/{example}/main.exe'
    launch = [str(executable)]
    title = TITLE
    if args.editor == 'retained':
        directory = (args.output / 'retained-fixture').resolve()
        directory.mkdir()
        source = directory / 'source.txt'
        source.write_text(RETAINED_SEED)
        launch.extend((str(directory), source.name))
        title = RETAINED_TITLE
    with executable.open('rb') as binary:
        digest = hashlib.file_digest(binary, 'sha256').hexdigest()
    (args.output / 'executable.json').write_text(json.dumps(
        {'path': str(executable), 'sha256': digest, 'editor': args.editor,
         'platform': platform.platform(),
         'revision': subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip(),
         'dirty': bool(subprocess.check_output(['git','status','--porcelain'],cwd=repo,text=True))}, indent=2) + '\n')
    with (args.output / 'application.log').open('w') as log:
        child = subprocess.Popen(launch, cwd=repo, stdout=log, stderr=subprocess.STDOUT)
        mac = None
        try:
            mac = Mac(child.pid, child)
            if args.editor == 'retained':
                exercise_retained(mac, args.output, source)
            else:
                (exercise_multiline if args.editor == "multiline" else exercise)(mac, args.output)
            mac.close(title)
            if child.wait(timeout=15):
                raise RuntimeError(f'{title} failed to exit successfully')
        finally:
            if mac:
                mac.release(mac.app)
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
    if args.editor == 'retained':
        print('GPUIO_MACOS_JAPANESE_IME_OK: retained, preedit/commit/cancel, save, source restoration, shutdown')
    else:
        print(f'GPUIO_MACOS_JAPANESE_IME_OK: {args.editor}, actual preedit/candidate/commit, undo/redo, cancel, source restoration, shutdown')


def interrupted(signum, frame):
    raise KeyboardInterrupt(f'Interrupted by signal {signum}; restoring input source')


if __name__ == '__main__':
    signal.signal(signal.SIGTERM, interrupted)
    main()
