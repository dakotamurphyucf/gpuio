use gpuio_native::{
    mailbox::{MAX_COMMANDS, MAX_INPUT_EVENTS, Mailbox},
    session::Session,
};
use gpuio_protocol::{HandlerId, NodeId, WindowId, v1::*};
fn window(g: i64) -> WindowId {
    WindowId::from_parts(0, g).unwrap()
}

#[test]
fn negotiation_advertises_extended_styles_without_waiving_unknown_bits() {
    for required in [
        CAP_LINKS,
        CAP_BORDER_STYLES,
        CAP_ASPECT_RATIO,
        CAP_OPACITY_FACTOR,
        CAP_COMMAND_BINDINGS,
        CAP_NUMBER_INPUT_DRAFT,
        CAP_DISABLED_SUBTREES,
        CAP_AVATAR_FALLBACK,
        CAP_CONTROL_APPEARANCE,
        CAP_CONTROL_LABELS,
        CAP_CHECKABLE_NAVIGATION,
        CAPABILITIES,
    ] {
        let mut session = Session::default();
        for invalid in [-1, i64::MIN] {
            assert_eq!(
                session.hello(VERSION, invalid),
                Err(ErrorCode::UnsupportedCapability)
            );
            assert_eq!(
                session.validate_open(window(1), "not negotiated", 100., 100.),
                Err(ErrorCode::NotReady)
            );
        }
        assert_eq!(
            session.hello(VERSION, required),
            Ok(Event::Welcome(VERSION, CAPABILITIES))
        );
        assert_eq!(session.hello(VERSION, required), Err(ErrorCode::Busy));
    }
}
fn transaction() -> Transaction {
    Transaction {
        window: window(1),
        base: 0,
        revision: 1,
        operations: vec![
            Op::Create(
                NodeId::from_parts(0, 1).unwrap(),
                Kind::Button,
                "click".into(),
                Some(HandlerId::from_parts(0, 1).unwrap()),
            ),
            Op::SetRoot(Some(NodeId::from_parts(0, 1).unwrap())),
        ],
    }
}
#[test]
fn negotiation_closed_generations_and_render_requests() {
    let mut session = Session::default();
    assert_eq!(
        session.validate_open(window(1), "one", 100., 100.),
        Err(ErrorCode::NotReady)
    );
    for version in (0..VERSION).chain([VERSION + 1, i64::MAX]) {
        assert_eq!(
            session.hello(version, CAPABILITIES),
            Err(ErrorCode::UnsupportedVersion)
        );
    }
    assert_eq!(
        session.hello(VERSION, i64::MIN),
        Err(ErrorCode::UnsupportedCapability)
    );
    assert_eq!(
        session.hello(VERSION, CAPABILITIES),
        Ok(Event::Welcome(VERSION, CAPABILITIES))
    );
    session.open(1, window(1), "one", 100., 100.).unwrap();
    session.apply(&transaction()).unwrap();
    session.request_frame(2, window(1)).unwrap();
    assert_eq!(session.request_frame(3, window(1)), Err(ErrorCode::Busy));
    assert_eq!(session.painted(window(1), 0), vec![]);
    assert_eq!(
        session.painted(window(1), 1),
        vec![
            Event::Rendered(window(1), 1),
            Event::FrameRequested(2, window(1), 1)
        ]
    );
    assert!(session.painted(window(1), 1).is_empty());
    session.request_frame(4, window(1)).unwrap();
    assert_eq!(session.close(window(1)), Ok(Some(4)));
    assert_eq!(session.retained_bytes(), 0);
    assert_eq!(
        session.validate_open(window(1), "old", 100., 100.),
        Err(ErrorCode::StaleHandle)
    );
    session.open(5, window(2), "new", 100., 100.).unwrap();
    assert_eq!(
        session.press(
            window(1),
            NodeId::from_parts(0, 1).unwrap(),
            HandlerId::from_parts(0, 1).unwrap(),
            1
        ),
        None
    );
    assert!(session.painted(window(1), 1).is_empty());
    assert_eq!(session.shutdown(), vec![Event::Stopped]);
    assert_eq!(session.hello(VERSION, 0), Err(ErrorCode::Closed));
}
fn editor_node(slot: i64) -> NodeId {
    NodeId::from_parts(slot, 1).unwrap()
}

