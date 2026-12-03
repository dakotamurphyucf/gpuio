# Retained source navigation

Build the public Eio/Bonsai example and run its native two-document scenario
from the repository root.

```sh
./scripts/gpuio build examples/text_input/main.exe
_build/default/examples/text_input/main.exe --retained-navigation
```

The scenario opens an origin and an initially unmounted destination. Wait for
“Definition and reference navigation verified”. The destination then shows
its selected `target` definition. The origin still has keyboard focus.
Close the window to exit. The scenario uses fixed source bytes and resolver
choices in memory.

[`Editor_navigation_test`](editor_navigation_test.ml) builds provider choices
from two kinds of location with exact original byte ranges. `B.Edge.lifecycle`
opens both document handles and runs the Eio task inside the window scope.
Bonsai observes the mount choices and keeps the origin stable throughout.
The example admits each chosen intent against the latest assistance observation.
An application-owned resolver maps the opaque identity to a known handle and
mounts it before it captures an authoritative snapshot. A missing identity
leaves both panes untouched.

The first successful navigation selects a reference after the multibyte
identifier `λ`. The example then tests stale origin caret or revision, wrong identity,
wrong document or incarnation, changed target revision and native view remount.
After a fresh definition choice, `Destination.navigate Reveal` scrolls the
actual retained target. GPUIO checks both the native revision and placement at
execution. It leaves the original bytes, undo and keyboard focus intact.

A production resolver supplies its own approved source mapping, checks any
provider-side version from the result, and activates its destination according
to the application's navigation policy. See the [editor contract](../../docs/design/editor-documents.md#source-locations-and-navigation-intents).
