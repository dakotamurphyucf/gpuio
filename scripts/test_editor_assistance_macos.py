#!/usr/bin/env python3
"""Drive the public retained assistance example with macOS AX, keyboard and IME."""
import argparse
from contextlib import suppress
import ctypes as C
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import time

from mac_input_source import Sources, foreground_keys, japanese_source
from test_agent_chat import Mac
from test_canvas import screenshot
from test_gallery import GalleryMouse, element_rect
from test_macos_text_selection import Geometry, Selection, utf16

TITLE = "GPUIO retained assistance"
EDITOR = "Assistance source"
TARGET = "Assistance definition"
ROLE = "AXTextArea"
SOURCE = "<prompt λ>\r\n<script>\r\nlet result = convert(c, offset)\r\n</script>\r\n"
COMPLETED = SOURCE.replace("(c,", "(café,", 1)
DESTINATION_PREFIX = "(* context *)\r\n" * 22 + "let "
SIGNATURE = "Signature help. Active parameter offset"
HOVER = "Calibration offset in degrees."
LONG_DETAIL = "A long captured declaration detail that leaves the identifier visible"
CAPTURED = "Captured declaration"
CHORD = (1 << 20) | (1 << 17)


def exercise(mac, child, log_path, output):
    equal = mac.cf.CFEqual
    equal.restype, equal.argtypes = C.c_bool, [C.c_void_p, C.c_void_p]
    mouse = GalleryMouse(mac)
    selections = Selection(mac)

    def wait(predicate, reason):
        deadline = time.monotonic() + 9
        while time.monotonic() < deadline:
            if child.poll() is not None:
                raise RuntimeError(f"Process exited {child.returncode} while awaiting {reason}")
            if result := predicate():
                return result
            time.sleep(.025)
        mac.dump(TITLE)
        raise RuntimeError(f"Timed out awaiting {reason}")

    def occurrences(entry):
        return log_path.read_text(errors="replace").count(entry)

    def found(label):
        node = mac.find(TITLE, label, search_files=True)
        if node:
            mac.release(node)
        return bool(node)

    def focused(label=EDITOR, role=ROLE):
        node = mac.find(TITLE, label, role, search_files=True)
        current = mac.attr(mac.app, "AXFocusedUIElement")
        try:
            return bool(current and node and equal(current, node))
        finally:
            if current:
                mac.release(current)
            if node:
                mac.release(node)

    def value():
        return mac.field(TITLE, EDITOR, ROLE)

    def select(location=None, focus=False):
        node = mac.wait_find(TITLE, EDITOR, ROLE)
        try:
            if focus:
                mac.set(node, "AXFocused", mac.true)
            if location is not None:
                selections.set(node, location, 0)
            return selections.read(node)
        finally:
            mac.release(node)

    def resize(width, height):
        window = mac.window(TITLE)
        size = (C.c_double * 2)(width, height)
        create = mac.ax.AXValueCreate
        create.restype, create.argtypes = C.c_void_p, [C.c_int, C.c_void_p]
        resized = create(2, C.byref(size))
        try:
            assert resized
            mac.set(window, "AXSize", resized)
            wait(lambda: abs(element_rect(mac, window)[2] - width) < 2, "native window width")
        finally:
            if resized:
                mac.release(resized)
            mac.release(window)

    def describe_completion(label, detail):
        node = mac.wait_find(TITLE, label)
        try:
            assert label in (mac.text(node, "AXTitle"), mac.text(node, "AXDescription"))
            assert mac.text(node, "AXHelp") == detail
        finally:
            mac.release(node)

    def press_completion(label):
        node = mac.wait_find(TITLE, label)
        try:
            x, y, width, height = element_rect(mac, node)
            point = (x + width - 12, y + height / 2)
            mouse.check_owner(point)
            for event in (5, 1, 2):
                mouse.send(event, point)
        finally:
            mac.release(node)

    def anchor_bounds(location):
        node = mac.wait_find(TITLE, EDITOR, ROLE)
        try:
            return Geometry(mac, node).bounds(location, 1)
        finally:
            mac.release(node)

    def point_at(location):
        bounds = anchor_bounds(location)
        target = (bounds["x"] + bounds["width"] / 3, bounds["y"] + bounds["height"] / 2)
        mouse.check_owner(target)
        mouse.send(5, target)
        wait(lambda: all(abs(actual - intended) <= 1
                         for actual, intended in zip(screen_cursor(), target)),
             "the fixture owns the actual pointer over the source")
        return target

    def hover_panel(*, required=True):
        node = (mac.wait_find(TITLE, "Hover information") if required
                else mac.find(TITLE, "Hover information"))
        if not node:
            return None
        try:
            return element_rect(mac, node)
        finally:
            mac.release(node)

    def screen_cursor():
        create = mac.cg.CGEventCreate
        create.restype, create.argtypes = C.c_void_p, [C.c_void_p]
        location = mac.cg.CGEventGetLocation
        location.restype, location.argtypes = mouse.Point, [C.c_void_p]
        event = create(None)
        assert event
        try:
            cursor = location(event)
            return (cursor.x, cursor.y)
        finally:
            mac.release(event)

    def hover_reflow_geometry(stage, intended, previous_panel=None):
        cursor = screen_cursor()
        window = mac.window(TITLE)
        editor = mac.find(TITLE, EDITOR, ROLE)
        hover = mac.find(TITLE, "Hover information")
        try:
            frame = element_rect(mac, window) if window else None
            panel = element_rect(mac, hover) if hover else None
            anchor = Geometry(mac, editor).bounds(at_offset, 1) if editor else None
        finally:
            for node in (window, editor, hover):
                if node:
                    mac.release(node)

        def contains(bounds, point):
            if bounds is None:
                return None
            x, y, width, height = bounds
            return x <= point[0] < x + width and y <= point[1] < y + height

        def overlap(left, right):
            if left is None or right is None:
                return None
            x, y = max(left[0], right[0]), max(left[1], right[1])
            width = max(0, min(left[0] + left[2], right[0] + right[2]) - x)
            height = max(0, min(left[1] + left[3], right[1] + right[3]) - y)
            return (x, y, width, height)

        sample = {
            "stage": stage, "window": frame, "anchor": anchor, "panel": panel,
            "previousPanel": previous_panel, "overlap": overlap(panel, previous_panel),
            "intendedScreenPoint": intended, "actualScreenCursor": cursor,
            "cursorIsInWindow": contains(frame, cursor),
            "cursorIsInPanel": contains(panel, cursor),
            "targetIsInPanel": contains(panel, intended),
            "screenCursorOwner": mouse.owner_at(cursor)["actual_pid"],
            "fixturePid": child.pid,
            "cursorWindowLocal": (cursor[0] - frame[0], cursor[1] - frame[1]) if frame else None,
            "presented": occurrences("GPUIO_ASSISTANCE_PRESENTED hover"),
            "requests": occurrences("GPUIO_ASSISTANCE_REQUEST hover"),
        }
        with (output / "hover-reflow-geometry.jsonl").open("a") as stream:
            stream.write(json.dumps(sample) + "\n")
        return sample

    def enter_hover_panel(source_point, panel, *, interior_y=None):
        x, y, width, height = panel
        source_x, source_y = source_point
        assert x < source_x < x + width, "panel and source must share a vertical approach"
        edge = y + height if source_y >= y + height else y
        for step in range(1, 13):
            line_y = source_y + (edge - source_y) * step / 12
            point = (source_x, line_y)
            mouse.check_owner(point)
            mouse.send(5, point)
            assert found("Hover information"), "hover retired while crossing the source-to-panel gap"
        inside = (source_x, y + height / 2 if interior_y is None else interior_y)
        assert y < inside[1] < y + height
        mouse.check_owner(inside)
        mouse.send(5, inside)
        wait(lambda: found("Hover information") and found(HOVER), "pointer inside the painted hover")
        return inside

    def command(key, operation):
        entry = f"GPUIO_ASSISTANCE_REQUEST {operation}"
        previous = occurrences(entry)
        mac.key(key, CHORD)
        wait(lambda: occurrences(entry) > previous, f"scoped {operation} command")

    wait(lambda: occurrences("GPUIO_ASSISTANCE_READY"), "reopened source editor")
    for marker in ("BURST 64", "SINGLE_READER_BUSY_CANCELLED", "MOUNT_SCOPE_RETIRED",
                   "DOCUMENT_REOPENED"):
        assert occurrences(f"GPUIO_ASSISTANCE_{marker}") == 1, marker
    argument = utf16(SOURCE[:SOURCE.index("(c,") + 2])
    at_offset = utf16(SOURCE[:SOURCE.index("offset") + 1])
    wait(lambda: value() == SOURCE, "exact Unicode and CRLF source")
    select(argument, focus=True)
    wait(lambda: focused() and select() == [argument, 0], "native editor focus and caret")

    command(2, "diagnostics")
    wait(lambda: occurrences("GPUIO_ASSISTANCE_PRESENTED diagnostics"), "three diagnostics")
    assert value() == SOURCE
    screenshot(mac, output / "diagnostics.png", title=TITLE)

    command(38, "completion")
    wait(lambda: found("Completions") and found("constant") and found("café"),
         "accessible completion list and both items")
    wait(lambda: focused("constant", None), "first accessible completion item")
    assert value() == SOURCE and select() == [argument, 0]
    screenshot(mac, output / "completion.png", title=TITLE)
    mac.key(125)
    wait(lambda: focused("café", None), "next accessible completion item")
    mac.key(36)
    wait(lambda: value() == COMPLETED and not found("Completions") and focused(),
         "native UTF-8 completion and editor focus restoration")
    mac.key(6, 1 << 20)
    wait(lambda: value() == SOURCE and select() == [argument, 0] and focused(),
         "one native Undo restores original bytes and caret")

    resize(390., 425.)
    command(38, "completion")
    wait(lambda: found("Completions") and focused("constant", None), "active compact completion")
    describe_completion("constant", LONG_DETAIL)
    describe_completion("café", CAPTURED)
    screenshot(mac, output / "completion-compact.png", title=TITLE)
    mac.key(125)
    wait(lambda: focused("café", None), "compact selected label and detail")
    screenshot(mac, output / "completion-compact-selected.png", title=TITLE)
    mac.key(48)
    wait(lambda: value() == COMPLETED and not found("Completions") and focused(),
         "plain Tab accepts the current compact completion")
    mac.key(6, 1 << 20)
    wait(lambda: value() == SOURCE and select() == [argument, 0] and focused(),
         "one Undo restores the exact Tab input and caret")

    command(38, "completion")
    wait(lambda: found("Completions") and found("café"), "compact pointer option")
    press_completion("café")
    wait(lambda: value() == COMPLETED and not found("Completions") and focused(),
         "pointer on the trailing detail accepts the same candidate")
    mac.key(6, 1 << 20)
    wait(lambda: value() == SOURCE and select() == [argument, 0] and focused(),
         "one Undo restores the exact pointer input and caret")

    command(38, "completion")
    wait(lambda: found("Completions"), "completion awaiting a plain acceptance key")
    mac.key(48, 1 << 17)
    assert value() == SOURCE, "Shift+Tab consumed the selected completion"
    select(argument + 1)
    wait(lambda: not found("Completions"), "same-revision caret movement expires completion")
    mac.key(48)
    prefix = SOURCE[:SOURCE.index("(c,") + 3]
    suffix = SOURCE[len(prefix):]

    def ordinary_indentation():
        changed = value()
        if not changed or not changed.startswith(prefix) or not changed.endswith(suffix):
            return False
        indent = changed[len(prefix):-len(suffix)]
        return indent and not indent.strip(" \t")

    wait(ordinary_indentation, "ordinary indentation after the offer expires")
    mac.key(6, 1 << 20)
    wait(lambda: value() == SOURCE and focused(), "Undo the ordinary indentation")
    compact_anchor = anchor_bounds(at_offset)
    resize(550., 425.)

    select(at_offset)
    wait(lambda: select() == [at_offset, 0], "offset caret")
    source_point = point_at(at_offset)
    wide_anchor = anchor_bounds(at_offset)
    command(4, "hover")
    wait(lambda: found("Hover information") and found(HOVER), "accessible hover")
    assert value() == SOURCE and focused() and select() == [at_offset, 0]
    screenshot(mac, output / "hover.png", title=TITLE)
    panel = hover_panel()
    # The example header wraps at the compact width. Use the anchor measured
    # there before presenting a hover to choose a point in both vertical spans.
    anchor_shift = compact_anchor["y"] - wide_anchor["y"]
    overlap_top = panel[1] + max(0, anchor_shift)
    overlap_bottom = panel[1] + panel[3] + min(0, anchor_shift)
    assert overlap_bottom - overlap_top > 2, "wide and predicted compact hover need overlap"
    inside = enter_hover_panel(source_point, panel, interior_y=(overlap_top + overlap_bottom) / 2)
    screenshot(mac, output / "hover-panel.png", title=TITLE)
    before_reflow = hover_reflow_geometry("beforeResize", inside, panel)
    assert before_reflow["cursorIsInPanel"] and before_reflow["targetIsInPanel"]
    assert before_reflow["screenCursorOwner"] == child.pid
    assert all(abs(left - right) <= 1 for left, right in
               zip(before_reflow["actualScreenCursor"], inside))
    resize(390., 425.)
    hover_reflow_geometry("afterResize", inside, panel)
    current_panel = None
    first_seen = None

    def settled_panel():
        nonlocal current_panel, first_seen
        observed = hover_panel(required=False) if found(HOVER) else None
        if observed != current_panel:
            current_panel = observed
            first_seen = time.monotonic()
        if not observed or observed == panel or time.monotonic() - first_seen < .12:
            return False
        x, y, width, height = observed
        return x < inside[0] < x + width and y < inside[1] < y + height

    try:
        wait(settled_panel, "stationary pointer inside the settled compact panel")
    except RuntimeError:
        with suppress(Exception):
            hover_reflow_geometry("reflowFailure", inside, panel)
            screenshot(mac, output / "hover-panel-reflow-failed.png", title=TITLE)
        raise
    after_reflow = hover_reflow_geometry("retainedAfterResize", inside, panel)
    assert after_reflow["cursorIsInPanel"] and after_reflow["targetIsInPanel"]
    assert after_reflow["screenCursorOwner"] == child.pid
    assert after_reflow["actualScreenCursor"] == before_reflow["actualScreenCursor"]
    assert after_reflow["presented"] == before_reflow["presented"]
    assert after_reflow["requests"] == before_reflow["requests"]
    assert value() == SOURCE and focused() and select() == [at_offset, 0]
    screenshot(mac, output / "hover-panel-reflow.png", title=TITLE)

    unrelated = utf16(SOURCE[:SOURCE.index("result") + 1])
    point_at(unrelated)
    wait(lambda: not found("Hover information"), "unrelated symbol retires the exact hover")
    resize(550., 425.)
    wait(lambda: anchor_bounds(at_offset) == wide_anchor, "the original wide anchor repaints")
    source_point = point_at(at_offset)
    command(4, "hover")
    wait(lambda: found("Hover information"), "fresh hover at the original symbol")
    enter_hover_panel(source_point, hover_panel())
    mac.key(7)
    wait(lambda: not found("Hover information") and value() != SOURCE,
         "typing in the still-focused editor retires the hover")
    mac.key(6, 1 << 20)
    wait(lambda: value() == SOURCE and select() == [at_offset, 0] and focused(), "Undo the typed edit")

    point_at(at_offset)
    command(4, "hover")
    wait(lambda: found("Hover information"), "new hover after Undo")
    mac.key(53)
    wait(lambda: not found("Hover information"), "Escape retires hover")

    previous = occurrences("GPUIO_ASSISTANCE_REJECTED signature Stale_request")
    command(1, "signature")
    mac.key(123)
    wait(lambda: occurrences("GPUIO_ASSISTANCE_REJECTED signature Stale_request") > previous,
         "outdated reply rejected at equal source revision")
    assert not found(SIGNATURE) and value() == SOURCE
    mac.key(124)
    wait(lambda: select() == [at_offset, 0], "caret returns without changing source")

    resize(630., 465.)
    command(1, "signature")
    wait(lambda: found(SIGNATURE) and found("convert(temperature, offset)"),
         "active parameter after resize")
    assert focused() and select() == [at_offset, 0] and value() == SOURCE
    screenshot(mac, output / "signature-resized.png", title=TITLE)

    sources = Sources(mac)
    (output / "ime").mkdir(mode=0o700)
    try:
        with japanese_source(sources, output / "ime"):
            time.sleep(.5)
            foreground_keys(mac)
            select(at_offset, focus=True)
            wait(lambda: focused() and select() == [at_offset, 0], "focused Japanese input")
            time.sleep(.3)
            command(1, "signature")
            wait(lambda: found(SIGNATURE), "signature before native IME")
            marks = occurrences("GPUIO_ASSISTANCE_MARKED")
            for key in (45, 34):
                mac.key(key)
                time.sleep(.14)
            wait(lambda: occurrences("GPUIO_ASSISTANCE_MARKED") > marks
                 and not found(SIGNATURE) and "に" in value(), "genuine Japanese marked text")
            screenshot(mac, output / "marked.png", title=TITLE)
            commands = occurrences("GPUIO_ASSISTANCE_REQUEST completion")
            mac.key(38, CHORD)
            time.sleep(.35)
            assert occurrences("GPUIO_ASSISTANCE_REQUEST completion") == commands
            assert "に" in value() and not found("Completions") and focused()
            for _ in range(3):
                mac.key(53)
                time.sleep(.13)
            wait(lambda: value() == SOURCE, "IME Escape restores original authored bytes")
    finally:
        sources.close()

    select(at_offset, focus=True)
    wait(lambda: focused() and select() == [at_offset, 0], "origin focus after IME restoration")
    command(5, "definition")
    wait(lambda: occurrences("GPUIO_ASSISTANCE_PRESENTED definition"), "definition revealed")
    node = mac.wait_find(TITLE, TARGET, ROLE)
    try:
        start = utf16(DESTINATION_PREFIX)
        selections.expect(node, "convert", start, 7)

        def revealed_bounds():
            bounds = Geometry(mac, node).bounds(start, 7)
            x, y, width, height = element_rect(mac, node)
            if (bounds["width"] > 0 and bounds["height"] > 0
                    and x <= bounds["x"] < x + width
                    and y <= bounds["y"] < bounds["y"] + bounds["height"] <= y + height):
                return bounds
            return None

        bounds = wait(revealed_bounds, "definition's selected text inside the scroll viewport")
    finally:
        mac.release(node)
    assert value() == SOURCE and focused() and select() == [at_offset, 0]
    screenshot(mac, output / "definition-revealed.png", title=TITLE)

    presented = occurrences("GPUIO_ASSISTANCE_PRESENTED signature")
    command(1, "signature")
    window = mac.window(TITLE)
    close = mac.attr(window, "AXCloseButton")
    try:
        assert close
        mac.perform(close, "AXPress")
    finally:
        if close:
            mac.release(close)
        mac.release(window)
    assert child.wait(timeout=8) == 0
    assert occurrences("GPUIO_ASSISTANCE_SCOPE_JOINED") == 1
    assert occurrences("GPUIO_ASSISTANCE_PRESENTED signature") == presented
    return {"definitionSelectionUtf16": [start, 7], "definitionBounds": bounds}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    binary, output = args.binary.resolve(), args.output.resolve()
    output.mkdir(mode=0o700)
    (output / "home").mkdir(mode=0o700)
    (output / "tmp").mkdir(mode=0o700)
    env = {
        "HOME": str(output / "home"), "TMPDIR": str(output / "tmp"),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
    }
    for key in ("OCAMLRUNPARAM", "RUST_BACKTRACE", "RUST_LIB_BACKTRACE"):
        if key in os.environ:
            env[key] = os.environ[key]
    log_path = output / "native.log"
    with log_path.open("xb") as log:
        child = subprocess.Popen([binary, "--retained-assistance"], cwd=output, env=env,
                                 start_new_session=True, stdout=log, stderr=subprocess.STDOUT)
        try:
            observed = exercise(Mac(child.pid, child), child, log_path, output)
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
                try:
                    child.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    os.killpg(child.pid, signal.SIGKILL)
                    child.wait(timeout=4)
    digest = hashlib.sha256()
    with binary.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    print(json.dumps({
        "binary": str(binary), "sha256": digest.hexdigest(), "status": "passed",
        "keyboardCompletionOneUndo": True, "completionDetailAXAndCompact": True,
        "completionPointerAndOrdinaryTab": True, "delayedCaretChangeRejected": True,
        "hoverPointerTravelAndReflow": True, "hoverUnrelatedSymbolAndTypingRetire": True,
        "actualJapaneseIMEAndRestoredInputSources": True, "closeJoinedProducer": True,
        "captures": sorted(str(path) for path in output.glob("*.png")),
        **observed,
    }, indent=2))


if __name__ == "__main__":
    main()
