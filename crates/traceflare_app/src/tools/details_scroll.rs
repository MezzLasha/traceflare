//! A details pane's one scroll area: collapsible sections in a single scrolling column.
//!
//! No section scrolls on its own. A long body is a [`Lines`] element as tall as all its rows,
//! which builds only the rows the scroll area shows, so a wheel step moves every section and
//! every line together.
//!
//! A copy of the heading of the section at the top edge stays pinned there. When content above
//! the edge changes height, or a section is toggled, the offset moves in the same frame so what
//! the user was looking at stays in place.
//!
//! Each heading is a tab stop, and one the focus moves to is scrolled into view. A click on a
//! heading takes no focus, so the list beside the pane keeps the keys.

use crate::tools::details_split::DetailsSplit;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Div, Element, ElementId,
    FocusHandle, GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement,
    LayoutId, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Style, Styled as _, TestSupportExt as _, Window, div, point,
    relative, size, transparent_black,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use traceflare_ui::theme::TokensExt as _;
use traceflare_ui::tokens::{Palette, font, layout, radius, row, space};

#[cfg(test)]
thread_local! {
    /// Rows built by [`Lines`], for the tests that bound the work of one frame.
    pub(crate) static LINES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Ids of one pane's scroll area. Static, so a render allocates nothing.
#[derive(Clone, Copy)]
pub(crate) struct ScrollIds {
    /// The scrolling column.
    pub scroll: &'static str,
    /// Prefix of each section's box: `{section}-{key}`.
    pub section: &'static str,
    /// Prefix of each section's heading toggle: `{heading}-{key}`.
    pub heading: &'static str,
    /// The pinned heading: `{pinned}`, with `{pinned}-toggle` and `{pinned}-action` inside.
    pub pinned: &'static str,
}

/// One pane's scroll area: where it is scrolled to and which sections are collapsed.
pub(crate) struct ScrollState {
    ids: ScrollIds,
    handle: ScrollHandle,
    /// Kept across selections, so a section the user closed stays closed.
    collapsed: HashSet<&'static str>,
    /// Written by the elements while they lay out and prepaint, read by the next prepaint and by
    /// the toggles.
    frame: Rc<RefCell<Frame>>,
}

/// What the scroll area's elements saw in the last frame.
#[derive(Default)]
struct Frame {
    /// This frame's sections, in order.
    sections: Vec<(&'static str, LayoutId)>,
    /// This frame's heading rows, by section.
    headings: Vec<(&'static str, LayoutId)>,
    /// This frame's `Lines`, by section.
    lines: Vec<(&'static str, LayoutId, usize)>,
    /// Where the sections were at the last prepaint.
    geometry: Vec<SectionBox>,
    /// An offset asked for since the last prepaint.
    pending: Option<Target>,
    /// The section the pinned heading showed, its y below the top edge, and its height.
    pinned: Option<(&'static str, Pixels, Pixels)>,
    /// The section whose heading had the focus at the last prepaint.
    focused: Option<&'static str>,
}

/// A section's place in the scrolled content, where 0 is the top of the first section.
#[derive(Clone, Copy, PartialEq)]
struct SectionBox {
    key: &'static str,
    top: Pixels,
    height: Pixels,
    /// How tall its heading row is.
    heading: Pixels,
    /// The top of the section's `Lines` and how many rows it has.
    lines: Option<(Pixels, usize)>,
}

/// What is at the top edge, so it can stay there while the content above it changes height.
#[derive(Clone, Copy)]
enum Anchor {
    Start,
    /// The edge is `px` below the section's top; above it when the section's heading is the
    /// next one, pushing the pinned copy.
    Section {
        key: &'static str,
        px: Pixels,
    },
    /// The edge is `px` below the top of row `line` of the section's `Lines`.
    Line {
        key: &'static str,
        line: usize,
        px: Pixels,
    },
}

/// An offset asked for by the pane or a toggle, applied at the next prepaint.
#[derive(Clone, Copy)]
enum Target {
    Top,
    /// The heading of `key` stays `at` below the top edge.
    Keep {
        key: &'static str,
        at: Pixels,
    },
}

impl Anchor {
    /// The anchor of the top edge `edge` in `boxes`, with `pinned` the height of the pinned
    /// copy if one showed. `now` are the sections of the frame the anchor is for.
    fn at(boxes: &[SectionBox], now: &[SectionBox], edge: Pixels, pinned: Option<Pixels>) -> Self {
        let Some(k) = boxes
            .iter()
            .rposition(|b| b.top <= edge)
            .filter(|_| edge > Pixels::ZERO)
        else {
            return Anchor::Start;
        };
        let b = &boxes[k];
        if let Some((top, count)) = b.lines {
            let into = (edge - top).to_f64();
            let line = (into / row::LOG.to_f64()).floor();
            if into >= 0. && (line as usize) < count {
                return Anchor::Line {
                    key: b.key,
                    line: line as usize,
                    px: Pixels::from(into - line * row::LOG.to_f64()),
                };
            }
        }
        // The next heading is in view right under the edge, so it, not the end of the section
        // above it, is what the user sees there. One that is going away cannot be kept.
        let next = boxes
            .get(k + 1)
            .filter(|n| pinned.is_some_and(|h| n.top - edge <= h))
            .filter(|n| now.iter().any(|b| b.key == n.key));
        let b = next.unwrap_or(b);
        Anchor::Section {
            key: b.key,
            px: edge - b.top,
        }
    }

    /// The top edge that puts this anchor back where it was, in `boxes`.
    fn edge(self, boxes: &[SectionBox]) -> Pixels {
        let find = |key| boxes.iter().find(|b| b.key == key);
        match self {
            Anchor::Start => Pixels::ZERO,
            Anchor::Section { key, px: at } => {
                find(key).map_or(Pixels::ZERO, |b| b.top + at.min(b.height))
            }
            Anchor::Line { key, line, px: at } => {
                find(key).map_or(Pixels::ZERO, |b| match b.lines {
                    Some((top, count)) if count > 0 => {
                        let line = line.min(count - 1) as f64;
                        Pixels::from(top.to_f64() + line * row::LOG.to_f64()) + at
                    }
                    // Its rows are gone: show its heading.
                    _ => b.top,
                })
            }
        }
    }
}

/// The top edge that shows the whole heading of `key` in an area `height` tall that is at
/// `edge`; `None` when it shows already.
fn reveal(boxes: &[SectionBox], key: &str, edge: Pixels, height: Pixels) -> Option<Pixels> {
    let b = boxes.iter().find(|b| b.key == key)?;
    let lowest = b.top + b.heading - height;
    if b.top < edge {
        // Above the edge, or under the pinned copy: at the edge it needs no copy.
        Some(b.top)
    } else {
        (edge < lowest).then_some(lowest)
    }
}

impl ScrollState {
    pub fn new(ids: ScrollIds) -> Self {
        Self {
            ids,
            handle: ScrollHandle::new(),
            collapsed: HashSet::new(),
            frame: Rc::default(),
        }
    }

    pub fn is_collapsed(&self, key: &'static str) -> bool {
        self.collapsed.contains(key)
    }

    /// Back to the top, for another record or session.
    pub fn reset(&mut self) {
        self.frame.borrow_mut().pending = Some(Target::Top);
    }

    /// `count` rows of `row::LOG` for section `key`; `build` makes the rows of a range, as
    /// `cx.processor` gives it.
    pub fn lines(
        &self,
        id: impl Into<ElementId>,
        key: &'static str,
        count: usize,
        build: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Lines {
        Lines {
            id: id.into(),
            key,
            count,
            build: Box::new(build),
            frame: self.frame.clone(),
        }
    }

    /// Collapses or expands `key`, keeping its heading where it is on screen: the pinned copy's
    /// place while that shows it, else the heading's own.
    fn toggle(&mut self, key: &'static str) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key);
        }
        let mut frame = self.frame.borrow_mut();
        let at = match frame.pinned {
            // Enter on a focused heading under the copy acts on what the copy shows.
            Some((pinned, y, _)) if pinned == key => Some(y),
            _ => frame
                .geometry
                .iter()
                .find(|b| b.key == key)
                .map(|b| b.top + self.handle.offset().y),
        };
        if let Some(at) = at {
            frame.pending = Some(Target::Keep { key, at });
        }
    }
}

type Content<V> = Box<dyn FnOnce(&mut V, &mut Context<V>) -> AnyElement>;

/// One section as a pane describes it.
pub(crate) struct Section<V> {
    pub key: &'static str,
    pub title: &'static str,
    /// A button at the end of the heading, such as Copy body.
    pub action: Option<HeadingAction<V>>,
    /// Called only when the section is expanded.
    pub content: Content<V>,
}

impl<V> Section<V> {
    pub fn new(
        key: &'static str,
        title: &'static str,
        content: impl FnOnce(&mut V, &mut Context<V>) -> AnyElement + 'static,
    ) -> Self {
        Self {
            key,
            title,
            action: None,
            content: Box::new(content),
        }
    }
}

type Run<V> = Rc<dyn Fn(&mut V, &mut Context<V>)>;

pub(crate) struct HeadingAction<V> {
    pub id: &'static str,
    pub label: &'static str,
    pub run: Run<V>,
}

impl<V> Clone for HeadingAction<V> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            label: self.label,
            run: self.run.clone(),
        }
    }
}

/// What a section's heading row shows, in the flow and pinned.
struct Head<V> {
    key: &'static str,
    title: &'static str,
    focus: FocusHandle,
    action: Option<HeadingAction<V>>,
}

impl<V> Clone for Head<V> {
    fn clone(&self) -> Self {
        Self {
            key: self.key,
            title: self.title,
            focus: self.focus.clone(),
            action: self.action.clone(),
        }
    }
}

/// Where a heading row is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    InFlow,
    Pinned,
}

/// A section's heading row: chevron and title, then its action. The same in the flow and pinned.
fn heading<V: 'static>(
    state: fn(&mut V) -> &mut ScrollState,
    ids: ScrollIds,
    head: Head<V>,
    collapsed: bool,
    slot: Slot,
    window: &Window,
    cx: &mut Context<V>,
) -> Div {
    let t = *cx.tokens();
    let Head {
        key,
        title,
        focus,
        action,
    } = head;
    // What `focus_visible` tests, by hand: the pinned copy shows the ring without the focus.
    let ring = focus.is_focused(window) && window.last_input_was_keyboard();
    let (toggle_id, action_id) = match slot {
        Slot::InFlow => (SharedString::from(format!("{}-{key}", ids.heading)), None),
        Slot::Pinned => (
            SharedString::from(format!("{}-toggle", ids.pinned)),
            Some(SharedString::from(format!("{}-action", ids.pinned))),
        ),
    };
    let toggle = div()
        .id(toggle_id)
        .test_support()
        .aria_label(title)
        .aria_expanded(!collapsed)
        .flex_1()
        .flex()
        .items_center()
        .gap(space::S6)
        .cursor_pointer()
        .text_size(font::LABEL)
        .font_weight(font::SEMIBOLD)
        .text_color(Hsla::from(t.text_muted))
        .on_click(cx.listener(move |this, _, _, cx| {
            state(this).toggle(key);
            cx.notify();
        }))
        .child(if collapsed { "\u{25b8}" } else { "\u{25be}" })
        .child(title);
    // Only the heading in the flow is a tab stop.
    let toggle = match slot {
        Slot::InFlow => toggle
            .track_focus(&focus.tab_stop(true))
            // Runs before the focus listener `track_focus` adds, so a click takes no focus.
            .on_any_mouse_down(|_, window, _| window.prevent_default()),
        Slot::Pinned => toggle,
    };
    let action = action.map(|HeadingAction { id, label, run }| {
        let id = action_id.map_or_else(|| ElementId::from(id), ElementId::from);
        action_button(id, label, &t).on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
    });
    div()
        .flex()
        .items_center()
        .gap(space::S8)
        // The border is always there, so the ring moves nothing.
        .px(space::S12 - layout::FOCUS_RING)
        .py(space::S8 - layout::FOCUS_RING)
        .border(layout::FOCUS_RING)
        .border_color(if ring {
            Hsla::from(t.accent)
        } else {
            transparent_black()
        })
        .child(toggle)
        .children(action)
}

