#!/bin/sh
# Run inside an already prepared X11 or Wayland session.
set -eu

case "${GPUIO_EXPECT_BACKEND:-}" in
  X11) backend=x11 ;;
  Wayland) backend=wayland ;;
  *) echo 'Expected a verified Linux display backend' >&2; exit 2 ;;
esac

reports=".cache/ci/linux-editor/$backend"
mkdir -p "$reports"
for probe in sample retained-public retained-native; do
  printf '%s\n' not_run > "$reports/$probe.exit-status"
done

failed=0
run_probe() {
  probe=$1
  shift
  status=0
  printf '%s\n' incomplete > "$reports/$probe.exit-status"
  timeout --kill-after=5s 90s "$@" > "$reports/$probe.log" 2>&1 || status=$?
  printf '%s\n' "$status" > "$reports/$probe.exit-status"
  printf 'Linux editor %s %s exited %s\n' "$backend" "$probe" "$status"
  cat "$reports/$probe.log"
  if [ "$status" -ne 0 ]; then failed=1; fi
}

run_probe sample python3 scripts/test_multi_file_editor.py \
  --binary _build/default/examples/multi_file_editor/main.exe
run_probe retained-public _build/default/examples/text_input/main.exe --retained-document-self-test
run_probe retained-native ./scripts/gpuio exec cargo test --locked -p gpuio-native \
  --features native-tests --test native_editor -- --retained-background
exit "$failed"
