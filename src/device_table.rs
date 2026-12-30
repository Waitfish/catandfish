use std::{cmp::Ordering, collections::BTreeMap, net::Ipv4Addr};

use gpui::{App, Context, IntoElement, Pixels, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, SelectionKey,
    table::{Column, ColumnSort, TableDelegate, TableState},
    tooltip::Tooltip,
};

use crate::{
    appearance::{AddressKind, copy_address_on_double_click},
    discovery::{Device, Field},
    preferences::Locale,
};

const COLUMNS: [(&str, &str, &str, f32); 8] = [
    ("ip", "IPv4 地址", "IPv4 address", 130.),
    ("mac", "MAC 地址", "MAC address", 150.),
    ("vendor", "厂商", "Vendor", 150.),
    ("kind", "类型", "Type", 110.),
    ("name", "设备名称", "Device name", 174.),
    ("hostname", "主机名", "Hostname", 154.),
    ("ports", "开放端口", "Open ports", 135.),
    ("sources", "发现方式", "Discovery", 210.),
];

fn field(column: usize) -> Option<Field> {
    match column {
        2 => Some(Field::Vendor),
        3 => Some(Field::Kind),
        4 => Some(Field::Name),
        5 => Some(Field::Hostname),
        _ => None,
    }
}

#[derive(Default)]
pub struct Devices {
    locale: Locale,
    rows: BTreeMap<(Ipv4Addr, u32), Device>,
    visible: Vec<(Ipv4Addr, u32)>,
    query: String,
    sort: (usize, ColumnSort),
    widths: [Option<Pixels>; COLUMNS.len()],
}

impl Devices {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            ..Default::default()
        }
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    pub fn iter(&self) -> impl Iterator<Item = &Device> {
        self.visible.iter().map(|key| &self.rows[key])
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.visible.len(), self.rows.len())
    }

    fn compare(locale: Locale, column: usize, a: &Device, b: &Device) -> Ordering {
        if let Some(field) = field(column) {
            let key = |device: &Device| device.value(field, locale).map(str::to_lowercase);
            return key(a).cmp(&key(b));
        }
        match column {
            1 => a.mac.cmp(&b.mac),
            6 => a.open_ports.cmp(&b.open_ports),
            7 => a.source(locale).cmp(&b.source(locale)),
            _ => a.address.cmp(&b.address),
        }
    }

    fn matches(locale: Locale, device: &Device, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let mut text = format!(
            "{} {} {} {}",
            device.address,
            device.mac_text(),
            device.source(locale),
            device.ports_text()
        );
        for field in [Field::Vendor, Field::Kind, Field::Name, Field::Hostname] {
            for (_, value) in device.fields(field, locale) {
                text.push(' ');
                text.push_str(value);
            }
        }
        let text = text.to_lowercase();
        query.split_whitespace().all(|term| {
            if let Some(port) = term.strip_prefix("port:") {
                port.parse::<u16>()
                    .is_ok_and(|port| device.open_ports.contains(&port))
            } else if let Some(source) = term.strip_prefix("via:") {
                device
                    .source(locale)
                    .split(" · ")
                    .any(|name| name.eq_ignore_ascii_case(source))
            } else {
                text.contains(term)
            }
        })
    }

    fn rebuild(&mut self) {
        self.visible = self
            .rows
            .iter()
            .filter(|(_, device)| Self::matches(self.locale, device, &self.query))
            .map(|(&key, _)| key)
            .collect();
        let (column, direction) = self.sort;
        if direction != ColumnSort::Default {
            self.visible.sort_by(|a, b| {
                let order = Self::compare(self.locale, column, &self.rows[a], &self.rows[b]);
                let order = if direction == ColumnSort::Descending {
                    order.reverse()
                } else {
                    order
                };
                order.then_with(|| a.cmp(b))
            });
        }
    }

    pub fn update(
        table: &mut TableState<Self>,
        cx: &mut Context<TableState<Self>>,
        update: impl FnOnce(&mut Self),
    ) {
        let widths = std::array::from_fn(|index| table.col_width(index));
        let devices = table.delegate_mut();
        devices.widths = widths;
        update(devices);
        devices.rebuild();
        table.refresh(cx);
        cx.notify();
    }

    pub fn filter(&mut self, query: &str) {
        self.query = query.trim().to_lowercase();
    }

    pub fn clear(&mut self) {
        self.rows.clear();
    }

    pub fn merge(&mut self, interface: u32, device: Device) {
        match self.rows.entry((device.address, interface)) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.get_mut().merge(device)
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(device);
            }
        }
    }

    fn cell(&self, row: usize, column: usize) -> String {
        let device = &self.rows[&self.visible[row]];
        if let Some(field) = field(column) {
            return device.value(field, self.locale).unwrap_or("—").to_owned();
        }
        match column {
            0 => device.address.to_string(),
            1 => device.mac_text(),
            6 if device.open_ports.is_empty() => "—".into(),
            6 => device.ports_text(),
            7 => device.source(self.locale),
            _ => String::new(),
        }
    }
}

