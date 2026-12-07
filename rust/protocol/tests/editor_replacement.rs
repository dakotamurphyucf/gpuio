use binprot::BinProtWrite;
use gpuio_protocol::{NodeId, WindowId, decode, v1::*};

fn bytes<T: BinProtWrite>(value: &T) -> Vec<u8> {
    let mut bytes = Vec::new();
    value.binprot_write(&mut bytes).unwrap();
    bytes
}

fn fixture(hex: &str) -> Vec<u8> {
    hex.trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn guarded_editor_replacement_has_independent_bytes_and_preserves_the_legacy_encoding() {
    let window = WindowId::from_parts(0, 1).unwrap();
    let node = NodeId::from_parts(1, 2).unwrap();
    let destination = EditorSelectionPolicy::Select(EditorSelection { anchor: 4, head: 4 });
    let guarded = |revision, anchor, head| {
        Message::EditorCommand(
            7,
            window,
            node,
            EditorCommand::ReplaceAtSelection(
                "Task".into(),
                destination.clone(),
                EditorUndoPolicy::Record,
                EditorObservedSelection {
                    revision,
                    selection: EditorSelection { anchor, head },
                    require_focus: true,
                },
            ),
        )
    };
    let approved = guarded(3, 2, 0);
    let mut expected = fixture(include_str!(
        "../../../test/fixtures/editor-replace-observed.hex"
    ));
    assert_eq!(bytes(&approved), expected);
    assert_eq!(decode(&expected).unwrap(), approved);
    for end in 0..expected.len() {
        assert!(decode(&expected[..end]).is_err());
    }
    let mut uncorrelated = expected.clone();
    uncorrelated[1] = 0;
    assert!(decode(&uncorrelated).is_err());
    *expected.last_mut().unwrap() = 2;
    assert!(decode(&expected).is_err());
    for invalid in [guarded(-1, 2, 0), guarded(3, -1, 0), guarded(3, 2, 262145)] {
        assert!(decode(&bytes(&invalid)).is_err());
    }

    let legacy = Message::EditorCommand(
        7,
        window,
        node,
        EditorCommand::Replace(
            "Task".into(),
            destination,
            EditorUndoPolicy::Record,
            Some(3),
        ),
    );
    let legacy_bytes = fixture(include_str!(
        "../../../test/fixtures/editor-replace-legacy.hex"
    ));
    assert_eq!(bytes(&legacy), legacy_bytes);
    assert_eq!(decode(&legacy_bytes).unwrap(), legacy);

    let stale = vec![Event::EditorResult(
        7,
        window,
        node,
        EditorResult::Failed(EditorError::StaleSelection),
    )];
    assert_eq!(
        bytes(&stale),
        fixture(include_str!(
            "../../../test/fixtures/editor-replace-stale-selection.hex"
        ))
    );
}

#[test]
fn guarded_selection_has_a_distinct_wire_tag_and_rejects_invalid_observations() {
    let window = WindowId::from_parts(0, 1).unwrap();
    let node = NodeId::from_parts(1, 2).unwrap();
    let message = |correlation, revision, destination_head, observed_anchor| {
        Message::EditorCommand(
            correlation,
            window,
            node,
            EditorCommand::SelectAtSelection(
                EditorSelection {
                    anchor: 4,
                    head: destination_head,
                },
                EditorObservedSelection {
                    revision,
                    selection: EditorSelection {
                        anchor: observed_anchor,
                        head: 0,
                    },
                    require_focus: true,
                },
            ),
        )
    };
    let approved = message(7, 3, 2, 2);
    let mut expected = fixture(include_str!(
        "../../../test/fixtures/editor-select-observed.hex"
    ));
    assert_eq!(bytes(&approved), expected);
    assert_eq!(decode(&expected).unwrap(), approved);
    for end in 0..expected.len() {
        assert!(decode(&expected[..end]).is_err());
    }
    *expected.last_mut().unwrap() = 2;
    assert!(decode(&expected).is_err());
    for invalid in [
        message(0, 3, 2, 2),
        message(7, -1, 2, 2),
        message(7, 3, -1, 2),
        message(7, 3, 2, 262145),
    ] {
        assert!(decode(&bytes(&invalid)).is_err());
    }
}
