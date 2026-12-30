use std::{ffi::CString, io, time::Duration};

use gpui::{Context, Entity, IntoElement, Render, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Disableable, IndexPath, WindowExt,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
    select::{SearchableVec, Select, SelectItem, SelectState},
    table::TableState,
};

use crate::{
    appearance::device_table,
    csv_export,
    ip_config_page::IpConfigPage,
    layer2::{DEVICE_LIMIT, Listener, State},
    layer2_table::ObservedDevices,
    npcap::{Adapter, Npcap},
    preferences::{Locale, Preferences},
};

const DOWNLOAD: &str = "https://npcap.com/#download";

fn filter_hint(locale: Locale) -> &'static str {
    locale.text(
        "搜索二层设备 · vlan:42 · via:ARP",
        "Search Layer 2 devices · vlan:42 · via:ARP",
    )
}

#[derive(Clone)]
struct AdapterChoice {
    row: usize,
    label: SharedString,
}

impl SelectItem for AdapterChoice {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &usize {
        &self.row
    }
}

type AdapterPicker = SelectState<SearchableVec<AdapterChoice>>;

enum Dependency {
    Checking,
    Missing,
    Ready(Vec<Adapter>),
    Failed(String),
}

pub struct Layer2Page {
    adapters: Entity<AdapterPicker>,
    filter: Entity<InputState>,
    table: Entity<TableState<ObservedDevices>>,
    dependency: Dependency,
    listener: Option<Listener>,
    observed_adapter: Option<CString>,
    ip_config: Option<Entity<IpConfigPage>>,
    state: State,
    stopping: bool,
    limit_reached: bool,
    exporting: bool,
    export_result: Option<io::Result<()>>,
}

