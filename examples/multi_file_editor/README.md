# Multi-file source editor

Open up to three UTF-8 files, keep each tab's draft and undo history, and save
or reload through an Eio filesystem capability. GPUIO owns source text,
selection, undo, and IME composition. This example supplies a file store
and a small foreground-color layer using the public OCaml APIs.

## Run the example

From the repository root, use the [isolated development toolchain](../../CONTRIBUTING.md).
Make a disposable directory for the exercise.

```sh
demo_dir=$(mktemp -d)
printf 'let title = "café"\n' > "$demo_dir/notes.txt"
printf 'let answer = 42\n' > "$demo_dir/program.txt"
./scripts/gpuio exec dune exec examples/multi_file_editor/main.exe -- \
  "$demo_dir" notes.txt program.txt
```

Open both files using the buttons. Click in a source pane, type a change,
switch tabs, and then return and choose **Undo**. Choose **Redo**, then **Save**.
Edit the saved file with another tool after the save finishes and choose
**Reload** to see the new bytes. Reload requires a clean draft. For a stale
save, the demo keeps the draft and reports a disk conflict.

Choose **Discard draft** to review recovery options. **Keep draft** cancels.
**Discard and reload** replaces the draft with the current file. If that file
is missing or invalid, **Discard to last checkpoint** restores the version
last successfully loaded or saved by the demo. Both actions leave the disk
untouched. If you edit or start composing while the options are open, finish
your edit and choose **Discard draft** again to review the newer revision.
Save or discard dirty drafts before closing their tabs. Close all source tabs
before closing the window.

Use regular, single-link demo files in the chosen directory. Save compares
content fingerprints and uses a same-directory atomic rename. It checks that
the new file has the same Unix mode. It assumes one writer at a time and
creates a new inode without copying extended metadata. A save may fail under
a restrictive umask if the original mode cannot be reproduced.

## Read the implementation

- [Workspace walkthrough](workspace.md) follows startup, retained tab mounting,
  native history and guarded saves from the first button click.
- [Highlight and file helpers](support.md) explain the byte scanner, file
  bounds, save conflict, and what happens when a file exceeds one layer.
- [Qualification](qualification.md) describes the synthetic fixtures, limits,
  test commands, and platform evidence.
