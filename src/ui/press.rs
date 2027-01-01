//! Everything that can be clicked can be reached and used with the keyboard, and shows that it has
//! the focus. `Press` is the button behind it, `Area` a part of the window, `Walk` a long list.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::actions::Cancel;
use gpui_kit::base::{Button, FocusTrapElement as _, Selectable};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::icon;
use crate::theme::{c, p};

actions!(
    amboso,
    [
        /// On to the next control of a long list, also if it has to be scrolled for that.
        NextStop,
        PreviousStop,
        RowDown,
        RowUp,
        PageDown,
        PageUp,
        FirstRow,
        LastRow,
        /// What the right mouse button offers.
        OpenMenu,
        NextArea,
        PreviousArea,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextStop, Some("Rows")),
        KeyBinding::new("shift-tab", PreviousStop, Some("Rows")),
        KeyBinding::new("down", RowDown, Some("Rows || Arrows")),
        KeyBinding::new("up", RowUp, Some("Rows || Arrows")),
        KeyBinding::new("right", RowDown, Some("Arrows")),
        KeyBinding::new("left", RowUp, Some("Arrows")),
        KeyBinding::new("pagedown", PageDown, Some("Rows")),
        KeyBinding::new("pageup", PageUp, Some("Rows")),
        KeyBinding::new("home", FirstRow, Some("Rows")),
        KeyBinding::new("end", LastRow, Some("Rows")),
        KeyBinding::new("menu", OpenMenu, None),
        KeyBinding::new("shift-f10", OpenMenu, None),
        KeyBinding::new("f6", NextArea, None),
        KeyBinding::new("shift-f6", PreviousArea, None),
        // An open menu would stay open behind the focus.
        KeyBinding::new("tab", Cancel, Some("PopupMenu")),
        KeyBinding::new("shift-tab", Cancel, Some("PopupMenu")),
        // A popover takes these keys for itself and closes, before a button in it sees them.
        KeyBinding::new("enter", NoAction, Some("Buttons")),
        KeyBinding::new("space", NoAction, Some("Buttons")),
    ]);
}

type Menu = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// So much more than the control itself is scrolled into view. The next one is then on screen
/// already, and it is clear that the list goes on.
const PEEK: Pixels = px(28.);

/// Inside the edge, where no scroll area can cut it off.
fn ring() -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(0.), c(p().focus)).spread_radius(px(2.)).inset()]
}