impl Layer2Page {
    pub fn filter_input(&self) -> &Entity<InputState> {
        &self.filter
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = Locale::get(cx);
        cx.observe_global_in::<Preferences>(window, |this, window, cx| {
            this.sync_locale(window, cx);
            cx.notify();
        })
        .detach();
        let mut page = Self {
            adapters: cx
                .new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx)),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder(filter_hint(locale))),
            table: cx.new(|cx| {
                TableState::new(ObservedDevices::new(locale), window, cx).col_movable(false)
            }),
            dependency: Dependency::Missing,
            listener: None,
            observed_adapter: None,
            ip_config: None,
            state: State::Stopped,
            stopping: false,
            limit_reached: false,
            exporting: false,
            export_result: None,
        };
        cx.subscribe(&page.filter, |this, filter, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = filter.read(cx).value();
                this.table.update(cx, |table, cx| {
                    ObservedDevices::update(table, cx, |devices| devices.set_query(&query));
                    if table.delegate().counts().0 != 0 {
                        table.scroll_to_row(0, cx);
                    }
                });
                cx.notify();
            }
        })
        .detach();
        page.refresh(window, cx);
        page
    }

    fn sync_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = Locale::get(cx);
        if self.table.read(cx).delegate().locale != locale {
            self.filter.update(cx, |input, cx| {
                input.set_placeholder(filter_hint(locale), window, cx)
            });
            self.table.update(cx, |table, cx| {
                ObservedDevices::update(table, cx, |devices| devices.locale = locale);
            });
        }
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listener.is_some() || matches!(self.dependency, Dependency::Checking) {
            return;
        }
        let previous = match &self.dependency {
            Dependency::Ready(adapters) => self
                .adapters
                .read(cx)
                .selected_value()
                .and_then(|index| adapters.get(*index))
                .map(|adapter| adapter.name().to_owned()),
            _ => None,
        };
        self.dependency = Dependency::Checking;
        cx.notify();
        let task = cx.background_executor().spawn(async {
            Npcap::load().and_then(|npcap| npcap.map(|npcap| npcap.adapters()).transpose())
        });
        cx.spawn_in(window, async move |this, cx| {
            let available: io::Result<Option<Vec<Adapter>>> = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.dependency = match available {
                    Ok(Some(adapters)) => Dependency::Ready(adapters),
                    Ok(None) => Dependency::Missing,
                    Err(error) => Dependency::Failed(error.to_string()),
                };
                let (labels, selected) = if let Dependency::Ready(adapters) = &this.dependency {
                    let labels = adapters
                        .iter()
                        .enumerate()
                        .map(|(row, adapter)| AdapterChoice {
                            row,
                            label: adapter.label.clone().into(),
                        })
                        .collect();
                    let selected = previous
                        .as_deref()
                        .and_then(|name| adapters.iter().position(|adapter| adapter.name() == name))
                        .or_else(|| (!adapters.is_empty()).then_some(0))
                        .map(IndexPath::new);
                    (labels, selected)
                } else {
                    (Vec::new(), None)
                };
                this.adapters.update(cx, |picker, cx| {
                    picker.set_items(SearchableVec::new(labels), window, cx);
                    picker.set_selected_index(selected, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.listener.is_some() {
            return;
        }
        let Dependency::Ready(adapters) = &self.dependency else {
            return;
        };
        let Some(adapter) = self
            .adapters
            .read(cx)
            .selected_value()
            .and_then(|index| adapters.get(*index))
        else {
            return;
        };
        match Listener::start(adapter.clone()) {
            Ok(listener) => self.listener = Some(listener),
            Err(error) => {
                self.state = State::Failed(error.to_string());
                cx.notify();
                return;
            }
        }
        self.observed_adapter = Some(adapter.name().to_owned());
        self.state = State::Starting;
        self.stopping = false;
        self.limit_reached = false;
        self.table.update(cx, |table, cx| {
            ObservedDevices::update(table, cx, |devices| devices.set_rows(Vec::new()));
        });
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(200)).await;
                if !this.update(cx, |this, cx| this.poll(cx)).unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(listener) = &mut self.listener else {
            return false;
        };
        let Some(snapshot) = listener.snapshot() else {
            return true;
        };
        self.state = snapshot.state;
        self.limit_reached = snapshot.limit_reached;
        self.table.update(cx, |table, cx| {
            ObservedDevices::update(table, cx, |devices| devices.set_rows(snapshot.observations));
        });
        if matches!(self.state, State::Stopped | State::Failed(_)) {
            self.listener = None;
            self.stopping = false;
        }
        cx.notify();
        self.listener.is_some()
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let devices = self.table.read(cx).delegate();
        if self.exporting || devices.counts().0 == 0 {
            return;
        }
        let csv = devices.csv();
        self.exporting = true;
        self.export_result = None;
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = csv_export::save("小猫和鱼-二层设备.csv", csv, executor).await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.export_result = result;
                cx.notify();
            });
        })
        .detach();
    }

    fn open_ip_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = if let Some(editor) = self
            .ip_config
            .as_ref()
            .filter(|page| page.read(cx).is_busy())
        {
            editor.clone()
        } else {
            let Dependency::Ready(adapters) = &self.dependency else {
                return;
            };
            let Some(&selected) = self.adapters.read(cx).selected_value() else {
                return;
            };
            let adapters = adapters.clone();
            let observed_adapter = self.observed_adapter.clone();
            let (observed, tagged) = self.table.read(cx).delegate().observed_ipv4();
            let editor = cx.new(|cx| {
                IpConfigPage::new(
                    adapters,
                    selected,
                    observed_adapter,
                    observed,
                    tagged,
                    window,
                    cx,
                )
            });
            self.ip_config = Some(editor.clone());
            editor
        };
        window.open_sheet(cx, move |sheet, window, cx| {
            sheet
                .title(Locale::get(cx).text("设置 IP", "Configure IP"))
                .size(window.viewport_size().width.min(px(560.)))
                .overlay_closable(false)
                .child(editor.clone())
        });
    }

    fn status(&self, locale: Locale) -> String {
        match &self.dependency {
            Dependency::Checking => {
                return locale.text("正在检测 Npcap…", "Checking for Npcap…").into();
            }
            Dependency::Missing => return locale
                .text(
                    "检测不到 Npcap。请到官网下载安装，再重新检测。",
                    "Npcap was not found. Install it from the official website, then check again.",
                )
                .into(),
            Dependency::Failed(error) => {
                return format!(
                "{} {error}",
                locale.text(
                    "无法初始化 Npcap。请检查安装和抓包权限。",
                    "Could not initialize Npcap. Check the installation and capture permissions."
                )
            );
            }
            Dependency::Ready(adapters) if adapters.is_empty() => {
                return locale
                    .text(
                        "Npcap 未找到可用的网卡。",
                        "Npcap did not find any available adapters.",
                    )
                    .into();
            }
            Dependency::Ready(_) => {}
        }
        if self.stopping {
            return locale.text("正在停止监听…", "Stopping capture…").into();
        }
        match &self.state {
            State::Starting => locale.text("正在打开网卡…", "Opening adapter…").into(),
            State::Listening if self.limit_reached => format!(
                "{} {DEVICE_LIMIT}",
                locale.text(
                    "监听中，已达到设备记录上限",
                    "Listening. Device limit reached"
                )
            ),
            State::Listening => locale.text("正在被动监听。", "Listening passively.").into(),
            State::Stopped => locale
                .text(
                    "选择网卡后开始监听。网卡无需配置 IPv4 地址。",
                    "Select an adapter to listen. It does not need an IPv4 address.",
                )
                .into(),
            State::Failed(error) => format!(
                "{} {error}",
                locale.text(
                    "监听失败。请检查网卡和抓包权限。",
                    "Capture failed. Check the adapter and capture permissions."
                )
            ),
        }
    }
}

