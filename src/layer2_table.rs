use std::{
    cmp::Ordering,
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr},
};

use gpui::{App, Context, IntoElement, Pixels, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, SelectionKey,
    table::{Column, ColumnSort, TableDelegate, TableState},
};

use crate::{
    appearance::{AddressKind, copy_address_on_double_click},
    csv_export,
    layer2::{Evidence, Observation},
    oui,
    preferences::Locale,
};

const COLUMNS: [(&str, &str, &str, f32); 6] = [
    ("address", "MAC 地址", "MAC address", 176.),
    ("vlan", "VLAN", "VLAN", 78.),
    ("observed-ip", "已观测 IP", "Observed IP", 256.),
    ("oui", "MAC 注册厂商", "MAC registrant", 260.),
    ("evidence", "发现方式", "Observed via", 170.),
    ("last-seen", "最近出现（用时）", "Last seen (elapsed)", 150.),
];

struct Row {
    key: SelectionKey,
    observation: Observation,
}

pub struct ObservedDevices {
    pub locale: Locale,
    rows: Vec<Row>,
    visible: Vec<usize>,
    query: String,
    sort: (usize, ColumnSort),
    widths: [Option<Pixels>; COLUMNS.len()],
}

impl ObservedDevices {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            rows: Vec::new(),
            visible: Vec::new(),
            query: String::new(),
            sort: (0, ColumnSort::Default),
            widths: [None; COLUMNS.len()],
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.visible.len(), self.rows.len())
    }

    pub fn observed_ipv4(&self) -> (BTreeSet<Ipv4Addr>, bool) {
        let mut tagged = false;
        let mut addresses = BTreeSet::new();
        for row in &self.rows {
            for &ip in &row.observation.addresses {
                if let IpAddr::V4(ip) = ip {
                    if row.observation.identity.vlans.is_empty() {
                        addresses.insert(ip);
                    } else {
                        tagged = true;
                    }
                }
            }
        }
        (addresses, tagged)
    }

    pub fn set_rows(&mut self, observations: Vec<Observation>) {
        self.rows = observations
            .into_iter()
            .map(|observation| {
                let key =
                    SharedString::from(format!("{}|{}", mac(&observation), vlans(&observation)))
                        .into();
                Row { key, observation }
            })
            .collect();
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.trim().to_lowercase();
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

    fn rebuild(&mut self) {
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches_filter(&row.observation, &self.query, self.locale))
            .map(|(index, _)| index)
            .collect();
        let (column, direction) = self.sort;
        if direction != ColumnSort::Default {
            self.visible.sort_unstable_by(|&a, &b| {
                let a = &self.rows[a].observation;
                let b = &self.rows[b].observation;
                let order = compare(a, b, column, self.locale);
                let order = if direction == ColumnSort::Descending {
                    order.reverse()
                } else {
                    order
                };
                order.then_with(|| a.identity.cmp(&b.identity))
            });
        }
    }

    pub fn csv(&self) -> String {
        let mut csv = String::from("\u{feff}");
        let headings =
            COLUMNS.map(|(_, zh, en, _)| csv_export::text(Some(self.locale.text(zh, en))));
        csv.push_str(&headings.join(","));
        csv.push_str("\r\n");
        for &index in &self.visible {
            let record = &self.rows[index].observation;
            for column in 0..COLUMNS.len() {
                if column > 0 {
                    csv.push(',');
                }
                csv.push_str(&csv_export::text(
                    value(record, column, self.locale).as_deref(),
                ));
            }
            csv.push_str("\r\n");
        }
        csv
    }

    fn cell(&self, row: usize, column: usize) -> String {
        let record = &self.rows[self.visible[row]].observation;
        value(record, column, self.locale).unwrap_or_else(|| {
            if column == 2 {
                self.locale.text("未观测到", "Not observed").into()
            } else {
                "—".into()
            }
        })
    }
}

fn mac(record: &Observation) -> String {
    let [a, b, c, d, e, f] = record.identity.mac;
    format!("{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{f:02X}")
}

fn vlans(record: &Observation) -> String {
    record
        .identity
        .vlans
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(" / ")
}

fn evidence_label(source: Evidence, locale: Locale) -> &'static str {
    match source {
        Evidence::Arp => "ARP",
        Evidence::Dhcp => "DHCP",
        Evidence::Lldp => "LLDP",
        Evidence::Broadcast => locale.text("广播", "Broadcast"),
        Evidence::Multicast => locale.text("组播", "Multicast"),
    }
}