/// Scrolls to what it is in when the focus gets there. `focused` is how it was in the last frame.
fn reveal(handle: &FocusHandle, focused: Rc<Cell<bool>>) -> impl IntoElement + use<> {
    let handle = handle.clone();
    canvas(
        move |bounds, window, cx| {
            let now = handle.contains_focused(window, cx);
            if now && !focused.replace(now) && window.last_input_was_keyboard() {
                window.request_autoscroll(bounds.dilate(PEEK));
            }
            focused.set(now);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Buttons and fields of the library in something that scrolls. `Press` does this by itself.
#[derive(IntoElement)]
pub struct Seen {
    id: ElementId,
    inside: Div,
}

impl Seen {
    pub fn new(id: impl Into<ElementId>, inside: Div) -> Self {
        Self { id: id.into(), inside }
    }
}

impl RenderOnce for Seen {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (handle, focused) = window
            .use_keyed_state((self.id, "seen"), cx, |_, cx| (cx.focus_handle(), Rc::default()))
            .read(cx)
            .clone();
        self.inside
            .relative()
            .track_focus(&handle)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .child(reveal(&handle, focused))
    }
}

type Act = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A real button that looks like whatever is put into it: an icon, a tab, a row of a list.
#[derive(IntoElement)]
pub struct Press {
    id: ElementId,
    button: Button,
    handle: Option<FocusHandle>,
    menu: Option<Menu>,
    hover: Option<Box<dyn FnOnce(StyleRefinement) -> StyleRefinement>>,
    act: Option<Act>,
    selected: bool,
    shy: bool,
    keys_only: bool,
}

/// What a button remembers between two frames.
struct Hold {
    handle: FocusHandle,
    focused: Rc<Cell<bool>>,
    /// Whether the mouse was on it when it was drawn.
    under_mouse: Rc<Cell<bool>>,
    menu: Option<(Entity<PopupMenu>, Subscription)>,
}

impl Press {
    /// `label` is what a screen reader says. It has to make sense without what is around it.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let id = id.into();
        let button = Button::new(id.clone())
            .accessibility_label(label)
            .justify_start()
            .line_height(px(21.))
            .cursor_pointer()
            .focus_visible(|style| style.shadow(ring()))
            // As with the buttons of the library, the mouse leaves the focus where it is.
            .on_any_mouse_down(|_, window, _| window.prevent_default());
        Self {
            id,
            button,
            handle: None,
            menu: None,
            hover: None,
            act: None,
            selected: false,
            shy: false,
            keys_only: false,
        }
    }

    /// Only an icon, which `label` explains under the mouse as well.
    pub fn icon(id: impl Into<ElementId>, name: &str, label: impl Into<SharedString>) -> Self {
        Self::icon_box(id, label).child(icon(name))
    }

    /// An icon button without its icon, for one that moves.
    pub fn icon_box(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        Self::new(id, label.clone())
            .size(px(28.))
            .flex_none()
            .justify_center()
            .rounded(px(6.))
            .hover(|style| style.bg(c(p().raised)))
            .tip(label)
    }

    /// Words in the middle of other things.
    pub fn quiet(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        Self::new(id, label.clone())
            .flex_none()
            .px(px(4.))
            .mx(px(-4.))
            .py(px(2.))
            .my(px(-2.))
            .rounded(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(c(p().text_muted))
            .hover(|style| style.text_color(c(p().text)))
            .child(label)
    }

    pub fn on_click(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.act = Some(Box::new(act));
        self
    }

    /// Instead of the look that it has under the mouse otherwise.
    pub fn hover(mut self, look: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static) -> Self {
        self.hover = Some(Box::new(look));
        self
    }

    pub fn tip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
    }

    pub fn track(mut self, handle: &FocusHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.button = self.button.role(role);
        self
    }

    /// Reached with the arrow keys instead, as in every list of code lines.
    pub fn tab_stop(mut self, stop: bool) -> Self {
        self.button = self.button.tab_stop(stop);
        self
    }

    /// The focus stays in the text field that this belongs to.
    pub fn leave_focus(mut self) -> Self {
        self.button = self.button.focusable(false);
        self
    }

    /// For the right mouse button, the menu key and Shift+F10.
    pub fn menu(
        mut self,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(build));
        self
    }

    /// Not there for the eye until the mouse is on `group`, or the focus gets here.
    pub fn shy(mut self, group: &'static str) -> Self {
        self.shy = true;
        let open = self.selected;
        self.opacity(if open { 1. } else { 0. })
            .group_hover(group, |style| style.opacity(1.))
            .focus(|style| style.opacity(1.))
    }

    /// Takes no room and cannot be seen until the focus gets here. For what the mouse has another
    /// way to.
    pub fn keys_only(mut self) -> Self {
        self.keys_only = true;
        self
    }
}

impl Selectable for Press {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        if selected { self.opacity(1.).bg(c(p().raised)) } else { self }
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl DropdownMenu for Press {}

impl Styled for Press {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}

impl ParentElement for Press {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.button.extend(elements);
    }
}

impl InteractiveElement for Press {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.interactivity()
    }
}

impl StatefulInteractiveElement for Press {}

