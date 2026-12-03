# Native text input

This example opens three windows through the public Bonsai/Eio API: a single-line
input, a multiline composer and a source editor. Rust owns editing state. Bonsai observes native
snapshots and submissions. The optional self-test demonstrates explicit
replacement, selection, undo/redo and revision-guarded clearing. Read the [component walkthrough](main.md) for the
actual state, controller ownership, submission trace and diagnostic sequence.
Source: [main.ml](main.ml); build dependencies: [dune](dune).

Build without opening windows:

```sh
./scripts/gpuio build examples/text_input/main.exe
```

From the repository root, launch an interactive session with:

```sh
_build/default/examples/text_input/main.exe
```

Enter submits in the single-line input and composer. Shift+Enter inserts a newline in
the composer. The source editor uses Enter for a newline, Tab and Shift+Tab for
indentation, and Control+Tab and Control+Shift+Tab for focus traversal. The `--self-test`
mode checks all three modes for command behavior, UTF-8 selection, undo/redo, revision
rejection, unmount and closing. It also opens windows. Local foreground runs are authorized for fast
iteration; avoid unnecessary activation when a check can run in the background.

Run the retained document self-test after building the example.

```sh
_build/default/examples/text_input/main.exe --retained-document-self-test
```

It opens an inactive window with two in-memory source documents. It checks
native undo across retained tabs, stale save acknowledgement, conflict, and
an explicit detach and remount under the same panel key. It also exercises
guarded reload and recovers the dirty bytes on close. The application supplies
backing versions without writing files. [Retained document walkthrough](retained_document_test.md)

The [two-document retained assistance walkthrough](editor_assistance_test.md)
combines diagnostics, completion, hover, signatures and source navigation in
one application. For smaller focused samples, see the
[diagnostics walkthrough](editor_diagnostics_test.md),
[guarded completion walkthrough](editor_completion_test.md),
[hover and signature walkthrough](editor_information_test.md), and
[source navigation walkthrough](editor_navigation_test.md).

The separate Rust `native_editor` test additionally exercises real macOS
NSTextInputClient composition/commit and accessibility calls, clipboard,
grapheme deletion, native key policy, focus, and composer auto-grow. It also checks
source editor indentation, newline handling, undo/redo, focus traversal and search. Compile it locally
without opening windows:

```sh
./scripts/gpuio exec cargo test --locked -p gpuio-native --features native-tests --test native_editor --no-run
```

The same harness has a hidden-window path for retained source capacity, view
admission, marked-text cancellation, and transfer across windows.

```sh
./scripts/gpuio exec cargo test --locked -p gpuio-native --features native-tests --test native_editor -- --retained-background
```

CI executes the test on macOS and runs the non-Mac scenarios in informational
Linux GUI jobs. Physical IME candidate-panel and comprehensive screen-reader
validation are separate from these native callback checks.
