# A window with retained source tabs

[main.ml](main.ml) enters `Gpuio_eio.App.run`. GPUIO supplies an Eio environment
for the filesystem and the application clock. `workspace` passes a directory
and a file list to the helpers. The window builder calls
`Workspace.component` with the native window and a Bonsai graph.

In [workspace.ml](workspace.ml), `state` is a Bonsai variable with the currently
open tabs, the active tab, and its selected highlight page. Each tab owns a
native document handle and its last validated file checkpoint.
`Var.set` publishes a replacement state. `B.map` creates a reactive view of the
open owners. `B.assoc` builds one child computation per stable integer key.
The computation creates a `Document.View` using a `Source_code` input
configuration. A `let%arr` binds the current values from the graph and returns
a view description. GPUIO maps the description into native views.

```ocaml
let views =
  B.assoc
    (module Int)
    tabs
    ~f:(fun _ tab graph ->
      let document = B.map tab ~f:(fun tab -> tab.owner) in
      Document.View.create window ~document ~config:(B.return config) graph
      |> B.map ~f:Or_error.ok_exn)
    graph
```

A file button returns a Bonsai effect. `trigger` runs it on the UI domain
and permits one Eio producer to perform a workspace operation at a time.
`open_tab` loads bounded file contents, obtains a native
`Document.open_document` handle, and adds it to the map. The visible panel
uses its stable key when calling `View.tab_panel`. Switching tabs changes the
`active` flag and leaves the native placement live, including its undo
history. Removing the panel on close detaches the view. `close_tab` then
closes the document using its earlier guard, remounting the tab if an edit
landed before detach.

Native editing and marked text travel directly through the platform input
client. `history` asks Bonsai for the current controller using the `B.peek`
effect bound at graph activation. Its native undo or redo request carries
the source's exact attachment. The window-close handler allows exit once all
tabs are closed and no operation is in progress. Closing each tab first uses
the same guarded detach and close sequence, including for clean drafts.

A save conflict keeps the draft. The **Discard draft** button reads its exact
native revision and backing checkpoint and publishes an inline confirmation.
The buttons carry a unique confirmation ID. Canceling it or performing another
workspace action invalidates that ID. **Discard and reload** loads the current
file, while **Discard to last checkpoint** uses the tab's cached pair. Either
choice passes the original guard to the mounted `Document.reload` with
`Discard_local`. The native editor checks the revision and active composition
before replacing the draft. A successful discard leaves a clean tab that can
be closed normally. The mounted reload leaves the disk untouched.

`restart_highlighting` cancels the previous producer and waits for it to unwind
before starting one for the active owner. That producer reads an authoritative
snapshot, skips provisional composition, publishes the lexical layer, and then
waits for the next revision through `Document.Changes.await`. A revision advance
or journal overflow both lead to `resnapshot`. A stale layer write also leads to
a fresh snapshot. Search, file I/O, and syntax coloring all use the same native
editor view. The [support walkthrough](support.md) explains the layers and the
backing versions used by save and reload.