impl RenderOnce for Press {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hold = window.use_keyed_state((self.id, "press"), cx, |_, cx| Hold {
            handle: cx.focus_handle(),
            focused: Rc::default(),
            under_mouse: Rc::default(),
            menu: None,
        });
        let handle = self.handle.unwrap_or_else(|| hold.read(cx).handle.clone());
        let (focused, under_mouse) = (hold.read(cx).focused.clone(), hold.read(cx).under_mouse.clone());
        let away = self.keys_only && !self.selected && !handle.is_focused(window);
        let act = self.act.map(|act| {
            let (shy, under_mouse) = (self.shy, under_mouse.clone());
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                // A finger has not been there before, so it was for what can be seen there.
                if !shy || under_mouse.get() || matches!(event, ClickEvent::Keyboard(_)) {
                    act(event, window, cx)
                }
            }
        });
        let button = self
            .button
            .track_focus(&handle)
            .when_some(act, |this, act| this.on_click(act))
            .when_some(self.hover, |this, look| this.hover(look))
            .when(away, |this| this.absolute().size(px(1.)).overflow_hidden().opacity(0.))
            .when(self.shy, |this| {
                let look = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
                    under_mouse.set(bounds.contains(&window.mouse_position()))
                };
                this.child(canvas(look, |_, _, _, _| {}).absolute().inset_0())
            })
            .child(reveal(&handle, focused));
        let Some(build) = self.menu else { return button.into_any_element() };
        let open = hold.read(cx).menu.as_ref().map(|(menu, _)| menu.clone());
        let by_key = {
            let (build, hold) = (build.clone(), hold.downgrade());
            move |_: &OpenMenu, window: &mut Window, cx: &mut App| {
                let menu = PopupMenu::build(window, cx, |menu, window, cx| {
                    build(menu, window, cx).action_context(handle.clone())
                });
                let closed = window.subscribe(&menu, cx, {
                    let hold = hold.clone();
                    move |_, _: &DismissEvent, window, cx| {
                        let _ = hold.update(cx, |hold, _| hold.menu = None);
                        window.refresh();
                    }
                });
                menu.focus_handle(cx).focus(window, cx);
                let _ = hold.update(cx, |hold, _| hold.menu = Some((menu, closed)));
                window.refresh();
            }
        };
        button
            .on_action(by_key)
            .children(open.map(|menu| {
                div().absolute().left(px(12.)).top(px(28.)).child(
                    deferred(anchored().snap_to_window_with_margin(px(8.)).child(menu)).with_priority(1),
                )
            }))
            .context_menu(move |menu, window, cx| build(menu, window, cx))
            .into_any_element()
    }
}

/// A part of the window. It takes the focus when the control that had it is gone, and shows that.
#[derive(Clone)]
pub struct Area {
    handle: FocusHandle,
    /// Go on to the first control inside as soon as it is on screen.
    enter: Rc<Cell<bool>>,
}

impl Area {
    pub fn new(cx: &mut App) -> Self {
        Self { handle: cx.focus_handle(), enter: Rc::default() }
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.handle.contains_focused(window, cx)
    }

