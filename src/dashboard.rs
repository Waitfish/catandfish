use std::{fmt::Write as _, net::Ipv4Addr, sync::atomic::Ordering::Relaxed, time::Duration};

use gpui::{App, Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IndexPath,
    button::{Button, ButtonVariants},
    combobox::{Combobox, ComboboxEvent, ComboboxState},
    input::{Input, InputState},
    select::{Caret, SearchableVec, SelectItem},
    table::TableState,
    tooltip::Tooltip,
};
use gpui_kit_assets::IconName;

use crate::{
    appearance::device_table,
    csv_export::{self, text as csv_text},
    device_table::Devices,
    discovery::{self, Field, Interface, Scan},
    preferences::{Locale, Preferences},
};

#[derive(Clone)]
struct AdapterOption {
    key: (u32, Ipv4Addr),
    label: SharedString,
}

impl SelectItem for AdapterOption {
    type Value = (u32, Ipv4Addr);

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.key
    }
}

type AdapterOptions = SearchableVec<AdapterOption>;
type AdapterSelect = ComboboxState<AdapterOptions>;

#[derive(Default)]
struct Status {
    chinese: String,
    english: String,
}

impl Status {
    fn new(chinese: &str, english: &str) -> Self {
        Self {
            chinese: chinese.to_owned(),
            english: english.to_owned(),
        }
    }

    fn with_detail(chinese: &str, english: &str, detail: impl std::fmt::Display) -> Self {
        Self {
            chinese: format!("{chinese} {detail}"),
            english: format!("{english} {detail}"),
        }
    }
}

fn range_hint(locale: Locale) -> &'static str {
    locale.text("留空使用网卡子网", "Adapter subnet if blank")
}

fn automatic_range_hint(locale: Locale) -> &'static str {
    locale.text("使用各自子网", "Use each adapter subnet")
}

fn filter_hint(locale: Locale) -> &'static str {
    locale.text(
        "搜索局域网设备 · port:443 · via:ONVIF",
        "Search LAN devices · port:443 · via:ONVIF",
    )
}

pub struct Dashboard {
    locale: Locale,
    interfaces: Vec<Interface>,
    adapter: Entity<AdapterSelect>,
    scan_range: Entity<InputState>,
    automatic_range: Entity<InputState>,
    filter: Entity<InputState>,
    table: Entity<TableState<Devices>>,
    scan: Option<Scan>,
    status: Status,
    exporting: bool,
}

