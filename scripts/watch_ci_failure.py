#!/usr/bin/env python3
"""Watch a GitHub Actions run and report failed steps while other tests continue."""
import argparse
import json
import subprocess
import sys
import time


def outcome(run):
    for job in run["jobs"] or []:
        for step in job["steps"] or []:
            if step["conclusion"] in {"failure", "timed_out"}:
                return 1, (f'{job["name"]} — {step["name"]} ({step["conclusion"]})\n'
                           f'{job["url"]}#step:{step["number"]}:1')
        if job["conclusion"] in {"failure", "timed_out", "cancelled", "action_required", "startup_failure"}:
            return 1, f'{job["name"]} ({job["conclusion"]})\n{job["url"]}'
    if run["status"] == "completed":
        conclusion = run["conclusion"]
        return int(conclusion != "success"), f'Run finished ({conclusion})\n{run["url"]}'
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run_id", type=int)
    parser.add_argument("--repo", help="GitHub OWNER/REPO (defaults to the current repository)")
    args = parser.parse_args()
    command = ["gh", "run", "view", str(args.run_id), "--json", "attempt,status,conclusion,url,jobs"]
    if args.repo:
        command.extend(["--repo", args.repo])
    started = False
    while True:
        process = subprocess.run(command, stdout=subprocess.PIPE, text=True)
        if process.returncode:
            print("Could not read the workflow run.", file=sys.stderr)
            return 2
        run = json.loads(process.stdout)
        result = outcome(run)
        if result is not None:
            code, message = result
            print(message)
            return code
        if not started:
            print(f'Watching attempt {run["attempt"]} of {run["url"]}', flush=True)
            command.extend(["--attempt", str(run["attempt"])])
            started = True
        time.sleep(20)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