    /// Focus the first control inside. It need not be there before the next frame.
    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        self.enter.set(true);
        self.handle.focus(window, cx);
        window.refresh();
    }

    pub fn wrap<T: InteractiveElement + ParentElement>(&self, inside: T) -> T {
        let area = self.clone();
        // A click on nothing in particular is no reason to leave a text field.
        let inside =
            inside.track_focus(&self.handle).on_any_mouse_down(|_, window, _| window.prevent_default());
        inside.child(
            canvas(
                move |_, window, cx| {
                    if area.enter.take() && area.handle.is_focused(window) {
                        window.defer(cx, {
                            let handle = area.handle.clone();
                            move |window, cx| {
                                window.focus_next(cx);
                                if !handle.contains_focused(window, cx) {
                                    handle.focus(window, cx);
                                }
                            }
                        });
                    }
                    area.handle.clone()
                },
                |bounds, handle, window, _| {
                    if handle.is_focused(window) && window.last_input_was_keyboard() {
                        window.paint_quad(quad(
                            bounds,
                            px(8.),
                            transparent_black(),
                            px(2.),
                            c(p().focus),
                            BorderStyle::Solid,
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    /// Around a list that is there as a whole: the arrow keys go from row to row.
    pub fn rows(&self, inside: Div) -> Div {
        let step = |forward: bool| {
            let area = self.clone();
            move |window: &mut Window, cx: &mut App| {
                if in_popup(window, cx) {
                    return cx.propagate();
                }
                let before = window.focused(cx);
                if forward {
                    window.focus_next(cx)
                } else {
                    window.focus_prev(cx)
                }
                if (!area.has_focus(window, cx) || area.is_focused(window))
                    && let Some(before) = before
                {
                    before.focus(window, cx);
                }
            }
        };
        let (down, up) = (step(true), step(false));
        self.wrap(
            inside
                .key_context("Rows")
                .on_action(move |_: &RowDown, window, cx| down(window, cx))
                .on_action(move |_: &RowUp, window, cx| up(window, cx)),
        )
    }

    /// The same for what lies on top of everything else: Tab stays inside.
    pub fn trap(&self, mut inside: Stateful<Div>) -> impl IntoElement + use<> {
        let id = inside.interactivity().element_id.clone().unwrap_or_else(|| "trap".into());
        self.wrap(inside).focus_trap((id, "trap"), &self.handle)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.handle.focus(window, cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.handle.is_focused(window)
    }
}

/// Whether the focus is in something that a row has opened. It has its own order.
fn in_popup(window: &Window, cx: &App) -> bool {
    gpui_kit::base::active_focus_trap(window, cx).is_some()
        || window.context_stack().iter().any(|context| context.contains("PopupMenu"))
}

type Stops = Rc<dyn Fn(usize, &App) -> bool>;

/// Only the rows on screen are built, so there is nothing to focus behind the last one. This
/// scrolls on to the next row that has a control, and leaves the list after the last of all.
#[derive(Clone)]
pub struct Walk {
    pub area: Area,
    list: ListState,
    stops: Stops,
    /// In the row that is waited for, before its first or after its last control.
    mark: FocusHandle,
    pending: Rc<Cell<Option<(usize, bool, Instant)>>>,
}

impl Walk {
    /// `stops` says whether there is a control in a row.
    pub fn new(list: &ListState, stops: impl Fn(usize, &App) -> bool + 'static, cx: &mut App) -> Self {
        Self {
            area: Area::new(cx),
            list: list.clone(),
            stops: Rc::new(stops),
            mark: cx.focus_handle(),
            pending: Rc::default(),
        }
    }

    /// The first and the last row on screen.
    pub fn visible(&self) -> (usize, usize) {
        let first = self.list.logical_scroll_top().item_ix;
        let end = self.list.viewport_bounds().bottom();
        // A row that has just changed has no height yet, and the ones below it do. No screen has
        // room for this many.
        let below = (first + 1..self.list.item_count()).take(500);
        let drawn = below
            .filter_map(|index| Some((index, self.list.bounds_for_item(index)?)))
            .take_while(|(_, row)| row.top() < end);
        (first, drawn.last().map_or(first, |(index, _)| index))
    }

    /// The nearest row with a control, not counting `from` itself.
    pub fn next_stop(&self, from: usize, forward: bool, cx: &App) -> Option<usize> {
        if forward {
            (from + 1..self.list.item_count()).find(|index| (self.stops)(*index, cx))
        } else {
            (0..from.min(self.list.item_count())).rev().find(|index| (self.stops)(*index, cx))
        }
    }

    /// Scroll to a row and focus its first control, or its last one on the way back.
    pub fn go(&self, index: usize, forward: bool, window: &mut Window) {
        self.pending.set(Some((index, forward, Instant::now())));
        let (first, last) = self.visible();
        if index + 1 == first || index == last + 1 {
            self.list.scroll_to_reveal_item(index);
        } else if index < first || index > last {
            self.list.scroll_to(ListOffset { item_ix: index, offset_in_item: px(0.) });
        }
        window.refresh();
    }

    /// The row that `go` is on its way to.
    pub fn target(&self) -> Option<usize> {
        self.pending.get().filter(|(.., since)| since.elapsed() < Duration::from_secs(1)).map(|(row, ..)| row)
    }

    /// To the next control. Behind the last one it leaves the list, if it may.
    pub fn step(&self, forward: bool, leave: bool, window: &mut Window, cx: &mut App) {
        let before = window.focused(cx);
        if forward {
            window.focus_next(cx)
        } else {
            window.focus_prev(cx)
        }
        if self.area.has_focus(window, cx) && !self.area.is_focused(window) {
            return;
        }
        let (first, last) = self.visible();
        if let Some(index) = self.next_stop(if forward { last } else { first }, forward, cx) {
            if let Some(before) = before {
                before.focus(window, cx);
            }
            self.go(index, forward, window);
        } else if !leave && let Some(before) = before {
            before.focus(window, cx);
        }
    }

    fn arrive(&self, window: &mut Window, cx: &mut App) {
        let Some((index, forward, since)) = self.pending.take() else { return };
        if since.elapsed() > Duration::from_secs(1) {
            return;
        }
        let before = window.focused(cx);
        self.mark.focus(window, cx);
        if forward {
            window.focus_next(cx)
        } else {
            window.focus_prev(cx)
        }
        if self.area.has_focus(window, cx) && !self.area.is_focused(window) {
            return;
        }
        // Nothing in that row after all.
        match self.next_stop(index, forward, cx) {
            Some(index) => {
                before.unwrap_or_else(|| self.area.handle.clone()).focus(window, cx);
                self.go(index, forward, window);
            }
            None => self.area.focus(window, cx),
        }
    }

    /// Around every row of the list.
    pub fn row(&self, index: usize, row: AnyElement) -> AnyElement {
        let Some((_, forward, _)) = self.pending.get().filter(|(wanted, ..)| *wanted == index) else {
            return row;
        };
        let walk = self.clone();
        let mark = || div().absolute().size(px(1.)).track_focus(&self.mark);
        div()
            .w_full()
            .when(forward, |this| this.child(mark()))
            .child(row)
            .when(!forward, |this| this.child(mark()))
            .child(
                canvas(
                    move |_, window, cx| window.defer(cx, move |window, cx| walk.arrive(window, cx)),
                    |_, _, _, _| {},
                )
                .absolute(),
            )
            .into_any_element()
    }

    /// Around the list itself. With `arrows` the arrow keys go from row to row, otherwise they
    /// scroll, because the rows are texts to read.
    pub fn wrap(&self, arrows: bool, inside: Div) -> Div {
        let on = |act: fn(&Walk, &mut Window, &mut App)| {
            let walk = self.clone();
            move |window: &mut Window, cx: &mut App| {
                if in_popup(window, cx) { cx.propagate() } else { act(&walk, window, cx) }
            }
        };
        let (next, previous) =
            (on(|walk, w, cx| walk.step(true, true, w, cx)), on(|walk, w, cx| walk.step(false, true, w, cx)));
        let (down, up) = if arrows {
            (
                on(|walk, w, cx| walk.step(true, false, w, cx)),
                on(|walk, w, cx| walk.step(false, false, w, cx)),
            )
        } else {
            (on(|walk, w, _| walk.scroll(px(60.), w)), on(|walk, w, _| walk.scroll(px(-60.), w)))
        };
        let page_down = on(|walk, w, _| walk.scroll(walk.list.viewport_bounds().size.height * 0.85, w));
        let page_up = on(|walk, w, _| walk.scroll(walk.list.viewport_bounds().size.height * -0.85, w));
        let first = on(|walk, w, cx| walk.edge(true, w, cx));
        let last = on(|walk, w, cx| walk.edge(false, w, cx));
        self.area.wrap(
            inside
                .key_context("Rows")
                .on_action(move |_: &NextStop, window, cx| next(window, cx))
                .on_action(move |_: &PreviousStop, window, cx| previous(window, cx))
                .on_action(move |_: &RowDown, window, cx| down(window, cx))
                .on_action(move |_: &RowUp, window, cx| up(window, cx))
                .on_action(move |_: &PageDown, window, cx| page_down(window, cx))
                .on_action(move |_: &PageUp, window, cx| page_up(window, cx))
                .on_action(move |_: &FirstRow, window, cx| first(window, cx))
                .on_action(move |_: &LastRow, window, cx| last(window, cx)),
        )
    }

    fn scroll(&self, by: Pixels, window: &mut Window) {
        // Nothing stops the list itself from going past its end.
        let at = -self.list.scroll_px_offset_for_scrollbar().y;
        let room = self.list.max_offset_for_scrollbar().y - at;
        self.list.scroll_by(if by > room { room.max(px(0.)) } else { by });
        window.refresh();
    }

    fn edge(&self, first: bool, window: &mut Window, cx: &mut App) {
        let count = self.list.item_count();
        let row = if first {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            (0..count).find(|index| (self.stops)(*index, cx))
        } else {
            self.list.scroll_to_end();
            (0..count).rev().find(|index| (self.stops)(*index, cx))
        };
        if let Some(row) = row {
            self.pending.set(Some((row, first, Instant::now())));
        }
        window.refresh();
    }
}

/// A part that scrolls. A control inside that gets the focus is scrolled into view.
#[derive(IntoElement)]
pub struct Scroller {
    id: ElementId,
    base: Stateful<Div>,
    handle: Option<ScrollHandle>,
    children: Vec<AnyElement>,
}

impl Scroller {
    /// Up and down.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self { base: div().id(id.clone()).overflow_y_scroll(), id, handle: None, children: Vec::new() }
    }

    /// From left to right.
    pub fn row(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        let base = div().id(id.clone()).flex().items_center().overflow_x_scroll();
        Self { base, id, handle: None, children: Vec::new() }
    }

    pub fn track(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl Styled for Scroller {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Scroller {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl InteractiveElement for Scroller {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl RenderOnce for Scroller {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.handle.unwrap_or_else(|| {
            window.use_keyed_state((self.id, "scroll"), cx, |_, _| ScrollHandle::new()).read(cx).clone()
        });
        let scroll = handle.clone();
        self.base
            .track_scroll(&handle)
            // Whatever was asked for before is not in here.
            .child(canvas(|_, window, _| _ = window.take_autoscroll(), |_, _, _, _| {}).absolute())
            .children(self.children)
            .child(
                canvas(
                    move |_, window, cx| {
                        let Some(wanted) = window.take_autoscroll() else { return };
                        let (view, before) = (scroll.bounds(), scroll.offset());
                        let limit = scroll.max_offset();
                        let move_by = |start: Pixels, end: Pixels, from: Pixels, to: Pixels| {
                            if start < from { from - start } else { (to - end).min(px(0.)) }
                        };
                        let after = point(
                            (before.x + move_by(wanted.left(), wanted.right(), view.left(), view.right()))
                                .clamp(-limit.x, px(0.)),
                            (before.y + move_by(wanted.top(), wanted.bottom(), view.top(), view.bottom()))
                                .clamp(-limit.y, px(0.)),
                        );
                        if after != before {
                            scroll.set_offset(after);
                            window.defer(cx, |window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute(),
            )
    }
}

#[cfg(test)]
pub mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::component::switch::Switch;
    use gpui_kit::prelude::*;
    use gpui_kit::{
        Context, Entity, FocusHandle, KeyUpEvent, Keystroke, ListAlignment, ListState, Modifiers,
        ScrollHandle, TestAppContext, VisualTestContext, Window, div, list, point, px,
    };

    use super::{Area, NextArea, Press, Scroller, Seen, Walk, bind_keys};

    /// A button, a list of 200 rows with a control in every third one, and a button.
    struct Long {
        list: ListState,
        walk: Walk,
        before: FocusHandle,
        after: FocusHandle,
        rows: Vec<FocusHandle>,
        pressed: Vec<usize>,
    }

    const ROWS: usize = 200;

    impl Long {
        fn new(cx: &mut Context<Self>) -> Self {
            let list = ListState::new(ROWS, ListAlignment::Top, px(50.));
            Self {
                walk: Walk::new(&list, |index, _| index % 3 == 1, cx),
                list,
                before: cx.focus_handle(),
                after: cx.focus_handle(),
                rows: (0..ROWS).map(|_| cx.focus_handle()).collect(),
                pressed: Vec::new(),
            }
        }

        /// The row with the focus, or -1 before and `ROWS` after the list.
        fn at(&self, window: &Window) -> Option<isize> {
            if self.before.is_focused(window) {
                return Some(-1);
            }
            if self.after.is_focused(window) {
                return Some(ROWS as isize);
            }
            self.rows.iter().position(|row| row.is_focused(window)).map(|row| row as isize)
        }

        fn on_screen(&self, index: usize) -> bool {
            let (view, row) = (self.list.viewport_bounds(), self.list.bounds_for_item(index));
            row.is_some_and(|row| row.top() >= view.top() && row.bottom() <= view.bottom())
        }
    }

    impl Render for Long {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let row = cx.processor(|this: &mut Self, index: usize, _, cx| {
                let inside = if index % 3 == 1 {
                    Press::new(("row", index), format!("Row {index}"))
                        .track(&this.rows[index])
                        .w_full()
                        .h(px(40.))
                        .on_click(cx.listener(move |this, _, _, _| this.pressed.push(index)))
                        .into_any_element()
                } else {
                    div().h(px(40.)).into_any_element()
                };
                this.walk.row(index, inside)
            });
            let rows = list(self.list.clone(), row).size_full();
            div()
                .w(px(300.))
                .flex()
                .flex_col()
                .child(Press::new("before", "Before").track(&self.before).h(px(20.)))
                .child(self.walk.wrap(true, div().w_full().h(px(300.)).child(rows)))
                .child(Press::new("after", "After").track(&self.after).h(px(20.)))
        }
    }

    /// A window as the app has it, because its root is what moves the focus with Tab.
    pub fn open<V: Render>(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        let mut inside = None;
        let (_, window) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| build(window, cx));
            inside = Some(view.clone());
            Root::new(view, window, cx)
        });
        (inside.unwrap(), window)
    }

    /// Presses keys one after the other and lets go of each, which is when a button answers.
    pub fn press(window: &mut VisualTestContext, keys: &str) {
        for key in keys.split(' ') {
            window.simulate_keystrokes(key);
            window.simulate_event(KeyUpEvent { keystroke: Keystroke::parse(key).unwrap() });
            window.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn tab_goes_through_a_list_of_which_only_a_part_is_built(cx: &mut TestAppContext) {
        let (view, window) = open(cx, |_, cx| Long::new(cx));
        window.update(|window, cx| view.read(cx).before.clone().focus(window, cx));
        let stops: Vec<isize> = (0..ROWS as isize).filter(|row| row % 3 == 1).collect();
        for (key, forward) in [("tab", true), ("shift-tab", false)] {
            let mut expected = stops.clone();
            expected.push(ROWS as isize);
            if !forward {
                expected = std::iter::once(-1).chain(stops.iter().copied()).rev().collect();
            }
            for row in expected {
                window.simulate_keystrokes(key);
                window.run_until_parked();
                let (at, seen) = window.update(|window, cx| {
                    let view = view.read(cx);
                    (view.at(window), !stops.contains(&row) || view.on_screen(row as usize))
                });
                assert_eq!(at, Some(row), "{key}");
                assert!(seen, "{key} went to {row}, which cannot be seen");
            }
        }
        for (key, row) in [("tab", 1), ("end", 199), ("home", 1), ("down", 4), ("up", 1)] {
            window.simulate_keystrokes(key);
            window.run_until_parked();
            assert_eq!(window.update(|window, cx| view.read(cx).at(window)), Some(row), "{key}");
        }
        press(window, "up");
        assert_eq!(window.update(|window, cx| view.read(cx).at(window)), Some(1), "up leaves the list");
        press(window, "enter down space");
        view.read_with(window, |view, _| assert_eq!(view.pressed, [1, 4]));
    }

    #[gpui_kit::test]
    fn a_click_leaves_the_focus_where_it_is(cx: &mut TestAppContext) {
        let (view, window) = open(cx, |_, cx| Long::new(cx));
        window.update(|window, cx| view.read(cx).after.clone().focus(window, cx));
        window.run_until_parked();
        // The second row, and then the first one, where nothing is.
        for y in [80., 40.] {
            window.simulate_click(point(px(50.), px(y)), Modifiers::default());
            window.run_until_parked();
            assert_eq!(window.update(|window, cx| view.read(cx).at(window)), Some(ROWS as isize));
        }
        view.read_with(window, |view, _| assert_eq!(view.pressed, [1]));
    }

    struct Short(ScrollHandle);

    impl Render for Short {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = (0..40usize)
                .map(|row| Seen::new(row, div().h(px(30.)).flex_none().child(Switch::new(("switch", row)))));
            Scroller::new("rows").track(&self.0).flex().flex_col().h(px(300.)).children(rows)
        }
    }

    #[gpui_kit::test]
    fn a_control_of_the_library_is_scrolled_into_view(cx: &mut TestAppContext) {
        let (view, window) = open(cx, |_, _| Short(ScrollHandle::new()));
        window.update(|window, cx| window.focus_next(cx));
        press(window, &["tab"; 19].join(" "));
        let offset = view.read_with(window, |view, _| f32::from(view.0.offset().y));
        // Number 20 ends at 600, and a part of the next one is to be seen.
        assert!((-360. ..=-300.).contains(&offset), "{offset}");
    }

    struct Parts {
        outside: FocusHandle,
        inside: [FocusHandle; 2],
        box_: Area,
        open: bool,
        menu: FocusHandle,
    }

    impl Render for Parts {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(Press::new("outside", "Outside").track(&self.outside))
                .child(Press::new("field", "Of a text field").leave_focus())
                .child(
                    Press::new("menu", "With a menu")
                        .track(&self.menu)
                        .menu(|menu, _, _| menu.label("Here").menu("Next", Box::new(NextArea))),
                )
                .children(self.open.then(|| {
                    let inside = div()
                        .id("box")
                        .child(Press::new("one", "One").track(&self.inside[0]))
                        .child(Press::new("two", "Two").track(&self.inside[1]));
                    self.box_.trap(inside)
                }))
        }
    }

    fn parts(cx: &mut TestAppContext, open: bool) -> (Entity<Parts>, &mut VisualTestContext) {
        self::open(cx, move |_, cx| Parts {
            outside: cx.focus_handle(),
            inside: [cx.focus_handle(), cx.focus_handle()],
            box_: Area::new(cx),
            open,
            menu: cx.focus_handle(),
        })
    }

    #[gpui_kit::test]
    fn tab_stays_in_what_lies_on_top(cx: &mut TestAppContext) {
        let (view, window) = parts(cx, true);
        window.update(|window, cx| view.read(cx).box_.clone().enter(window, cx));
        window.run_until_parked();
        let mut seen = Vec::new();
        for key in ["", "tab", "tab", "tab", "shift-tab", "shift-tab"] {
            if !key.is_empty() {
                window.simulate_keystrokes(key);
                window.run_until_parked();
            }
            seen.push(window.update(|window, cx| {
                view.read(cx).inside.iter().position(|handle| handle.is_focused(window))
            }));
        }
        assert_eq!(seen, [Some(0), Some(1), Some(0), Some(1), Some(0), Some(1)]);
    }

    #[gpui_kit::test]
    fn the_menu_of_the_right_mouse_button_opens_with_a_key(cx: &mut TestAppContext) {
        let (view, window) = parts(cx, false);
        window.update(|window, cx| view.read(cx).outside.clone().focus(window, cx));
        // The one that leaves the focus where it is has no place in the order.
        window.simulate_keystrokes("tab");
        window.run_until_parked();
        let on_button = |window: &mut VisualTestContext| {
            window.run_until_parked();
            window.update(|window, cx| view.read(cx).menu.is_focused(window))
        };
        assert!(on_button(window));
        for (open, close) in [("shift-f10", "escape"), ("menu", "escape"), ("shift-f10", "tab")] {
            window.simulate_keystrokes(open);
            assert!(!on_button(window), "{open} opens nothing");
            window.simulate_keystrokes(close);
            assert!(on_button(window), "{close} does not go back");
        }
    }
}