/// The scroll area: every section, heading then content, in one scrolling column, and over it
/// the heading of the section at the top edge once its own has scrolled away. The headings'
/// focus handles are the pane's, so the focus stays on one across a layout switch.
pub(crate) fn details_scroll<V: 'static>(
    this: &mut V,
    state: fn(&mut V) -> &mut ScrollState,
    split: fn(&V) -> &DetailsSplit,
    sections: Vec<Section<V>>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = *cx.tokens();
    let ids = state(this).ids;
    let frame = state(this).frame.clone();
    // A section can go away under the focus, as Error does on another request, and keys sent
    // to what is not drawn reach no handler.
    let gone = frame
        .borrow()
        .focused
        .filter(|key| sections.iter().all(|s| s.key != *key));
    if gone.is_some_and(|key| split(this).pane_focus(key, cx).is_focused(window)) {
        split(this).focus_container(window, cx);
    }
    let mut column = div()
        .id(ids.scroll)
        .test_support()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&state(this).handle);
    let mut heads = Vec::with_capacity(sections.len());
    for Section {
        key,
        title,
        action,
        content,
    } in sections
    {
        let collapsed = state(this).is_collapsed(key);
        let head = Head {
            key,
            title,
            focus: split(this).pane_focus(key, cx),
            action,
        };
        let row = Probe {
            key,
            into: |frame| &mut frame.headings,
            frame: frame.clone(),
            child: heading(
                state,
                ids,
                head.clone(),
                collapsed,
                Slot::InFlow,
                window,
                cx,
            )
            .into_any_element(),
        };
        heads.push(head);
        let content =
            (!collapsed).then(|| div().px(space::S12).pb(space::S8).child(content(this, cx)));
        column = column.child(Probe {
            key,
            into: |frame| &mut frame.sections,
            frame: frame.clone(),
            child: div()
                .id(SharedString::from(format!("{}-{key}", ids.section)))
                .test_support()
                .flex()
                .flex_col()
                .flex_none()
                .border_b(layout::BORDER)
                .border_color(Hsla::from(t.border))
                .child(row)
                .children(content)
                .into_any_element(),
        });
    }
    let focus = heads.iter().map(|h| (h.key, h.focus.clone())).collect();
    let pinned = cx.processor(move |this: &mut V, key: &'static str, window, cx| {
        let Some(head) = heads.iter().find(|h| h.key == key).cloned() else {
            return div().into_any_element();
        };
        let collapsed = state(this).is_collapsed(key);
        let t = *cx.tokens();
        div()
            .id(ids.pinned)
            .test_support()
            .w_full()
            .bg(Hsla::from(t.surface))
            .border_b(layout::BORDER)
            .border_color(Hsla::from(t.border))
            // The wheel still scrolls the area under it; clicks and hover stop here.
            .block_mouse_except_scroll()
            .child(heading(
                state,
                ids,
                head,
                collapsed,
                Slot::Pinned,
                window,
                cx,
            ))
            .into_any_element()
    });
    DetailsScroll {
        column: column.into_any_element(),
        handle: state(this).handle.clone(),
        frame,
        pinned: Box::new(pinned),
        focus,
    }
    .into_any_element()
}