fn evidence(record: &Observation, locale: Locale) -> String {
    record
        .evidence
        .iter()
        .map(|&source| evidence_label(source, locale))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn value(record: &Observation, column: usize, locale: Locale) -> Option<String> {
    match column {
        0 => Some(mac(record)),
        1 if !record.identity.vlans.is_empty() => Some(vlans(record)),
        2 if !record.addresses.is_empty() => Some(
            record
                .addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        3 => oui::vendor(record.identity.mac).map(str::to_owned),
        4 => Some(evidence(record, locale)),
        5 => {
            let seconds = record.last_seen.as_secs();
            Some(format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            ))
        }
        _ => None,
    }
}

fn compare(a: &Observation, b: &Observation, column: usize, locale: Locale) -> Ordering {
    match column {
        0 => a.identity.mac.cmp(&b.identity.mac),
        1 => a.identity.vlans.cmp(&b.identity.vlans),
        2 => a.addresses.cmp(&b.addresses),
        3 => oui::vendor(a.identity.mac)
            .map(str::to_lowercase)
            .cmp(&oui::vendor(b.identity.mac).map(str::to_lowercase)),
        4 => evidence(a, locale).cmp(&evidence(b, locale)),
        5 => a.last_seen.cmp(&b.last_seen),
        _ => Ordering::Equal,
    }
}

fn matches_filter(record: &Observation, query: &str, locale: Locale) -> bool {
    if query.is_empty() {
        return true;
    }
    let text = (0..COLUMNS.len())
        .filter_map(|column| value(record, column, locale))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    query.split_whitespace().all(|term| {
        if let Some(vlan) = term.strip_prefix("vlan:") {
            vlan.parse::<u16>()
                .is_ok_and(|vlan| record.identity.vlans.contains(&vlan))
        } else if let Some(source) = term.strip_prefix("via:") {
            record.evidence.iter().any(|&kind| {
                [
                    evidence_label(kind, Locale::English),
                    evidence_label(kind, locale),
                ]
                .iter()
                .any(|label| label.eq_ignore_ascii_case(source))
            })
        } else {
            text.contains(term)
        }
    })
}

impl TableDelegate for ObservedDevices {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let (key, zh, en, width) = COLUMNS[column];
        let (sort_column, direction) = self.sort;
        Column::new(key, self.locale.text(zh, en))
            .width(self.widths[column].unwrap_or(px(width)))
            .sort(if sort_column == column {
                direction
            } else {
                ColumnSort::Default
            })
    }

    fn perform_sort(
        &mut self,
        column: usize,
        direction: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.sort = (column, direction);
        self.rebuild();
    }

    fn row_key(&self, row: usize, _: &App) -> Option<SelectionKey> {
        Some(self.rows[self.visible[row]].key.clone())
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let record = &self.rows[self.visible[row]].observation;
        let text = self.cell(row, column);
        let multiple_ips = column == 2 && record.addresses.len() > 1;
        div()
            .id((COLUMNS[column].0, row))
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .when(matches!(column, 0 | 1 | 2 | 5), |cell| {
                cell.font_family(cx.theme().mono_font_family.clone())
            })
            .when(column == 0, |cell| {
                copy_address_on_double_click(cell, text.clone(), AddressKind::Mac, self.locale)
            })
            .when(column == 2 && record.addresses.len() == 1, |cell| {
                copy_address_on_double_click(cell, text.clone(), AddressKind::Ip, self.locale)
            })
            .when(multiple_ips, |cell| {
                cell.children(record.addresses.iter().enumerate().map(|(index, address)| {
                    let ip = address.to_string();
                    let item = div()
                        .id(("observed-ip-value", index))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .h_full()
                        .when(index > 0, |item| item.ml(px(4.)))
                        .child(ip.clone())
                        .when(index + 1 < record.addresses.len(), |item| item.child(","));
                    copy_address_on_double_click(item, ip, AddressKind::Ip, self.locale)
                }))
            })
            .when(!multiple_ips, |cell| {
                cell.child(div().truncate().child(text))
            })
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row, column).into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let label = if self.rows.is_empty() {
            self.locale
                .text("暂无二层设备记录", "No Layer 2 devices observed")
        } else {
            self.locale
                .text("没有符合筛选条件的设备", "No matching devices")
        };
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .text_color(cx.theme().muted_foreground)
            .child(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer2::Identity;
    use std::{
        net::{IpAddr, Ipv4Addr},
        time::Duration,
    };

    fn device(last: u8, vlan: u16, via: Evidence) -> Observation {
        Observation {
            identity: Identity {
                mac: [0xe8, 0xa0, 0xed, 0, 0, last],
                vlans: vec![vlan],
            },
            addresses: [
                IpAddr::V4(Ipv4Addr::new(192, 168, 1, last)),
                IpAddr::V4(Ipv4Addr::new(192, 168, 2, last)),
            ]
            .into(),
            evidence: [via].into(),
            last_seen: Duration::from_secs(last.into()),
        }
    }

    #[test]
    fn live_snapshot_keeps_filter_sort_and_export_order() {
        let mut table = ObservedDevices::new(Locale::English);
        table.sort = (2, ColumnSort::Ascending);
        table.set_query("VLAN:42 via:ARP Hikvision");
        table.set_rows(vec![
            device(10, 42, Evidence::Arp),
            device(1, 24, Evidence::Arp),
        ]);
        table.rebuild();
        assert_eq!(table.counts(), (1, 2));
        table.set_rows(vec![
            device(10, 42, Evidence::Arp),
            device(2, 42, Evidence::Arp),
            device(1, 24, Evidence::Arp),
            device(3, 42, Evidence::Dhcp),
        ]);
        table.rebuild();
        assert_eq!(table.counts(), (2, 4));
        assert_eq!(table.cell(0, 2), "192.168.1.2, 192.168.2.2");
        let csv = table.csv();
        assert!(csv.starts_with("\u{feff}\"MAC address\",\"VLAN\""));
        assert!(csv.contains("\"192.168.1.2, 192.168.2.2\""));
        assert!(csv.find("192.168.1.2,").unwrap() < csv.find("192.168.1.10,").unwrap());
        assert!(!csv.contains("192.168.1.3,"));
    }
}