fn editor_operations(slot: i64) -> [Op; 2] {
    let id = editor_node(slot);
    let (kind, max_rows) = match slot {
        1..=6 => (Kind::SourceEditor, 1),
        7 => (Kind::Input, 1),
        _ => (Kind::Textarea, 8),
    };
    [
        Op::Create(
            id,
            kind,
            String::new(),
            Some(HandlerId::from_parts(slot, 1).unwrap()),
        ),
        Op::SetEditor(
            id,
            EditorConfig {
                label: "Editor".into(),
                placeholder: String::new(),
                read_only: false,
                disabled: false,
                submit_on_enter: false,
                auto_focus: false,
                min_rows: 1,
                max_rows,
            },
        ),
    ]
}

fn editor_tree(window: WindowId, editor_count: i64) -> Transaction {
    let root = editor_node(0);
    let mut operations = vec![Op::Create(root, Kind::Container, String::new(), None)];
    operations.extend((1..=editor_count).flat_map(editor_operations));
    operations.extend([
        Op::Splice(root, 0, 0, (1..=editor_count).map(editor_node).collect()),
        Op::SetRoot(Some(root)),
    ]);
    Transaction {
        window,
        base: 0,
        revision: 1,
        operations,
    }
}

#[test]
fn retained_tree_profiles_bound_transaction_peak_and_share_the_session_limit() {
    use gpuio_protocol::window::RetainedTreeProfile::EditorWorkspace;
    let mut session = Session::default();
    session.hello(VERSION, CAPABILITIES).unwrap();
    for slot in 0..3 {
        let id = WindowId::from_parts(slot, 1).unwrap();
        session
            .open_with_profile(1, id, "workspace", 640., 400., EditorWorkspace)
            .unwrap();
        // The eight-editor tree fits even with another field retained.
        session.apply(&editor_tree(id, 9)).unwrap();
    }

    let before = session.retained_bytes();
    let root = editor_node(0);
    let mut replace = Transaction {
        window: window(1),
        base: 1,
        revision: 2,
        operations: editor_operations(10)
            .into_iter()
            .chain([
                Op::Splice(root, 8, 1, vec![]),
                Op::Remove(editor_node(9)),
                Op::Splice(root, 8, 0, vec![editor_node(10)]),
            ])
            .collect(),
    };
    // Adding the replacement first exceeds the profile even though the final
    // tree has nine editors and the shared session still has room.
    assert_eq!(session.apply(&replace), Err(ErrorCode::LimitExceeded));
    assert_eq!(session.retained_bytes(), before);
    let tree = session.tree(window(1)).unwrap();
    assert_eq!(tree.revision(), 1);
    assert!(tree.get(editor_node(9)).is_some() && tree.get(editor_node(10)).is_none());
    replace.operations[..4].rotate_left(2);
    session.apply(&replace).unwrap();

    // The fourth window has its own 80 MiB limit. An eight-editor scene would
    // fit that window on its own, but the three other trees also count.
    let fourth = WindowId::from_parts(3, 1).unwrap();
    session
        .open_with_profile(1, fourth, "fourth", 640., 400., EditorWorkspace)
        .unwrap();
    let candidate = editor_tree(fourth, 8);
    assert_eq!(session.apply(&candidate), Err(ErrorCode::LimitExceeded));
    assert_eq!(session.retained_bytes(), before);
    assert_eq!(session.tree(fourth).unwrap().revision(), 0);
    session.close(window(1)).unwrap();
    session.apply(&candidate).unwrap();
    session.close(fourth).unwrap();

    // Reusing a slot with a normal open does not inherit the old profile.
    session.open(1, window(2), "standard", 640., 400.).unwrap();
    let before = session.retained_bytes();
    assert_eq!(
        session.apply(&editor_tree(window(2), 8)),
        Err(ErrorCode::LimitExceeded)
    );
    assert_eq!(session.retained_bytes(), before);
    assert_eq!(session.tree(window(2)).unwrap().revision(), 0);
    session.apply(&editor_tree(window(2), 7)).unwrap();
}