impl Dashboard {
    pub fn filter_input(&self) -> &Entity<InputState> {
        &self.filter
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = Locale::get(cx);
        let mut dashboard = Self {
            locale,
            interfaces: Vec::new(),
            adapter: cx.new(|cx| {
                ComboboxState::new(SearchableVec::new(Vec::new()), Vec::new(), window, cx)
                    .multiple(true)
                    .searchable(true)
            }),
            scan_range: cx.new(|cx| InputState::new(window, cx).placeholder(range_hint(locale))),
            automatic_range: cx
                .new(|cx| InputState::new(window, cx).placeholder(automatic_range_hint(locale))),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder(filter_hint(locale))),
            table: cx
                .new(|cx| TableState::new(Devices::new(locale), window, cx).col_movable(false)),
            scan: None,
            status: Status::default(),
            exporting: false,
        };
        cx.subscribe(
            &dashboard.adapter,
            |_, _, event: &ComboboxEvent<AdapterOptions>, cx| {
                if matches!(event, ComboboxEvent::Change(_)) {
                    cx.notify();
                }
            },
        )
        .detach();
        cx.observe(&dashboard.filter, |this, filter, cx| {
            let query = filter.read(cx).value();
            this.table.update(cx, |table, cx| {
                Devices::update(table, cx, |devices| devices.filter(&query));
            });
            cx.notify();
        })
        .detach();
        cx.observe_global_in::<Preferences>(window, |this, window, cx| {
            this.sync_locale(window, cx);
            cx.notify();
        })
        .detach();
        dashboard.refresh(window, cx);
        dashboard
    }

    fn sync_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = Locale::get(cx);
        if self.locale == locale {
            return;
        }
        self.locale = locale;
        self.scan_range.update(cx, |input, cx| {
            input.set_placeholder(range_hint(locale), window, cx)
        });
        self.automatic_range.update(cx, |input, cx| {
            input.set_placeholder(automatic_range_hint(locale), window, cx)
        });
        self.filter.update(cx, |input, cx| {
            input.set_placeholder(filter_hint(locale), window, cx)
        });
        self.table.update(cx, |table, cx| {
            Devices::update(table, cx, |devices| devices.set_locale(locale))
        });
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan.is_some() || self.exporting {
            return;
        }
        let select_default =
            self.interfaces.is_empty() || !self.adapter.read(cx).selection().is_empty();
        self.interfaces = match discovery::interfaces() {
            Ok(interfaces) => {
                self.status = if interfaces.is_empty() {
                    Status::new("未找到启用的 IPv4 网卡。", "No active IPv4 adapter found.")
                } else {
                    Status::new(
                        "选择网卡后开始扫描。",
                        "Select an adapter to start scanning.",
                    )
                };
                interfaces
            }
            Err(error) => {
                self.status = Status::with_detail(
                    "无法读取网卡。",
                    "Could not read network adapters.",
                    error,
                );
                Vec::new()
            }
        };
        let options = self
            .interfaces
            .iter()
            .map(|entry| AdapterOption {
                key: entry.key(),
                label: format!("{}  ·  {}/{}", entry.name, entry.address, entry.prefix).into(),
            })
            .collect::<Vec<_>>();
        self.adapter.update(cx, |state, cx| {
            state.set_query("", window, cx);
            state.set_items(SearchableVec::new(options), window, cx);
            if select_default && state.selection().is_empty() && !self.interfaces.is_empty() {
                state.set_selected_indices([IndexPath::default()], window, cx);
            }
        });
        self.table
            .update(cx, |table, cx| Devices::update(table, cx, Devices::clear));
        cx.notify();
    }

    fn scan_targets(&self, cx: &App) -> Result<Vec<discovery::ScanTarget>, discovery::TargetError> {
        let selected = self.adapter.read(cx).selection();
        let interfaces: Vec<_> = self
            .interfaces
            .iter()
            .filter(|interface| {
                selected
                    .iter()
                    .any(|(_, option)| option.key == interface.key())
            })
            .collect();
        discovery::scan_targets(&interfaces, &self.scan_range.read(cx).value())
    }

    fn range_preview(&self, cx: &App) -> String {
        match self.scan_targets(cx) {
            Ok(targets) if targets.is_empty() => self
                .locale
                .text("请先选择网卡。", "Select a network adapter first.")
                .into(),
            Ok(targets) => targets
                .iter()
                .map(|t| format!("{}~{}", Ipv4Addr::from(t.first), Ipv4Addr::from(t.last)))
                .collect::<Vec<_>>()
                .join("\n"),
            Err(error) => error.message(self.locale).into(),
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.scan.is_some() {
            return;
        }
        let targets = match self.scan_targets(cx) {
            Ok(targets) if targets.is_empty() => return,
            Ok(targets) => targets,
            Err(error) => {
                self.status = Status::new(
                    error.message(Locale::Chinese),
                    error.message(Locale::English),
                );
                cx.notify();
                return;
            }
        };
        let scan = match discovery::scan(targets) {
            Ok(scan) => scan,
            Err(error) => {
                self.status =
                    Status::with_detail("无法启动扫描。", "Could not start the scan.", error);
                cx.notify();
                return;
            }
        };
        self.table
            .update(cx, |table, cx| Devices::update(table, cx, Devices::clear));
        self.status = Status::with_detail(
            "正在扫描 ·",
            "Scanning ·",
            format_args!("0 / {}", scan.total),
        );
        self.scan = Some(scan);
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(100)).await;
                if !this
                    .update(cx, |this, cx| this.update_scan(cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn update_scan(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(scan) = &self.scan else { return false };
        let mut updates = Vec::new();
        let finished = loop {
            match scan.devices.try_recv() {
                Ok(device) => updates.push(device),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if !updates.is_empty() {
            self.table.update(cx, |table, cx| {
                Devices::update(table, cx, |devices| {
                    for (interface, device) in updates {
                        devices.merge(interface, device);
                    }
                });
            });
        }
        let completed = scan.completed.load(Relaxed);
        let cancelled = scan.cancelled.load(Relaxed);
        let total = scan.total;
        let arp = format!("ARP {completed} / {total}");
        self.status = match (finished, cancelled) {
            (true, false) => Status::with_detail("扫描完成 ·", "Scan complete ·", &arp),
            (true, true) => Status::with_detail("扫描已停止 ·", "Scan stopped ·", &arp),
            (false, true) => Status::with_detail("正在停止 ·", "Stopping ·", &arp),
            (false, false) if scan.enriching.load(Relaxed) => Status::new(
                "正在查询 NBNS 主机名和 TCP 开放端口",
                "Checking NBNS hostnames and open TCP ports",
            ),
            (false, false) => Status::with_detail(
                "正在扫描 ·",
                "Scanning ·",
                format_args!("{arp} · ONVIF / SSDP / mDNS"),
            ),
        };
        let failures = scan.protocol_failures.load(Relaxed);
        if failures != 0 {
            let protocols = discovery::PROTOCOL_NAMES
                .into_iter()
                .enumerate()
                .filter_map(|(i, name)| (failures & (1 << i) != 0).then_some(name))
                .collect::<Vec<_>>()
                .join(" / ");
            self.status
                .chinese
                .push_str(&format!(" · {protocols} 通信遇到错误"));
            self.status
                .english
                .push_str(&format!(" · {protocols} communication failed"));
        }
        if finished {
            self.scan = None;
        }
        cx.notify();
        !finished
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let locale = self.locale;
        let mut csv = String::from(locale.text(
            "\u{feff}IPv4,MAC,厂商,类型,设备名称,主机名,开放端口,发现方式\r\n",
            "\u{feff}IPv4,MAC,Vendor,Type,Device name,Hostname,Open ports,Discovery\r\n",
        ));
        for device in self.table.read(cx).delegate().iter() {
            let mac = device.mac.map(|_| device.mac_text()).unwrap_or_default();
            let _ = write!(
                csv,
                "{},{},{},{},{},{},{},{}\r\n",
                device.address,
                mac,
                csv_text(device.value(Field::Vendor, locale)),
                csv_text(device.value(Field::Kind, locale)),
                csv_text(device.value(Field::Name, locale)),
                csv_text(device.value(Field::Hostname, locale)),
                csv_text(Some(&device.ports_text())),
                device.source(locale)
            );
        }
        self.exporting = true;
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let message = csv_export::save("小猫和鱼-局域网设备.csv", csv, executor)
                .await
                .map(|result| match result {
                    Ok(()) => Status::new("CSV 已保存。", "CSV saved."),
                    Err(error) => {
                        Status::with_detail("无法保存 CSV。", "Could not save CSV.", error)
                    }
                });
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                if let Some(message) = message {
                    this.status = message;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_locale(window, cx);
        let locale = self.locale;
        let muted = cx.theme().muted_foreground;
        let scanning = self.scan.is_some();
        let cancelling = self
            .scan
            .as_ref()
            .is_some_and(|scan| scan.cancelled.load(Relaxed));
        let busy = scanning || self.exporting;
        let font_growth = (cx.theme().font_size - px(13.)).max(px(0.));
        let adapter_label = locale.text("网卡", "Adapter");
        let adapter_placeholder = locale.text("选择 IPv4 地址", "Select IPv4 addresses");
        let range_label = locale.text("范围", "Range");
        let dashboard = cx.weak_entity();
        let refresh_owner = dashboard.clone();
        let selected = self.adapter.read(cx).selection().len();
        let automatic = selected > 1;
        let range_input = if automatic {
            &self.automatic_range
        } else {
            &self.scan_range
        };
        let scan_label = if cancelling {
            locale.text("正在停止…", "Stopping…")
        } else if scanning {
            locale.text("停止扫描", "Stop scan")
        } else {
            locale.text("开始扫描", "Start scan")
        };
        let (visible, total) = self.table.read(cx).delegate().counts();
        let devices = locale.text("设备", "Devices");
        let count = if visible == total {
            format!("{devices}  {total}")
        } else {
            format!("{devices}  {visible} / {total}")
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(12.))
            .pb(px(6.))
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .child(
                                div().w(px(304.) + font_growth * 10.).child(
                                    Combobox::new(&self.adapter)
                                        .render_trigger(move |trigger, _, cx| {
                                            let label = match trigger.selection() {
                                                [] => adapter_placeholder.into(),
                                                [(_, item)] => item.title(),
                                                items => {
                                                    if locale == Locale::Chinese {
                                                        format!("已选 {} 个地址", items.len())
                                                            .into()
                                                    } else {
                                                        format!(
                                                            "{} addresses selected",
                                                            items.len()
                                                        )
                                                        .into()
                                                    }
                                                }
                                            };
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .w_full()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_color(muted)
                                                        .child(format!("{adapter_label}  ·")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(label),
                                                )
                                                .child(
                                                    Caret::new(trigger.size())
                                                        .text_color(cx.theme().muted_foreground),
                                                )
                                        })
                                        .footer(move |_, _| {
                                            let refresh_owner = refresh_owner.clone();
                                            Button::new("refresh-adapters")
                                                .ghost()
                                                .icon(Icon::new(IconName::RefreshCw))
                                                .label(locale.text("刷新网卡", "Refresh adapters"))
                                                .on_click(move |_, window, cx| {
                                                    let _ = refresh_owner.update(cx, |page, cx| {
                                                        page.refresh(window, cx)
                                                    });
                                                })
                                        })
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div()
                                    .id("scan-range")
                                    .w(px(265.) + font_growth * 12.)
                                    .tooltip(move |window, cx| {
                                        let preview = dashboard
                                            .upgrade()
                                            .map(|page| page.read(cx).range_preview(cx))
                                            .unwrap_or_default();
                                        Tooltip::new(preview).max_w(px(380.)).build(window, cx)
                                    })
                                    .child(
                                        Input::new(range_input)
                                            .aria_label(locale.text("扫描范围", "Scan range"))
                                            .prefix(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(muted)
                                                    .child(format!("{range_label}  ·")),
                                            )
                                            .disabled(busy || automatic),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("scan")
                                    .min_w(px(95.) + font_growth * 4.)
                                    .when(!scanning, ButtonVariants::primary)
                                    .label(scan_label)
                                    .disabled(cancelling || self.exporting || selected == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !scanning {
                                            this.start(cx);
                                        } else if let Some(scan) = &this.scan {
                                            scan.cancelled.store(true, Relaxed);
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("export")
                                    .label(locale.text("导出 CSV", "Export CSV"))
                                    .disabled(busy || visible == 0)
                                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                            ),
                    ),
            )
            .child(device_table(
                &self.table,
                locale.text("局域网设备", "LAN devices"),
                count,
                cx,
            ))
            .child(
                div().text_sm().text_color(muted).child(
                    locale
                        .text(&self.status.chinese, &self.status.english)
                        .to_owned(),
                ),
            )
    }
}
