use gpui::{App, ClipboardItem, Div, Entity, Hsla, Stateful, div, prelude::*, px, rgb};
use gpui_component::{
    ActiveTheme, Sizable, Size, Theme, WindowExt,
    notification::Notification,
    table::{DataTable, TableDelegate, TableState},
};

use crate::preferences::Locale;

pub enum AddressKind {
    Ip,
    Mac,
}

pub fn copy_address_on_double_click(
    cell: Stateful<Div>,
    address: String,
    kind: AddressKind,
    locale: Locale,
) -> Stateful<Div> {
    struct AddressCopied;
    let message = match kind {
        AddressKind::Ip => locale.text("IP 地址已复制到粘贴板", "IP address copied to clipboard"),
        AddressKind::Mac => {
            locale.text("MAC 地址已复制到粘贴板", "MAC address copied to clipboard")
        }
    };
    cell.on_click(move |event, window, cx| {
        if event.click_count() == 2 {
            cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
            window.push_notification(Notification::success(message).id::<AddressCopied>(), cx);
        }
    })
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Hsla,
    pub card: Hsla,
    pub control: Hsla,
    pub selected: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub flyout: Hsla,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let color = |light, night| Hsla::from(rgb(if dark { night } else { light }));
        Self {
            background: color(0xf0f0f0, 0x202020),
            card: color(0xf6f6f6, 0x262626),
            control: color(0xfafafa, 0x323232),
            selected: color(0xffffff, 0x494949),
            hover: color(0xe8e8e8, 0x2c2c2c),
            border: color(0xe3e3e3, 0x373737),
            text: color(0x1b1c22, 0xf1f2f6),
            muted: color(0x5b5f6d, 0xa9adbb),
            accent: color(0x0067c0, 0x4cc2ff),
            accent_text: color(0xffffff, 0x00213b),
            flyout: color(0xfafafc, 0x282930),
        }
    }

    pub fn apply(self, theme: &mut Theme) {
        let colors = &mut theme.colors;
        colors.background = self.background;
        colors.foreground = self.text;
        colors.muted_foreground = self.muted;
        colors.group_box = self.card;
        colors.border = self.border;
        colors.input = self.border;
        colors.primary = self.accent;
        colors.primary_foreground = self.accent_text;
        colors.secondary = self.control;
        colors.secondary_foreground = self.text;
        colors.secondary_hover = self.hover;
        colors.popover = self.flyout;
        colors.popover_foreground = self.text;
        colors.ring = self.accent;
        colors.table = self.card;
        colors.table_head = self.card;
        colors.table_head_foreground = self.muted;
        colors.table_row_border = self.border.opacity(0.55);
        colors.table_hover = self.hover;
        colors.table_active = self.accent.opacity(0.10);
        colors.table_active_border = self.accent.opacity(0.52);
    }
}

pub fn device_table<D: TableDelegate>(
    table: &Entity<TableState<D>>,
    label: &'static str,
    count: String,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let palette = Palette::new(theme.is_dark());
    let growth = (theme.font_size - px(13.)).max(px(0.));
    let row_size = if growth == px(0.) {
        Size::Small
    } else {
        Size::Size(px(30.) + growth)
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.card)
        .overflow_hidden()
        .child(
            div().flex_1().min_h_0().child(
                DataTable::new(table)
                    .with_size(row_size)
                    .header_row_height(px(34.) + growth)
                    .bordered(false)
                    .accessibility_label(label)
                    .scrollbar_visible(true, true),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .px(px(12.))
                .py(px(3.))
                .border_t_1()
                .border_color(palette.border)
                .text_size(theme.font_size - px(1.))
                .text_color(palette.muted)
                .child(count),
        )
}