type BuildPinned = Box<dyn Fn(&'static str, &mut Window, &mut App) -> AnyElement>;

/// The scrolling column and the pinned heading over it. It sets the column's offset before the
/// column prepaints, so content that changes height, a toggle and the pinned heading all show
/// their result in the frame that causes them.
struct DetailsScroll {
    column: AnyElement,
    handle: ScrollHandle,
    frame: Rc<RefCell<Frame>>,
    pinned: BuildPinned,
    /// Each heading's focus handle, by section.
    focus: Vec<(&'static str, FocusHandle)>,
}

impl IntoElement for DetailsScroll {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl DetailsScroll {
    /// The sections laid out this frame, in content space.
    fn boxes(&self, area: Bounds<Pixels>, window: &mut Window) -> Vec<SectionBox> {
        let frame = self.frame.borrow();
        frame
            .sections
            .iter()
            .map(|&(key, id)| {
                let b = window.layout_bounds(id);
                let lines = frame
                    .lines
                    .iter()
                    .find(|l| l.0 == key)
                    .map(|&(_, id, count)| (window.layout_bounds(id).top() - area.top(), count));
                let heading = frame
                    .headings
                    .iter()
                    .find(|h| h.0 == key)
                    .map_or(Pixels::ZERO, |&(_, id)| {
                        window.layout_bounds(id).size.height
                    });
                SectionBox {
                    key,
                    top: b.top() - area.top(),
                    height: b.size.height,
                    heading,
                    lines,
                }
            })
            .collect()
    }
}

impl Element for DetailsScroll {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        {
            let mut frame = self.frame.borrow_mut();
            frame.sections.clear();
            frame.headings.clear();
            frame.lines.clear();
        }
        (self.column.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        area: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let boxes = self.boxes(area, window);
        let focused = self
            .focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|&(key, _)| key);
        {
            let mut frame = self.frame.borrow_mut();
            let offset = self.handle.offset();
            let anchor = |frame: &Frame| {
                let pinned = frame.pinned.map(|p| p.2);
                Anchor::at(&frame.geometry, &boxes, -offset.y, pinned)
            };
            let moved_to = focused.filter(|_| focused != frame.focused);
            frame.focused = focused;
            // A toggle or a new record says where to be; otherwise a heading the focus moved
            // to is brought into view.
            let edge = match frame.pending.take() {
                Some(Target::Top) => Some(Pixels::ZERO),
                Some(Target::Keep { key, at }) => boxes
                    .iter()
                    .find(|b| b.key == key)
                    .map(|b| b.top - at)
                    .or_else(|| Some(anchor(&frame).edge(&boxes))),
                None => {
                    // A wheel step leaves the boxes as they were and the offset to GPUI.
                    let kept = (boxes != frame.geometry).then(|| anchor(&frame).edge(&boxes));
                    moved_to
                        .and_then(|key| {
                            let from = kept.unwrap_or(-offset.y);
                            reveal(&boxes, key, from, area.size.height)
                        })
                        .or(kept)
                }
            };
            if let Some(edge) = edge {
                // The column clamps it to its range when it prepaints.
                self.handle.set_offset(point(offset.x, -edge));
            }
            frame.geometry = boxes;
        }
        self.column.prepaint(window, cx);

        let mut frame = self.frame.borrow_mut();
        let edge = -self.handle.offset().y;
        let shown = frame.geometry.iter().rposition(|b| b.top <= edge);
        // Pinned only once the section's own heading has started to leave the top edge.
        let Some(k) = shown.filter(|&k| frame.geometry[k].top < edge) else {
            frame.pinned = None;
            return None;
        };
        let key = frame.geometry[k].key;
        let next = frame.geometry.get(k + 1).map(|b| b.top - edge);
        drop(frame);
        let mut pinned = (self.pinned)(key, window, cx);
        let space = size(
            AvailableSpace::Definite(area.size.width),
            AvailableSpace::MinContent,
        );
        let height = pinned.layout_as_root(space, window, cx).height;
        // The next heading pushes it up, so the two never overlap.
        let y = next.map_or(Pixels::ZERO, |next| (next - height).min(Pixels::ZERO));
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            pinned.prepaint_at(point(area.left(), area.top() + y), window, cx);
        });
        self.frame.borrow_mut().pinned = Some((key, y, height));
        Some(pinned)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        area: Bounds<Pixels>,
        _request_layout: &mut (),
        pinned: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.column.paint(window, cx);
        if let Some(pinned) = pinned {
            window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                pinned.paint(window, cx)
            });
        }
    }
}