#[test]
fn submissions_reserve_responses_and_ack_drain_releases_window() {
    let mut mailbox = Mailbox::default();
    mailbox.submit(Message::Apply(transaction()), 100).unwrap();
    assert_eq!(
        mailbox.submit(Message::Apply(transaction()), 100),
        Err(ErrorCode::Busy)
    );
    assert!(matches!(mailbox.pop(), Some(Message::Apply(_))));
    mailbox.respond(Event::Accepted(window(1), 1));
    assert_eq!(
        mailbox.submit(Message::Apply(transaction()), 100),
        Err(ErrorCode::Busy)
    );
    assert_eq!(mailbox.drain(1), vec![Event::Accepted(window(1), 1)]);
    mailbox.submit(Message::Apply(transaction()), 100).unwrap();
    for _ in 1..MAX_COMMANDS {
        mailbox.submit(Message::Hello(VERSION, 0), 1).unwrap();
    }
    assert_eq!(mailbox.submit(Message::Shutdown, 1), Err(ErrorCode::Busy));
    for _ in 0..MAX_COMMANDS {
        mailbox.pop().unwrap();
        mailbox.respond(Event::Failed(0, ErrorCode::NotReady));
    }
    assert_eq!(mailbox.drain(256).len(), MAX_COMMANDS);
    mailbox.close();
    assert_eq!(mailbox.submit(Message::Shutdown, 1), Err(ErrorCode::Closed));
}
#[test]
fn input_pressure_has_ordered_explicit_overload_and_coalescing_barriers() {
    let mut mailbox = Mailbox::default();
    mailbox.input(Event::Rendered(window(1), 0)).unwrap();
    mailbox.input(Event::Rendered(window(1), 1)).unwrap();
    let click = Event::Press(
        window(1),
        NodeId::from_parts(0, 1).unwrap(),
        HandlerId::from_parts(0, 1).unwrap(),
        1,
    );
    mailbox.input(click.clone()).unwrap();
    mailbox.input(Event::Rendered(window(1), 2)).unwrap();
    assert_eq!(
        mailbox.drain(256),
        vec![
            Event::Rendered(window(1), 1),
            click.clone(),
            Event::Rendered(window(1), 2)
        ]
    );
    for _ in 0..MAX_INPUT_EVENTS {
        mailbox.input(click.clone()).unwrap();
    }
    assert_eq!(mailbox.input(click.clone()), Err(Box::new(click)));
    mailbox.fault(window(1));
    mailbox.fault(window(1));
    let events = mailbox.drain(256);
    assert_eq!(events.len(), MAX_INPUT_EVENTS + 1);
    assert_eq!(events.last(), Some(&Event::Overloaded(window(1))));
}

#[test]
fn window_close_and_terminal_stop_are_delivered_under_full_queues() {
    let mut mailbox = Mailbox::default();
    for _ in 0..MAX_COMMANDS {
        mailbox.submit(Message::Hello(VERSION, 0), 1).unwrap();
    }
    for i in 0..MAX_INPUT_EVENTS {
        let id = WindowId::from_parts((i % 2) as i64, 1).unwrap();
        mailbox.input(Event::Rendered(id, 0)).unwrap();
    }
    mailbox.control(Event::CloseRequested(window(1)));
    mailbox.control(Event::CloseRequested(window(1)));

    mailbox.close();
    assert!(mailbox.pop().is_none());
    let events = mailbox.drain(256);
    assert_eq!(
        &events[events.len() - 2..],
        &[Event::CloseRequested(window(1)), Event::Stopped]
    );
    mailbox.close();
    assert!(mailbox.drain(256).is_empty());
}

#[test]
fn asset_acquisition_is_application_owned_and_gated_by_session_lifecycle() {
    use gpuio_protocol::asset::Format;
    let mut session = Session::default();
    assert!(matches!(session.assets(), Err(ErrorCode::NotReady)));
    session.hello(VERSION, CAPABILITIES).unwrap();
    session
        .open(1, window(1), "asset owner", 100., 100.)
        .unwrap();
    let id = session.assets().unwrap().begin(Format::Png, 3).unwrap();
    session
        .assets()
        .unwrap()
        .append(id, 0, &[0, 255, 128])
        .unwrap();
    session.assets().unwrap().finish(id).unwrap();
    let reader = session.assets().unwrap().acquire(id).unwrap();
    session.close(window(1)).unwrap();
    // Application-scope assets can be reused by another window.
    session
        .open(2, window(2), "another window", 100., 100.)
        .unwrap();
    assert_eq!(
        session
            .assets()
            .unwrap()
            .acquire(id)
            .unwrap()
            .source()
            .as_bytes(),
        &[0, 255, 128]
    );
    session.assets().unwrap().release(id).unwrap();
    assert!(session.assets().unwrap().acquire(id).is_err());
    assert_eq!(reader.source().as_bytes(), &[0, 255, 128]);
    assert_eq!(session.assets().unwrap().stats().reserved_bytes, 3);
    drop(reader);
    assert_eq!(session.assets().unwrap().stats().reserved_bytes, 0);
    let pending = session.assets().unwrap().begin(Format::Svg, 8).unwrap();
    session
        .assets()
        .unwrap()
        .append(pending, 0, b"<svg")
        .unwrap();
    assert!(
        session
            .shutdown()
            .iter()
            .any(|event| matches!(event, Event::Stopped))
    );
    assert!(matches!(session.assets(), Err(ErrorCode::Closed)));
}
