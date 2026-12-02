# Source and file helpers

[files.ml](files.ml) validates the caller's one-to-three filenames and loads
regular files with an Eio buffered reader. It checks at most 262,145 bytes to
distinguish the native 262,144-byte source maximum from oversized input.
`Contents.of_string` checks UTF-8, embedded NULs, and the size limit before
a draft reaches the bridge. The backing version fingerprints the exact
validated bytes, including line endings.

When a user selects **Save**, `Document.prepare_save` captures committed bytes
and their backing version. `Files.save` rereads the file and compares its
fingerprint. A matching version permits an exclusive temporary file and atomic
rename. The code removes its temporary file on a failed save. It reports an
outcome back through `Document.acknowledge_save` so that the native owner
releases the capture. If the user typed during the write, an earlier version
can be acknowledged while the current draft remains dirty.
`Document.reload` takes a source and checkpoint guard and atomically
replaces a clean draft with validated disk bytes. Each open tab stores its
last validated contents and backing version. A successful reload replaces
that pair. A successful save records the bytes from the acknowledged capture,
even when a later edit is already dirty. If the file is missing or invalid,
the pair gives the user a known checkpoint to return to without reading or
changing the disk.

[source.ml](source.ml) looks for ASCII identifiers, decimal runs and complete
single-line double-quoted strings. It submits foreground colors for half-open
UTF-8 byte ranges. It uses ordinary ASCII delimiters for range ends and
handles non-ASCII bytes inside quoted strings without slicing any scalar.
This toy scanner is independent of any language server or grammar.

Small files get whole-document highlighting. When a document would exceed
one layer, **Previous page** and **Next page** select the matching region
of 40 logical lines. `Document.navigate … Reveal` moves the cursor to the
first line of that page. `Document.set_highlights` receives the exact source
snapshot and that page's absolute byte ranges. A page above the budget clears
the layer. Typing works there, too. Scanning stops at the first excess span and
holds no whole-file index. The retained sample does not update the chosen page
in response to arbitrary scrolling. Its public controller has no revision-bound
viewport observation stream.
