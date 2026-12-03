#!/usr/bin/env python3
"""Exercise an owned window-lifecycle bundle through the macOS menu bar and Dock."""

import argparse
from contextlib import contextmanager
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

from test_agent_chat import Mac


WORKSPACE = 'Quit policy workspace'
CONFIRMATION = 'Quit policy confirmation'


@contextmanager
def retained(mac, node):
    try:
        yield node
    finally:
        if node:
            mac.release(node)


def wait(probe, description):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(.04)
    raise AssertionError(f'Timed out waiting for {description}')


def find_child(mac, root, role, titles, depth):
    if not root:
        return None
    children = mac.children(root)
    try:
        for node in children:
            if mac.text(node, 'AXRole') == role and mac.text(node, 'AXTitle') in titles:
                return mac.retain(node)
        if depth > 1:
            for node in children:
                result = find_child(mac, node, role, titles, depth - 1)
                if result:
                    return result
        return None
    finally:
        for node in children:
            mac.release(node)


def application_menu_quit(mac, name):
    def menu_item():
        with retained(mac, mac.attr(mac.app, 'AXMenuBar')) as bar:
            return find_child(mac, bar, 'AXMenuBarItem', {name, 'Quit Policy'}, 1)

    with retained(mac, wait(menu_item, 'owned application menu')) as item:
        mac.perform(item, 'AXPress')
        with retained(mac, wait(lambda: find_child(mac, item, 'AXMenuItem', {'Quit GPUIO'}, 2),
                                'application menu Quit GPUIO item')) as quit_item:
            mac.perform(quit_item, 'AXPress')


def dock_quit(dock, name):
    with retained(dock, wait(lambda: find_child(dock, dock.app, 'AXDockItem', {name}, 2),
                             'owned application Dock item')) as item:
        dock.perform(item, 'AXShowMenu')
        with retained(dock, wait(lambda: find_child(dock, item, 'AXMenuItem', {'Quit'}, 2),
                                 'owned Dock item Quit menu command')) as quit_item:
            dock.perform(quit_item, 'AXPress')


def window_titles(mac):
    windows = mac.children(mac.app, 'AXWindows')
    try:
        return {mac.text(window, 'AXTitle') for window in windows}
    finally:
        for window in windows:
            mac.release(window)


def focused(mac, title):
    with retained(mac, mac.attr(mac.app, 'AXFocusedWindow')) as window:
        return bool(window and mac.text(window, 'AXTitle') == title)


def exercise(mac, dock, name, child):
    wait(lambda: focused(mac, WORKSPACE), 'focused workspace')
    application_menu_quit(mac, name)
    wait(lambda: focused(mac, CONFIRMATION), 'focused confirmation from application menu')
    assert window_titles(mac) == {WORKSPACE, CONFIRMATION}
    mac.press(CONFIRMATION, 'Keep working')
    wait(lambda: window_titles(mac) == {WORKSPACE}, 'workspace preserved after denial')
    mac.press(WORKSPACE, 'Close workspace')
    wait(lambda: not window_titles(mac), 'zero windows after ordinary close')
    assert child.poll() is None
    print('APPLICATION_MENU_QUIT_DENIED workspace_preserved=true', flush=True)

    dock_quit(dock, name)
    wait(lambda: focused(mac, CONFIRMATION), 'focused confirmation from windowless Dock Quit')
    assert window_titles(mac) == {CONFIRMATION}
    with retained(mac, mac.window(CONFIRMATION)) as confirmation:
        with retained(mac, mac.attr(confirmation, 'AXCloseButton')) as close:
            assert close, 'The focused confirmation has no native close button'
            mac.perform(close, 'AXPress')
    wait(lambda: not window_titles(mac), 'zero windows after closing the Dock confirmation')
    assert child.poll() is None
    print('DOCK_QUIT_DENIED windowless=true dismissal=native_close_button', flush=True)

    dock_quit(dock, name)
    wait(lambda: focused(mac, CONFIRMATION), 'focused confirmation for repeated Dock Quit')
    assert window_titles(mac) == {CONFIRMATION}
    mac.press(CONFIRMATION, 'Quit application')
    assert child.wait(timeout=8) == 0
    print('DOCK_QUIT_ALLOWED windowless=true', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    args = parser.parse_args()
    if sys.platform != 'darwin':
        parser.error('this workflow requires a macOS graphical session')
    Mac.require_accessibility()
    dock_pid = int(subprocess.check_output(['/usr/bin/pgrep', '-x', 'Dock'], timeout=5))
    nonce = uuid.uuid4().hex[:10]
    name = f'GPUIO Quit {nonce}'
    with tempfile.TemporaryDirectory(prefix='gpuio-native-quit-') as directory:
        root = Path(directory)
        contents = root / f'{name}.app' / 'Contents'
        executable = contents / 'MacOS' / 'quit-policy'
        executable.parent.mkdir(parents=True)
        shutil.copy2(args.binary.resolve(strict=True), executable)
        (contents / 'Info.plist').write_bytes(plistlib.dumps({
            'CFBundleExecutable': executable.name,
            'CFBundleIdentifier': f'org.gpuio.test.quit-{nonce}',
            'CFBundleName': name,
            'CFBundlePackageType': 'APPL',
        }))
        log = root / 'run.log'
        with log.open('w') as output:
            child = subprocess.Popen([str(executable), '--native-quit'],
                                     stdout=output, stderr=subprocess.STDOUT)
            try:
                mac = Mac(child.pid, child=child)
                dock = Mac(dock_pid)
                with retained(mac, mac.app), retained(dock, dock.app):
                    exercise(mac, dock, name, child)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
                trace = log.read_text(errors='replace')
                print(trace, end='')
        attempts = re.findall(r'QUIT_CONFIRM attempt=(\d+) windowless=(\w+) ticks=(\d+)', trace)
        assert [(n, zero) for n, zero, _ in attempts] == [('1', 'false'), ('2', 'true'), ('3', 'true')]
        denials = re.findall(r'QUIT_DENIED attempt=(\d+) ticks=(\d+) source=(\w+)', trace)
        assert [(n, source) for n, _, source in denials] == [('1', 'button'), ('2', 'dismissal')]
        assert int(attempts[1][2]) > int(denials[0][1])
        assert int(attempts[2][2]) > int(denials[1][1])
        assert 'GPUIO_NATIVE_QUIT_OK' in trace


if __name__ == '__main__':
    main()
