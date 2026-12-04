#!/usr/bin/env python3
"""Repeat one test executable from a successful Cargo JSON build log."""

import argparse
import json
from pathlib import Path
import subprocess
import time


def test_executable(build_log, test_target):
    executables = []
    finished = False
    with build_log.open() as messages:
        for line in messages:
            message = json.loads(line)
            if finished:
                raise SystemExit("Unexpected Cargo message after build-finished")
            if message["reason"] == "build-finished":
                if message.get("success") is not True:
                    raise SystemExit("Cargo build failed")
                finished = True
                continue
            if message["reason"] != "compiler-artifact" or not message["executable"]:
                continue
            target = message["target"]
            if target["name"] == test_target and target["kind"] == ["test"]:
                executables.append(Path(message["executable"]))
    if not finished:
        raise SystemExit("Missing successful Cargo build-finished message")
    if len(executables) != 1:
        raise SystemExit(f"Expected one Cargo executable for {test_target}; found {len(executables)}")
    return executables[0].resolve(strict=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build_log", type=Path)
    parser.add_argument("test_target")
    parser.add_argument("--repeats", type=int, choices=range(1, 6), default=1)
    args = parser.parse_args()
    executable = test_executable(args.build_log, args.test_target)
    for run in range(1, args.repeats + 1):
        label = f"{args.test_target} iteration {run}/{args.repeats}"
        print(f"Starting {label}: {executable}", flush=True)
        started = time.monotonic()
        try:
            result = subprocess.run([executable], timeout=90)
        except subprocess.TimeoutExpired:
            print(f"Failed {label}: exceeded 90 seconds", flush=True)
            return 124
        elapsed = time.monotonic() - started
        if result.returncode:
            print(f"Failed {label}: exit {result.returncode} after {elapsed:.1f}s", flush=True)
            return result.returncode if result.returncode > 0 else 128 - result.returncode
        print(f"Passed {label} in {elapsed:.1f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
