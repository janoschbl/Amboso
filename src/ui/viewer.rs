use super::icon_button;
use crate::i18n::t;
use gpui_kit::*;

pub enum Picture {
    Remote(Resource),
    Preview(std::sync::Arc<RenderImage>),
}

pub struct Viewer {
    resource: Picture,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    zoom: f32,
    offset: Point<Pixels>,
    drag: Option<Point<Pixels>>,
}

impl EventEmitter<DismissEvent> for Viewer {}

impl Viewer {
    pub fn new(url: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::from_picture(Picture::Remote(Resource::Uri(url.to_owned().into())), window, cx)
    }

    pub fn from_picture(resource: Picture, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { resource, focus, previous, zoom: 1., offset: Point::default(), drag: None }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = &self.previous {
            focus.focus(window, cx);
        }
        cx.emit(DismissEvent);
    }

    fn scale(&mut self, factor: f32, anchor: Point<Pixels>) {
        let zoom = (self.zoom * factor).clamp(1., 16.);
        self.offset = anchor + (self.offset - anchor) * (zoom / self.zoom);
        self.zoom = zoom;
        if zoom == 1. {
            self.offset = Point::default();
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let center = point(viewport.width / 2., viewport.height / 2.);
        let loaded = match &self.resource {
            Picture::Remote(resource) => window.use_asset::<ImgResourceLoader>(resource, cx),
            Picture::Preview(image) => Some(Ok(image.clone())),
        };
        let content = match loaded {
            Some(Ok(image)) => {
                let native = image.size(0).map(|v| v.0 as f32);
                let fit = 0.8775
                    * (f32::from(viewport.width) / native.width)
                        .min(f32::from(viewport.height) / native.height);
                let size = native.map(|v| px(v * fit * self.zoom));
                let limit = point(
                    ((size.width - viewport.width) / 2.).max(px(0.)),
                    ((size.height - viewport.height) / 2.).max(px(0.)),
                );
                self.offset.x = self.offset.x.clamp(-limit.x, limit.x);
                self.offset.y = self.offset.y.clamp(-limit.y, limit.y);
                div()
                    .id("picture")
                    .absolute()
                    .left(center.x + self.offset.x - size.width / 2.)
                    .top(center.y + self.offset.y - size.height / 2.)
                    .w(size.width)
                    .h(size.height)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if e.click_count == 2 {
                                this.scale(if this.zoom == 1. { 2. } else { 0. }, Point::default());
                                cx.notify();
                            }
                            this.drag = Some(e.position);
                        }),
                    )
                    .child(img(image).size_full().rounded(px(14.)))
                    .into_any_element()
            }
            Some(Err(_)) => {
                div().child(t("Bild konnte nicht geladen werden", "Could not load image")).into_any_element()
            }
            None => div().child(t("Lädt…", "Loading…")).into_any_element(),
        };
        div()
            .id("viewer")
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .occlude()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x080a0ec9))
            .text_color(white())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => return this.close(window, cx),
                    "+" | "=" => this.scale(1.25, Point::default()),
                    "-" => this.scale(0.8, Point::default()),
                    "0" => this.scale(0., Point::default()),
                    _ => return,
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && this.zoom > 1.
                    && let Some(last) = this.drag.replace(e.position)
                {
                    this.offset += e.position - last;
                    cx.notify();
                }
            }))
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                cx.stop_propagation();
                let delta = f32::from(e.delta.pixel_delta(px(36.)).y);
                this.scale((delta * 0.005).exp(), e.position - center);
                cx.notify();
            }))
            .child(content)
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .right(px(12.))
                    .rounded_full()
                    .bg(rgba(0x20232bdf))
                    .child(icon_button("close-picture", "x", t("Schließen", "Close"))),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::text::{TextView, TextViewState};
    use gpui_kit::{
        AppContext, Context, Entity, IntoElement, Modifiers, ParentElement, Render, SharedString, Styled,
        TestAppContext, Window, div, http_client, point, px,
    };
    use std::sync::{Arc, Mutex};

    struct Table {
        text: Entity<TextViewState>,
        clicked: Arc<Mutex<Option<SharedString>>>,
    }

    impl Render for Table {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicked = self.clicked.clone();
            div().w(px(700.)).child(TextView::new(&self.text).selectable(true).on_link_click(
                move |url, _, _, _| {
                    *clicked.lock().unwrap() = Some(url.clone());
                },
            ))
        }
    }

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_http_client(http_client::FakeHttpClient::create(|_| async {
                Ok(http_client::Response::builder()
                    .header("Content-Type", "image/svg+xml")
                    .body(http_client::AsyncBody::from(include_bytes!("../../assets/app.svg").to_vec()))?)
            }));
        });
    }

    #[gpui_kit::test]
    fn zoom_and_dismiss(cx: &mut TestAppContext) {
        use super::Viewer;
        use gpui_kit::{DismissEvent, ScrollDelta, ScrollWheelEvent};
        setup(cx);
        let (viewer, cx) =
            cx.add_window_view(|window, cx| Viewer::new("https://g/attachments/a", window, cx));
        let closed = Arc::new(Mutex::new(0));
        let count = closed.clone();
        let center = cx.update(|window, cx| {
            cx.subscribe(&viewer, move |_, _: &DismissEvent, _| *count.lock().unwrap() += 1).detach();
            let _ = window.draw(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });
        cx.run_until_parked();
        // The square fixture should cover about 88% of the shorter axis.
        let near_edge = point(center.x, center.y - center.x.min(center.y) * 0.87);
        cx.simulate_click(near_edge, Modifiers::default());
        assert_eq!(*closed.lock().unwrap(), 0);
        cx.simulate_event(ScrollWheelEvent {
            position: center,
            delta: ScrollDelta::Lines(point(0., 2.)),
            ..Default::default()
        });
        assert!(viewer.read_with(cx, |viewer, _| viewer.zoom > 1.));
        cx.simulate_keystrokes("0");
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.zoom), 1.);
        cx.simulate_click(point(px(5.), px(5.)), Modifiers::default());
        assert_eq!(*closed.lock().unwrap(), 1);
        cx.simulate_keystrokes("escape");
        assert_eq!(*closed.lock().unwrap(), 2);
    }

    #[gpui_kit::test]
    fn preview_pasted_png_before_upload(cx: &mut TestAppContext) {
        use gpui_kit::{Image, ImageFormat};
        setup(cx);
        let image =
            Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app.png").to_vec()));
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let decoded = image.to_image_data(cx.svg_renderer()).unwrap();
            super::Viewer::from_picture(super::Picture::Preview(decoded), window, cx)
        });
        cx.run_until_parked();
        let center = cx.update(|window, cx| {
            let _ = window.draw(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });
        cx.simulate_click(center, Modifiers::default());
        cx.simulate_keystrokes("escape");
    }

    #[gpui_kit::test]
    fn click_html_screenshot_in_table(cx: &mut TestAppContext) {
        setup(cx);
        let clicked = Arc::new(Mutex::new(None));
        let result = clicked.clone();
        let source = crate::markdown::prepare(
            "| Before | After |\n| --- | --- |\n| <img src=\"https://g/attachments/a\" width=\"300\" alt=\"Before\"> | After |",
            "https://g",
            "o/r",
        );
        let (_, cx) = cx.add_window_view(move |_, cx| Table {
            text: cx.new(|cx| TextViewState::markdown(&source, cx)),
            clicked,
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx.simulate_click(point(px(60.), px(85.)), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(result.lock().unwrap().as_deref(), Some("amboso-image:https://g/attachments/a"));
    }
}
