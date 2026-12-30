use gpui::{App, Div, Entity, Hsla, Window, WindowControlArea, div, img, prelude::*, px, rgb};
use gpui_component::{
    ActiveTheme, Icon,
    input::{Input, InputState},
};
use gpui_kit_assets::IconName;

use crate::{appearance::Palette, preferences::Locale};

pub fn render(
    search: Option<(&Entity<InputState>, &'static str)>,
    palette: Palette,
    locale: Locale,
    window: &Window,
    cx: &App,
) -> Div {
    let font_growth = (cx.theme().font_size - px(13.)).max(px(0.));
    let height = px(48.) + font_growth;
    let width = window.viewport_size().width;
    let search_width = (width * 0.3)
        .clamp(px(268.), px(480.))
        .min(width - px(304.));
    let (size_icon, size_label) = if window.is_maximized() {
        (IconName::WindowRestore, locale.text("还原", "Restore"))
    } else {
        (IconName::WindowMaximize, locale.text("最大化", "Maximize"))
    };

    div()
        .relative()
        .h(height)
        .w_full()
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .inset_0()
                .window_control_area(WindowControlArea::Drag)
                .flex()
                .items_center()
                .pl(px(16.))
                .gap(px(10.))
                .text_size(cx.theme().font_size + px(1.))
                .child(img(crate::APP_LOGO).size(px(26.)).flex_shrink_0())
                .child(crate::APP_NAME),
        )
        .when_some(search, |bar, (input, label)| {
            let filled = !input.read(cx).value().is_empty();
            bar.child(
                div()
                    .absolute()
                    .left((width - search_width) / 2.)
                    .top(px(8.))
                    .w(search_width)
                    .h(px(32.) + font_growth)
                    // Keep the input's hitbox out of the native drag area.
                    .occlude()
                    .child(
                        Input::new(input)
                            .id("device-search")
                            .aria_label(label)
                            .cleanable(true)
                            .size_full()
                            .rounded(px(4.))
                            .bg(palette.control)
                            .text_size(cx.theme().font_size)
                            .prefix(Icon::new(IconName::Search).size(px(15.)).text_color(
                                if filled {
                                    palette.accent
                                } else {
                                    palette.muted
                                },
                            ))
                            .when(filled, |field| {
                                field.border_color(palette.accent.opacity(0.55))
                            })
                            .when(
                                !filled && search_width >= px(375.) + font_growth * 18.,
                                |field| {
                                    field.suffix(
                                        div()
                                            .px(px(4.))
                                            .rounded(px(3.))
                                            .border_1()
                                            .border_color(palette.border)
                                            .text_size(cx.theme().font_size - px(2.))
                                            .text_color(palette.muted)
                                            .child("Ctrl+F"),
                                    )
                                },
                            ),
                    ),
            )
        })
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .flex()
                .occlude()
                .child(control(
                    IconName::WindowMinimize,
                    WindowControlArea::Min,
                    locale.text("最小化", "Minimize"),
                    palette.hover,
                ))
                .child(control(
                    size_icon,
                    WindowControlArea::Max,
                    size_label,
                    palette.hover,
                ))
                .child(control(
                    IconName::WindowClose,
                    WindowControlArea::Close,
                    locale.text("关闭", "Close"),
                    rgb(0xc42b1c).into(),
                )),
        )
}

fn control(
    icon: IconName,
    area: WindowControlArea,
    label: &'static str,
    hover: Hsla,
) -> impl IntoElement {
    div()
        .id(label)
        .role(gpui::Role::Button)
        .aria_label(label)
        .window_control_area(area)
        .w(px(46.))
        .h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |style| {
            let style = style.bg(hover);
            if matches!(area, WindowControlArea::Close) {
                style.text_color(rgb(0xffffff))
            } else {
                style
            }
        })
        .child(Icon::new(icon).size(px(13.)))
}
