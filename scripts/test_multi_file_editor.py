#!/usr/bin/env python3
"""Run the public multi-file editor fixture, optionally sampling Darwin RSS."""

import argparse
import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import re
import subprocess
import sys
import tempfile
from threading import Thread
import time


def queue_lines(source, output):
    for line in source:
        output.put(line.rstrip())
    output.put(None)


def exercise(binary, directory, *, residency):
    start = time.monotonic()
    mode = "--measure-residency" if residency else "--self-test"
    with subprocess.Popen([binary, mode, directory], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, bufsize=1) as child:
        output = Queue()
        reader = Thread(target=queue_lines, args=(child.stdout, output), daemon=True)
        reader.start()
        samples = []
        cycles = []
        complete = False
        try:
            while True:
                line = output.get(timeout=max(0, start + 75 - time.monotonic()))
                if line is None:
                    break
                print(line, flush=True)
                checkpoint = re.fullmatch(r"GPUIO_MULTI_FILE_EDITOR_CLOSED cycle=(\d+)", line)
                if checkpoint:
                    cycles.append(int(checkpoint[1]))
                    if residency:
                        raw = subprocess.check_output(
                            ["/bin/ps", "-o", "rss=", "-p", str(child.pid)],
                            text=True, timeout=3,
                        )
                        rss_bytes = int(raw.strip()) * 1024
                        if rss_bytes <= 0:
                            raise RuntimeError("Closed checkpoint RSS was not available")
                        samples.append(rss_bytes)
                        child.stdin.write("continue\n")
                        child.stdin.flush()
                if line == "GPUIO_MULTI_FILE_EDITOR_SELF_TEST_OK":
                    complete = True
            child.wait(timeout=max(0, start + 75 - time.monotonic()))
        except Empty as error:
            raise TimeoutError("Multi-file native editor exceeded 75 seconds") from error
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=3)
            reader.join(timeout=3)
        if child.returncode != 0 or not complete or cycles != list(range(1, 17)):
            raise RuntimeError(f"Incomplete sample: exit={child.returncode}, cycles={cycles}")
    return samples, time.monotonic() - start


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--residency", action="store_true")
    args = parser.parse_args()
    if args.residency and sys.platform != "darwin":
        parser.error("RSS acceptance is specified for Darwin only")
    binary = args.binary.resolve(strict=True)
    with binary.open("rb") as source:
        sha = hashlib.file_digest(source, "sha256").hexdigest()
    with tempfile.TemporaryDirectory(prefix="gpuio-multi-file-editor-") as directory:
        samples, elapsed = exercise(binary, directory, residency=args.residency)
    report = {"sha256": sha, "elapsed_seconds": round(elapsed, 3),
              "closed_checkpoints": 16, "rss_bytes": samples}
    if args.residency:
        final = samples[4:]
        span = max(final) - min(final)
        growth = final[-1] - final[0]
        report.update(peak_closed_rss_bytes=max(samples), final_span_bytes=span,
                      final_growth_bytes=growth)
    print(json.dumps(report, sort_keys=True), flush=True)
    if args.residency and (span > 64 * 1024**2 or growth > 32 * 1024**2):
        raise SystemExit("Closed-checkpoint RSS exceeded the predeclared budget")


if __name__ == "__main__":
    main()
