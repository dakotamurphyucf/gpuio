//! Retained source foregrounds and gutter appearance on the hidden macOS Metal scene.
use super::*;
use document::{Edit, Error, HighlightLayer, HighlightSpan, Request, Response, Snapshot};
use gpui::{HighlightStyle, SharedString, rgb};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
};
use ropey::Rope;
use std::ops::Range;

const RED: i64 = 0xff_0000;
const GREEN: i64 = 0x00_ff_00;
const BLUE: u32 = 0x00_00_ff;

struct Baseline;

impl InputHighlighter for Baseline {
    fn language(&self) -> SharedString {
        "fixture".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        vec![(
            range.clone(),
            HighlightStyle {
                color: Some(rgb(BLUE).into()),
                ..Default::default()
            },
        )]
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

fn span(start: usize, end: usize, foreground: i64) -> HighlightSpan {
    HighlightSpan {
        start: start as i64,
        end: end as i64,
        foreground,
    }
}

fn colors(cx: &mut App, window: WindowHandle<View>) -> [(usize, u64); 3] {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    window
        .update(cx, |_, window, _| {
            let image = window
                .render_to_image()
                .expect("hidden editor Metal readback");
            let mut channels = [(0, 0); 3];
            for sprite in window.painted_monochrome_sprites() {
                let ink = gpui::Rgba::from(sprite.color);
                let rgb = [ink.r, ink.g, ink.b];
                let Some(channel) = rgb.iter().position(|value| *value > 0.9) else {
                    continue;
                };
                if rgb[(channel + 1) % 3] > 0.1 || rgb[(channel + 2) % 3] > 0.1 {
                    continue;
                }
                // Only examine the scene's monochrome glyph bounds. The
                // source also contains an intrinsically colored emoji.
                let bounds = sprite.bounds;
                let x = bounds.left().as_f32().floor() as u32
                    ..(bounds.right().as_f32().ceil() as u32).min(image.width());
                let y = bounds.top().as_f32().floor() as u32
                    ..(bounds.bottom().as_f32().ceil() as u32).min(image.height());
                for y in y {
                    for x in x.clone() {
                        let pixel = image.get_pixel(x, y).0;
                        let value = u16::from(pixel[channel]);
                        if value > 120
                            && value > u16::from(pixel[(channel + 1) % 3]) + 70
                            && value > u16::from(pixel[(channel + 2) % 3]) + 70
                        {
                            channels[channel].0 += 1;
                            channels[channel].1 += u64::from(x);
                        }
                    }
                }
            }
            channels
        })
        .unwrap()
}

fn range_bounds(
    view: &mut View,
    node: NodeId,
    revision: i64,
    anchor: usize,
    head: usize,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpuio_protocol::editor_geometry::Snapshot> {
    let result = view.editors.get_mut(&node).unwrap().command(
        &EditorCommand::ReadRangeBounds(
            revision,
            EditorSelection {
                anchor: anchor as i64,
                head: head as i64,
            },
        ),
        window,
        cx,
    );
    let EditorResult::RangeBounds(bounds) = result else {
        panic!("expected a native range-bounds response");
    };
    bounds
}

fn exercise(
    cx: &mut App,
    window: WindowHandle<View>,
    placement: document::Attachment,
    initial: Snapshot,
) -> gpuio_protocol::editor_geometry::Snapshot {
    window
        .update(cx, |view, window, cx| {
            window.resize(gpui::size(gpui::px(480.), gpui::px(180.)));
            let base = view
                .session
                .borrow()
                .tree(placement.window)
                .unwrap()
                .revision();
            let sized = apply(
                &view.session,
                placement.window,
                base,
                vec![Op::SetStyle(
                    placement.node,
                    vec![Style::Fields(vec![Field::Height(Length::Px(120.))])],
                )],
            )
            .unwrap();
            view.update_editors(&sized.dirty, window, cx);
            window.refresh();
        })
        .unwrap();
    let handle = &initial.guard.document;
    let read_current = |cx: &mut App| read(cx, window, placement, handle);
    let put = |cx: &mut App, snapshot: &Snapshot, layer, spans| {
        request(
            cx,
            window,
            placement,
            Request::SetHighlights(target(snapshot), layer, spans),
        )
    };
    let reload = |cx: &mut App, snapshot: &Snapshot, text: String| {
        apply_source(
            cx,
            window,
            placement,
            Request::Reload(
                snapshot.guard.clone(),
                document::ReloadPolicy::DiscardLocal,
                text,
                "v1".into(),
            ),
        )
    };
    let source = "Z λ\r\nMMMM e\u{301} 🦀 WWWW\n";
    let clean = reload(cx, &initial, source.into());
    assert_eq!(clean.text, source);
    let embedded = source.find("MMMM").unwrap();
    let accent = source.find('\u{301}').unwrap();
    let close = source.find("WWWW").unwrap() + 4;
    let lexical = vec![span(embedded, close, GREEN)];
    let semantic = vec![
        span(embedded, embedded + 4, RED),
        span(accent, accent + 2, RED),
    ];
    let baseline = colors(cx, window);
    assert_eq!(baseline[..2], [(0, 0), (0, 0)]);
    assert_eq!(
        put(cx, &clean, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    assert_eq!(
        put(cx, &clean, HighlightLayer::Semantic, semantic.clone()),
        Ok(Response::HighlightsSet)
    );
    assert!(read_current(cx) == clean);
    let [red, green, _] = colors(cx, window);
    assert!(
        red.0 > 10 && green.0 > 10,
        "lexical/semantic paint: {red:?} {green:?}"
    );
    assert!(red.1 / (red.0 as u64) < green.1 / (green.0 as u64));

    assert_eq!(
        put(cx, &initial, HighlightLayer::Semantic, vec![]),
        Err(Error::StaleRevision)
    );
    let lambda = source.find('λ').unwrap();
    let crlf = source.find("\r\n").unwrap();
    for invalid in [
        span(lambda + 1, embedded, RED),
        span(0, crlf + 1, RED),
        span(embedded, source.len() + 1, RED),
    ] {
        assert_eq!(
            put(cx, &clean, HighlightLayer::Semantic, vec![invalid]),
            Err(Error::InvalidRange)
        );
    }
    assert_eq!(
        put(
            cx,
            &clean,
            HighlightLayer::Semantic,
            vec![span(0, 1, RED); document::MAX_HIGHLIGHT_SPANS + 1]
        ),
        Err(Error::LimitExceeded)
    );
    assert_eq!(colors(cx, window)[..2], [red, green]);
    assert_eq!(
        put(cx, &clean, HighlightLayer::Semantic, vec![]),
        Ok(Response::HighlightsSet)
    );
    let cleared = colors(cx, window);
    assert_eq!(cleared[0].0, 0);
    assert!(cleared[1].0 > green.0);

    let selected = apply_source(
        cx,
        window,
        placement,
        Request::Navigate(
            target(&clean),
            document::Navigation::Select,
            EditorSelection {
                anchor: embedded as i64,
                head: close as i64,
            },
        ),
    );
    assert_eq!(selected.guard, clean.guard);
    assert_eq!(&selected.text[embedded..close], &source[embedded..close]);
    assert!(colors(cx, window)[1].0 > 10);
    let edited = apply_source(
        cx,
        window,
        placement,
        Request::Edit(
            target(&selected),
            vec![Edit {
                start: 0,
                end: 1,
                replacement: "Y".into(),
            }],
            EditorSelection { anchor: 0, head: 0 },
        ),
    );
    assert_eq!(colors(cx, window)[1].0, 0);
    let history = |cx: &mut App, command| {
        window
            .update(cx, |view, window, cx| {
                let result = view
                    .editors
                    .get_mut(&placement.node)
                    .unwrap()
                    .command(&command, window, cx);
                assert!(matches!(result, EditorResult::Applied(_)));
            })
            .unwrap();
        read_current(cx)
    };
    assert_eq!(
        put(cx, &edited, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    let undone = history(cx, EditorCommand::Undo);
    assert_eq!(undone.text, source);
    assert_eq!(colors(cx, window)[1].0, 0);
    assert_eq!(
        put(cx, &undone, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    let redone = history(cx, EditorCommand::Redo);
    assert_eq!(redone.text, edited.text);
    assert_eq!(colors(cx, window)[1].0, 0);

    let mark = |cx: &mut App, text| {
        window
            .update(cx, |view, window, cx| {
                view.editors
                    .get(&placement.node)
                    .unwrap()
                    .mark_test_text(text, window, cx);
            })
            .unwrap();
        read_current(cx)
    };
    assert_eq!(
        put(cx, &redone, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    assert!(colors(cx, window)[1].0 > 10);
    let marked = mark(cx, "日");
    assert!(marked.composition.is_some());
    assert_eq!(
        put(cx, &marked, HighlightLayer::Lexical, vec![]),
        Err(Error::Composing)
    );
    assert_eq!(colors(cx, window)[1].0, 0);
    let canceled = mark(cx, "");
    assert_eq!(canceled.text, redone.text);
    assert!(canceled.composition.is_none());
    assert_eq!(colors(cx, window)[1].0, 0);
    assert_eq!(
        put(cx, &canceled, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    let marked = mark(cx, "に");
    window
        .update(cx, |view, window, cx| {
            view.editors
                .get(&placement.node)
                .unwrap()
                .unmark_test_source_text(window, cx);
        })
        .unwrap();
    let committed = read_current(cx);
    assert!(committed.composition.is_none());
    assert!(committed.guard.revision > marked.guard.revision);
    assert_eq!(committed.text, marked.text);
    assert_eq!(colors(cx, window)[1].0, 0);

    let ready = reload(cx, &committed, source.into());
    window
        .update(cx, |view, _, cx| {
            view.editors[&placement.node]
                .test_source_entity()
                .update(cx, |state, cx| {
                    state.set_highlighter_factory(
                        Rc::new(|name| {
                            (name == "fixture")
                                .then(|| Box::new(Baseline) as Box<dyn InputHighlighter>)
                        }),
                        cx,
                    );
                    state.set_highlighter("fixture", cx);
                });
        })
        .unwrap();
    let native = colors(cx, window);
    assert!(native[2].0 > 10, "native highlighter paint: {native:?}");
    assert_eq!(
        put(cx, &ready, HighlightLayer::Lexical, lexical.clone()),
        Ok(Response::HighlightsSet)
    );
    let combined = colors(cx, window);
    assert!(combined[1].0 > 10 && combined[2].0 > 10 && combined[2].0 < native[2].0);
    assert_eq!(
        put(cx, &ready, HighlightLayer::Lexical, vec![]),
        Ok(Response::HighlightsSet)
    );
    assert_eq!(colors(cx, window), native);
    assert_eq!(
        put(cx, &ready, HighlightLayer::Lexical, lexical),
        Ok(Response::HighlightsSet)
    );
    let same_text = reload(cx, &ready, source.into());
    assert!(same_text.guard.revision > ready.guard.revision);
    assert_eq!(colors(cx, window), native);

    // With the viewport at the top, the red first row is paintable and the
    // later green marker has no layout. After reveal, the lexical span starts
    // above the viewport but must still color the marker at its exact range.
    let mut tall = "TOP MMMM\n".repeat(40);
    let marker = tall.len();
    tall.push_str("VISIBLE WWWW\n");
    tall.push_str(&"tail\n".repeat(10));
    let tall = reload(cx, &same_text, tall);
    assert_eq!(
        put(
            cx,
            &tall,
            HighlightLayer::Lexical,
            vec![span(0, marker + 12, GREEN)]
        ),
        Ok(Response::HighlightsSet)
    );
    assert_eq!(
        put(cx, &tall, HighlightLayer::Semantic, vec![span(0, 8, RED)]),
        Ok(Response::HighlightsSet)
    );
    assert!(colors(cx, window)[0].0 > 10);
    let rendered_bounds = |cx: &mut App, anchor, head| {
        window
            .update(cx, |view, window, cx| {
                range_bounds(
                    view,
                    placement.node,
                    tall.guard.revision,
                    anchor,
                    head,
                    window,
                    cx,
                )
            })
            .unwrap()
    };
    assert!(rendered_bounds(cx, marker, marker + 7).is_none());
    let revealed = apply_source(
        cx,
        window,
        placement,
        Request::Navigate(
            target(&tall),
            document::Navigation::Reveal,
            EditorSelection {
                anchor: (marker + 7) as i64,
                head: marker as i64,
            },
        ),
    );
    assert_eq!(revealed.guard, tall.guard);
    let clipped = colors(cx, window);
    assert_eq!(clipped[0].0, 0);
    assert!(clipped[1].0 > 10);
    assert!(rendered_bounds(cx, 0, 3).is_none());
    let selection = rendered_bounds(cx, marker + 7, marker).unwrap();
    let left = rendered_bounds(cx, marker, marker).unwrap();
    let right = rendered_bounds(cx, marker + 7, marker + 7).unwrap();
    assert_eq!(selection.revision, tall.guard.revision);
    assert!(selection.width > 0. && selection.height > 0.);
    assert_eq!((left.width, right.width), (0., 0.));
    assert_eq!((left.y, right.y), (selection.y, selection.y));
    assert!(left.x < right.x && selection.x <= left.x && right.x <= selection.x + selection.width);

    window
        .update(cx, |view, window, cx| {
            assert!(window.is_a11y_active());
            let scale = f64::from(window.scale_factor());
            let green = gpui::Hsla::from(rgb(GREEN as u32));
            assert!(
                window.painted_monochrome_sprites().iter().any(|sprite| {
                    let x = f64::from(sprite.bounds.left().as_f32()) / scale;
                    let y = f64::from(sprite.bounds.top().as_f32()) / scale;
                    sprite.color == green
                        && x >= selection.x
                        && x < selection.x + selection.width
                        && y >= selection.y
                        && y < selection.y + selection.height
                }),
                "colored selected glyph is in the current range geometry"
            );
            let state = view.editors[&placement.node].test_source_entity().read(cx);
            assert_eq!(state.bridge_selection(), (marker + 7, marker));
            assert_eq!(state.selected_text().to_string(), "VISIBLE");
            let layout = state
                .bridge_text_layout()
                .snapshot()
                .expect("styled AX cells");
            assert_eq!(layout.revision, tall.guard.revision);
            assert_eq!(layout.source_len, tall.text.len());
            assert!(!layout.cells.iter().any(|cell| cell.bytes.start == 0));
            let first = layout
                .cells
                .iter()
                .find(|cell| cell.bytes == (marker..marker + 1))
                .unwrap();
            let last = layout
                .cells
                .iter()
                .find(|cell| cell.bytes == (marker + 6..marker + 7))
                .unwrap();
            assert!(first.bounds.size.width > gpui::px(0.));
            assert!((f64::from(first.bounds.left()) - left.x).abs() < 0.01);
            assert!((f64::from(last.bounds.right()) - right.x).abs() < 0.01);
            assert!((f64::from(first.bounds.top()) - left.y).abs() < 0.01);
        })
        .unwrap();
    println!("GPUIO_SOURCE_HIGHLIGHT_PAINT_OK");
    selection
}

fn exercise_gutter(cx: &mut App, transport: Arc<Transport>) {
    use gpui::Hsla;
    use std::path::PathBuf;

    let (window, placement, initial) = open_revision_fixture(cx, transport, 0);
    let source = "let first = 1\nlet second = 2\nlet third = 3";
    let selection = EditorSelection {
        anchor: 24,
        head: 20,
    };
    let edited = apply_source(
        cx,
        window,
        placement,
        Request::Edit(
            target(&initial),
            vec![Edit {
                start: 0,
                end: initial.text.len() as i64,
                replacement: source.into(),
            }],
            selection,
        ),
    );
    let set_appearance = |cx: &mut App, colors: Option<(u32, u32)>| {
        window
            .update(cx, |view, window, cx| {
                let mut styles = vec![
                    Style::Width(Length::Px(420.)),
                    Style::Height(Length::Px(135.)),
                ];
                if let Some((background, foreground)) = colors {
                    styles.push(Style::Background(Color::Rgba(i64::from(background))));
                    styles.push(Style::Foreground(Color::Rgba(i64::from(foreground))));
                }
                let base = view
                    .session
                    .borrow()
                    .tree(placement.window)
                    .unwrap()
                    .revision();
                let result = apply(
                    &view.session,
                    placement.window,
                    base,
                    vec![Op::SetStyle(placement.node, styles)],
                )
                .unwrap();
                view.update_editors(&result.dirty, window, cx);
                window.refresh();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    };
    let gutter = |cx: &mut App, name: &str, background: Hsla, active, inactive| {
        window
            .update(cx, |_, window, _| {
                let scale = window.scale_factor();
                let bounds = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| {
                        let width = quad.bounds.size.width.as_f32() / scale;
                        (10. ..60.).contains(&width)
                            && quad.bounds.size.height.as_f32() / scale >= 100.
                            && quad.background.as_solid() == Some(background)
                    })
                    .unwrap_or_else(|| panic!("{name}: opaque native gutter of {background:?}"))
                    .bounds;
                let inks: Vec<_> = window
                    .painted_monochrome_sprites()
                    .into_iter()
                    .filter(|glyph| {
                        glyph.bounds.left() >= bounds.left()
                            && glyph.bounds.right() <= bounds.right()
                            && glyph.bounds.top() >= bounds.top()
                            && glyph.bounds.bottom() <= bounds.bottom()
                    })
                    .map(|glyph| glyph.color)
                    .collect();
                assert!(inks.contains(&active), "{name}: active line ink {inks:?}");
                assert!(
                    inks.contains(&inactive),
                    "{name}: inactive line ink {inks:?}"
                );
                if let Some(directory) = std::env::var_os("GPUIO_RETAINED_GUTTER_CAPTURE_DIR") {
                    window
                        .render_to_image()
                        .expect("Metal gutter readback")
                        .save(PathBuf::from(directory).join(format!("retained-gutter-{name}.png")))
                        .unwrap();
                }
                bounds
            })
            .unwrap()
    };
    let geometry = |cx: &mut App| {
        window
            .update(cx, |view, window, cx| {
                range_bounds(
                    view,
                    placement.node,
                    edited.guard.revision,
                    20,
                    24,
                    window,
                    cx,
                )
                .expect("painted source selection")
            })
            .unwrap()
    };
    let dark = (0x171b24ff, 0xe7ebf3ff);
    let light = (0xf4f5f9ff, 0x172033ff);
    let projected = |cx: &mut App, name, pair: (u32, u32)| {
        let background = gpui::rgba(pair.0).into();
        let foreground: Hsla = gpui::rgba(pair.1).into();
        gutter(cx, name, background, foreground, foreground.opacity(0.75))
    };
    set_appearance(cx, Some(dark));
    let dark_gutter = projected(cx, "dark", dark);
    let before = geometry(cx);

    set_appearance(cx, Some(light));
    assert_eq!(projected(cx, "light", light), dark_gutter);
    assert_eq!(geometry(cx), before);

    set_appearance(cx, None);
    let colors = gpui_base::Theme::global(cx).tokens.colors;
    assert_eq!(
        gutter(
            cx,
            "default",
            colors.surface,
            colors.foreground,
            colors.muted_foreground
        ),
        dark_gutter
    );
    assert_eq!(geometry(cx), before);
    assert!(read(cx, window, placement, &initial.guard.document) == edited);

    window
        .update(cx, |view, window, cx| {
            view.editors.get_mut(&placement.node).unwrap().command(
                &EditorCommand::Undo,
                window,
                cx,
            );
        })
        .unwrap();
    assert_eq!(
        read(cx, window, placement, &initial.guard.document).text,
        initial.text
    );
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    println!("GPUIO_RETAINED_SOURCE_GUTTER_OK");
}

pub(super) fn run(cx: &mut gpui::AsyncApp, transport: Arc<Transport>) {
    use objc2::{msg_send, runtime::AnyObject};
    use objc2_foundation::{NSRange, NSRect, NSString};

    unsafe fn visit(object: *mut AnyObject, depth: usize) -> Option<(String, NSRect)> {
        if object.is_null() || depth > 16 {
            return None;
        }
        unsafe {
            let title: *mut NSString = msg_send![object, accessibilityTitle];
            let description: *mut NSString = msg_send![object, accessibilityHelp];
            let source = [title, description]
                .into_iter()
                .any(|text| !text.is_null() && (*text).to_string() == "Source");
            if source {
                let selected: *mut NSString = msg_send![object, accessibilitySelectedText];
                assert!(!selected.is_null(), "selected AX text");
                let range: NSRange = msg_send![object, accessibilitySelectedTextRange];
                let bounds: NSRect = msg_send![object, accessibilityFrameForRange: range];
                return Some(((*selected).to_string(), bounds));
            }
            let children: *mut AnyObject = msg_send![object, accessibilityChildren];
            if children.is_null() {
                return None;
            }
            let count: usize = msg_send![children, count];
            assert!(count < 512);
            (0..count).find_map(|index| {
                let child: *mut AnyObject = msg_send![children, objectAtIndex: index];
                visit(child, depth + 1)
            })
        }
    }

    cx.update(|cx| exercise_gutter(cx, transport.clone()));
    let (window, placement, initial) = cx.update(|cx| open_revision_fixture(cx, transport, 0));
    let view = super::super::editor_test::native_view(cx, window) as *mut AnyObject;
    let native_window: *mut AnyObject = unsafe { msg_send![view, window] };
    assert!(!native_window.is_null());
    // Ask for accessibility children outside the App borrow, as AppKit does.
    // This activates the lazy adapter for this test window only.
    unsafe {
        let _: *mut AnyObject = msg_send![native_window, accessibilityChildren];
    }
    let geometry = cx.update(|cx| exercise(cx, window, placement, initial));
    let (selected, ax_frame) =
        unsafe { visit(native_window, 0) }.expect("native source AX selection");
    assert_eq!(selected, "VISIBLE");
    assert!((ax_frame.size.width - geometry.width).abs() < 1.);
    assert!((ax_frame.size.height - geometry.height).abs() < 1.);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    println!("GPUIO_SOURCE_HIGHLIGHT_GEOMETRY_OK");
}