impl Render for Layer2Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_locale(window, cx);
        let locale = Locale::get(cx);
        let listening = self.listener.is_some();
        let ready = matches!(&self.dependency, Dependency::Ready(adapters) if !adapters.is_empty());
        let checking = matches!(self.dependency, Dependency::Checking);
        let font_growth = (cx.theme().font_size - px(13.)).max(px(0.));
        let adapter_label = locale.text("网卡", "Adapter");
        let adapter_placeholder = locale.text("选择监听网卡", "Select a capture adapter");
        let listen_label = if self.stopping {
            locale.text("正在停止…", "Stopping…")
        } else if listening {
            locale.text("停止监听", "Stop listening")
        } else {
            locale.text("开始监听", "Start listening")
        };
        let (visible, total) = self.table.read(cx).delegate().counts();
        let devices = locale.text("设备", "Devices");
        let count = if visible == total {
            format!("{devices}  {total}")
        } else {
            format!("{devices}  {visible} / {total}")
        };
        let export_notice = self.export_result.as_ref().map(|result| match result {
            Ok(()) => locale.text("CSV 已保存。", "CSV saved.").to_owned(),
            Err(error) => format!(
                "{} {error}",
                locale.text("无法保存 CSV。", "Could not save CSV.")
            ),
        });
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
                        div().w(px(350.) + font_growth * 10.).max_w_full().child(
                            Select::new(&self.adapters)
                                .title_prefix(format!("{adapter_label}  ·  "))
                                .placeholder(format!("{adapter_label}  ·  {adapter_placeholder}"))
                                .accessibility_label(locale.text("监听网卡", "Capture adapter"))
                                .disabled(!ready || listening),
                        ),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .when(
                                matches!(
                                    self.dependency,
                                    Dependency::Missing | Dependency::Failed(_)
                                ),
                                |row| {
                                    row.child(
                                        Button::new("download-npcap")
                                            .label(locale.text("Npcap 官网下载", "Npcap download"))
                                            .on_click(|_, _, cx| cx.open_url(DOWNLOAD)),
                                    )
                                },
                            )
                            .child(
                                Button::new("refresh-npcap")
                                    .ghost()
                                    .label(locale.text("重新检测 Npcap", "Check Npcap again"))
                                    .disabled(listening || checking)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.refresh(window, cx)),
                                    ),
                            )
                            .child(
                                Button::new("listen-layer2")
                                    .min_w(px(112.) + font_growth * 6.)
                                    .when(!listening, ButtonVariants::primary)
                                    .label(listen_label)
                                    .disabled(self.stopping || (!listening && !ready))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !listening {
                                            this.start(cx);
                                        } else if let Some(listener) = &this.listener {
                                            listener.stop();
                                            this.stopping = true;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("export-layer2")
                                    .label(locale.text("导出 CSV", "Export CSV"))
                                    .disabled(self.exporting || visible == 0)
                                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                            )
                            .child(
                                Button::new("configure-layer2-ip")
                                    .label(locale.text("设置 IP", "Configure IP"))
                                    .disabled(
                                        !ready || self.adapters.read(cx).selected_value().is_none(),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_ip_config(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(device_table(
                &self.table,
                locale.text("二层设备", "Layer 2 devices"),
                count,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.status(locale))
                    .children(export_notice),
            )
    }
}