impl TableDelegate for Devices {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        let (key, zh, en, width) = COLUMNS[index];
        let title = self.locale.text(zh, en);
        Column::new(key, title)
            .width(self.widths[index].unwrap_or(px(width)))
            .sort(if self.sort.0 == index {
                self.sort.1
            } else {
                ColumnSort::Default
            })
    }

    fn perform_sort(
        &mut self,
        index: usize,
        sort: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.sort = (index, sort);
        self.rebuild();
    }

    fn row_key(&self, row: usize, _: &App) -> Option<SelectionKey> {
        let (ip, interface) = self.visible[row];
        Some(((u64::from(u32::from(ip)) << 32) | u64::from(interface)).into())
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row, column).into())
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let device = &self.rows[&self.visible[row]];
        let text = self.cell(row, column);
        let details: Vec<_> = if let Some(field) = field(column) {
            let primary = device.preferred(field, self.locale);
            device
                .fields(field, self.locale)
                .filter(|&(source, value)| {
                    primary.is_none_or(|(main_source, main)| {
                        main_source == source || !value.eq_ignore_ascii_case(main)
                    })
                })
                .map(|(source, value)| format!("{source}：{value}"))
                .collect()
        } else if matches!(column, 6 | 7) && text != "—" {
            vec![text.clone()]
        } else {
            Vec::new()
        };
        div()
            .id((COLUMNS[column].0, row))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .when(column == 0, |cell| {
                copy_address_on_double_click(cell, text.clone(), AddressKind::Ip, self.locale)
            })
            .when(column == 1 && device.mac.is_some(), |cell| {
                copy_address_on_double_click(cell, text.clone(), AddressKind::Mac, self.locale)
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(matches!(column, 0 | 1 | 6), |cell| {
                        cell.font_family(cx.theme().mono_font_family.clone())
                    })
                    .child(text),
            )
            .when(!details.is_empty(), |cell| {
                cell.tooltip(move |window, cx| {
                    let details = details.clone();
                    Tooltip::element(move |_, _| {
                        div().flex().flex_col().gap_1().children(details.clone())
                    })
                    .build(window, cx)
                })
            })
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let message = if self.rows.is_empty() {
            self.locale.text("暂无设备记录", "No devices yet")
        } else {
            self.locale
                .text("没有符合筛选条件的设备", "No matching devices")
        };
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .child(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_an_ip_only_with_results_from_the_same_interface() {
        let ip = Ipv4Addr::new(192, 168, 31, 83);
        let mut table = Devices::default();
        table.merge(1, Device::new(ip));
        table.merge(2, Device::new(ip));
        let mut update = Device::new(ip);
        update.open_ports.insert(443);
        table.merge(2, update);
        table.rebuild();

        assert_eq!(table.counts(), (2, 2));
        assert!(!table.rows[&(ip, 1)].open_ports.contains(&443));
        assert!(table.rows[&(ip, 2)].open_ports.contains(&443));
    }

    #[test]
    fn sorts_ips_numerically_and_filters_by_protocol_port_and_alternate_name() {
        let mut table = Devices::default();
        for octet in [10, 2, 1] {
            let mut device = Device::new(Ipv4Addr::new(192, 168, 0, octet));
            if octet != 1 {
                device.onvif = true;
                device.onvif_name = Some("Camera".into());
                device.ssdp_name = Some("Lobby".into());
                device.open_ports.insert(443);
            }
            table.merge(1, device);
        }
        table.filter("via:onvif port:443 lobby");
        table.sort = (0, ColumnSort::Ascending);
        table.rebuild();
        assert_eq!(
            table
                .iter()
                .map(|d| d.address.octets()[3])
                .collect::<Vec<_>>(),
            [2, 10]
        );
    }
}