/// A section's box or heading row, passed through as it is; it notes its layout for the scroll
/// area.
struct Probe {
    key: &'static str,
    /// The list its layout goes in.
    into: fn(&mut Frame) -> &mut Vec<(&'static str, LayoutId)>,
    frame: Rc<RefCell<Frame>>,
    child: AnyElement,
}

impl IntoElement for Probe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Probe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = self.child.request_layout(window, cx);
        (self.into)(&mut self.frame.borrow_mut()).push((self.key, layout));
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// A small button for a section's heading or content.
pub(crate) fn action_button(
    id: impl Into<ElementId>,
    label: &'static str,
    t: &Palette,
) -> impl IntoElement + gpui_kit::StatefulInteractiveElement + gpui_kit::Styled + gpui_kit::ParentElement
{
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .flex_none()
        .px(space::S8)
        .py(space::S2)
        .rounded(radius::CONTROL)
        .bg(Hsla::from(t.elevated))
        .text_size(font::LABEL)
        .text_color(Hsla::from(t.text))
        .cursor_pointer()
        .child(label)
}

type BuildRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

/// Rows of one fixed height, built only where the scroll area shows them.
pub(crate) struct Lines {
    id: ElementId,
    /// The section the rows belong to, so the scroll area can keep a row at its top edge.
    key: &'static str,
    count: usize,
    build: BuildRows,
    frame: Rc<RefCell<Frame>>,
}

impl IntoElement for Lines {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Lines {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (row::LOG * self.count as f32).into();
        style.flex_shrink = 0.;
        let layout = window.request_layout(style, [], cx);
        self.frame
            .borrow_mut()
            .lines
            .push((self.key, layout, self.count));
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        // The scrolling column's mask, so only the rows on screen are built.
        let clip = window.content_mask().bounds;
        let top = bounds.top().to_f64();
        let height = row::LOG.to_f64();
        let first = ((clip.top().to_f64() - top) / height).floor().max(0.) as usize;
        let end =
            (((clip.bottom().to_f64() - top) / height).ceil().max(0.) as usize).min(self.count);
        if first >= end {
            return Vec::new();
        }
        let mut rows = (self.build)(first..end, window, cx);
        #[cfg(test)]
        LINES.with(|c| c.set(c.get() + rows.len()));
        let space = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(row::LOG),
        );
        for (i, row) in (first..end).zip(rows.iter_mut()) {
            // In f64: a body may be millions of rows tall, past where f32 holds every pixel.
            let y = Pixels::from(top + height * i as f64);
            row.layout_as_root(space, window, cx);
            row.prepaint_at(point(bounds.left(), y), window, cx);
        }
        rows
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        rows: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::details_split::SplitIds;
    use gpui_kit::{TestAppContext, VisualTestContext, px};

