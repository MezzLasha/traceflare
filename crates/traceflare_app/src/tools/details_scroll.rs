//! A details pane's one scroll area: collapsible sections in a single scrolling column.
//!
//! No section scrolls on its own. A long body is a [`Lines`] element as tall as all its rows,
//! which builds only the rows the scroll area shows, so a wheel step moves every section and
//! every line together.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Style, Styled as _,
    TestSupportExt as _, Window, div, point, relative, size,
};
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
}

/// One pane's scroll area: where it is scrolled to and which sections are collapsed.
pub(crate) struct ScrollState {
    ids: ScrollIds,
    handle: ScrollHandle,
    /// Kept across selections, so a section the user closed stays closed.
    collapsed: HashSet<&'static str>,
}

impl ScrollState {
    pub fn new(ids: ScrollIds) -> Self {
        Self {
            ids,
            handle: ScrollHandle::new(),
            collapsed: HashSet::new(),
        }
    }

    pub fn is_collapsed(&self, key: &'static str) -> bool {
        self.collapsed.contains(key)
    }

    /// Back to the top, for another record or session.
    pub fn reset(&mut self) {
        self.handle.set_offset(point(Pixels::ZERO, Pixels::ZERO));
    }

    fn toggle(&mut self, key: &'static str) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key);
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

/// The scroll area: every section, heading then content, in one scrolling column.
pub(crate) fn details_scroll<V: 'static>(
    this: &mut V,
    state: fn(&mut V) -> &mut ScrollState,
    sections: Vec<Section<V>>,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = *cx.tokens();
    let ids = state(this).ids;
    let mut column = div()
        .id(ids.scroll)
        .test_support()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&state(this).handle);
    for Section {
        key,
        title,
        action,
        content,
    } in sections
    {
        let collapsed = state(this).is_collapsed(key);
        let toggle = div()
            .id(SharedString::from(format!("{}-{key}", ids.heading)))
            .test_support()
            .aria_label(title)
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
        let action = action.map(|HeadingAction { id, label, run }| {
            action_button(id, label, &t).on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
        });
        let heading = div()
            .flex()
            .items_center()
            .gap(space::S8)
            .px(space::S12)
            .py(space::S8)
            .child(toggle)
            .children(action);
        let content =
            (!collapsed).then(|| div().px(space::S12).pb(space::S8).child(content(this, cx)));
        column = column.child(
            div()
                .id(SharedString::from(format!("{}-{key}", ids.section)))
                .test_support()
                .flex()
                .flex_col()
                .flex_none()
                .border_b(layout::BORDER)
                .border_color(Hsla::from(t.border))
                .child(heading)
                .children(content),
        );
    }
    column.into_any_element()
}

/// A small button for a section's heading or content.
pub(crate) fn action_button(
    id: &'static str,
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
    count: usize,
    build: BuildRows,
}

impl Lines {
    /// `count` rows of `row::LOG`; `build` makes the rows of a range, as `cx.processor` gives it.
    pub fn new(
        id: impl Into<ElementId>,
        count: usize,
        build: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            count,
            build: Box::new(build),
        }
    }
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
        (window.request_layout(style, [], cx), ())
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