    /// Three sections of plain content, `tall` high, in a window 600 high.
    struct Harness {
        split: DetailsSplit,
        scroll: ScrollState,
        tall: [Pixels; 3],
    }

    const KEYS: [&str; 3] = ["a", "b", "c"];

    impl gpui_kit::Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let sections = KEYS
                .into_iter()
                .zip(self.tall)
                .map(|(key, height)| {
                    Section::new(key, key, move |_: &mut Self, _| {
                        div().h(height).into_any_element()
                    })
                })
                .collect();
            let area = details_scroll(
                self,
                |this| &mut this.scroll,
                |this| &this.split,
                sections,
                window,
                cx,
            );
            div().size_full().flex().flex_col().child(area)
        }
    }

    fn open(
        cx: &mut TestAppContext,
        tall: [Pixels; 3],
    ) -> (gpui_kit::Entity<Harness>, &mut VisualTestContext) {
        crate::test_support::init(cx);
        let ids = SplitIds {
            split: "h-split",
            body: "h-body",
            overlay: "h-overlay",
        };
        let (view, cx) = cx.add_window_view(|window, cx| Harness {
            split: DetailsSplit::new(ids, px(0.), window, cx),
            scroll: ScrollState::new(ScrollIds {
                scroll: "h-scroll",
                section: "h-section",
                heading: "h-sec",
                pinned: "h-pinned",
            }),
            tall,
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        cx.run_until_parked();
        (view, cx)
    }

    /// How far below the top edge section `key` starts, in the frame last drawn.
    fn below(cx: &mut VisualTestContext, key: &str) -> Pixels {
        use gpui_kit::test::TestWindowExt as _;
        cx.update(|window, _| {
            window.find(format!("h-section-{key}")).bounds().top()
                - window.find("h-scroll").bounds().top()
        })
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// Scrolls so that section `key` starts `at` below the top edge.
    fn scroll_to(cx: &mut VisualTestContext, key: &str, at: Pixels) {
        let by = at - below(cx, key);
        crate::test_support::wheel(cx, "h-scroll", by);
    }

    fn focus(
        view: &gpui_kit::Entity<Harness>,
        key: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let handle = view.read(cx).split.pane_focus(key, cx);
        window.focus(&handle, cx);
    }

    #[gpui_kit::test]
    fn focus_moving_as_content_arrives_above_keeps_a_visible_heading(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, [px(400.), px(200.), px(2_000.)]);
        scroll_to(cx, "b", px(-50.));
        let at = below(cx, "c");
        cx.update(|window, cx| {
            focus(&view, "c", window, cx);
            view.update(cx, |h, cx| {
                h.tall[0] = px(1_400.);
                cx.notify();
            });
        });
        assert_eq!(below(cx, "c"), at, "it was in view and stays put");
        assert_eq!(below(cx, "b"), px(-50.));
    }

    #[gpui_kit::test]
    fn focus_moving_as_content_arrives_above_still_reveals(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, [px(400.), px(2_000.), px(2_000.)]);
        scroll_to(cx, "b", px(-50.));
        cx.update(|window, cx| {
            focus(&view, "c", window, cx);
            view.update(cx, |h, cx| {
                h.tall[0] = px(1_400.);
                cx.notify();
            });
        });
        let height = cx.update(|window, _| window.viewport_size().height);
        assert!(below(cx, "c") > px(0.) && below(cx, "c") < height);
        let shown = below(cx, "c");
        draw(cx);
        assert_eq!(below(cx, "c"), shown);
    }

    #[gpui_kit::test]
    fn a_toggle_wins_over_a_focus_move_in_the_same_frame(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, [px(400.), px(2_000.), px(2_000.)]);
        scroll_to(cx, "b", px(100.));
        cx.update(|window, cx| {
            // Heading `a` is above the view, so revealing it would move everything.
            focus(&view, "a", window, cx);
            view.update(cx, |h, cx| {
                h.scroll.toggle("b");
                cx.notify();
            });
        });
        assert_eq!(below(cx, "b"), px(100.), "the toggled heading stays");
        // The reveal is not kept for a later frame either.
        draw(cx);
        assert_eq!(below(cx, "b"), px(100.));
    }
}
