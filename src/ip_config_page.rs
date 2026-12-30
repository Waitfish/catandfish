use std::{collections::BTreeSet, net::Ipv4Addr};

use gpui::{App, Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Disableable, IndexPath, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    notification::Notification,
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
};

use crate::{
    ip_config::{self, AdapterConfig, Plan, Subnet, SubnetSource},
    npcap::Adapter,
    preferences::{self, Locale},
};

#[derive(Clone)]
struct Choice {
    index: usize,
    label: SharedString,
}

impl SelectItem for Choice {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &usize {
        &self.index
    }
}

type AdapterChoices = SearchableVec<Choice>;

struct SubnetRow {
    id: usize,
    selected: bool,
    subnet: Entity<InputState>,
    ip: Entity<InputState>,
    source: SubnetSource,
}

#[derive(Clone, Copy)]
enum Busy {
    Loading,
    Suggesting,
    Applying,
}

pub struct IpConfigPage {
    adapters: Vec<Adapter>,
    picker: Entity<SelectState<AdapterChoices>>,
    active: usize,
    observed_adapter: Option<std::ffi::CString>,
    observed: BTreeSet<Ipv4Addr>,
    tagged: bool,
    config: Option<AdapterConfig>,
    rows: Vec<SubnetRow>,
    next_row: usize,
    gateway: Entity<InputState>,
    dns: Entity<InputState>,
    busy: Option<Busy>,
    error: Option<String>,
    saved: bool,
}

impl IpConfigPage {
    pub fn new(
        adapters: Vec<Adapter>,
        selected: usize,
        observed_adapter: Option<std::ffi::CString>,
        observed: BTreeSet<Ipv4Addr>,
        tagged: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let choices = adapters
            .iter()
            .enumerate()
            .map(|(index, adapter)| Choice {
                index,
                label: adapter.label.clone().into(),
            })
            .collect::<Vec<_>>();
        let picker = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(choices),
                Some(IndexPath::new(selected)),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &picker,
            window,
            |page, _, event: &SelectEvent<AdapterChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(index)) = event
                    && page.busy.is_none()
                    && page.active != *index
                {
                    page.active = *index;
                    page.load(window, cx);
                }
            },
        )
        .detach();
        let mut page = Self {
            adapters,
            picker,
            active: selected,
            observed_adapter,
            observed,
            tagged,
            config: None,
            rows: Vec::new(),
            next_row: 0,
            gateway: cx.new(|cx| InputState::new(window, cx)),
            dns: cx.new(|cx| InputState::new(window, cx)),
            busy: None,
            error: None,
            saved: false,
        };
        page.load(window, cx);
        page
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    fn observation_matches(&self) -> bool {
        self.observed_adapter.as_deref() == Some(self.adapters[self.active].name())
    }

    fn addresses_seen(&self) -> BTreeSet<Ipv4Addr> {
        if self.observation_matches() {
            self.observed.clone()
        } else {
            BTreeSet::new()
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let adapter = self.adapters[self.active].clone();
        self.config = None;
        self.rows.clear();
        self.error = None;
        self.saved = false;
        let Some(guid) = ip_config::adapter_guid(&adapter) else {
            let locale = Locale::get(cx);
            self.error = Some(
                locale
                    .text(
                        "此监听接口无法对应到 Windows 网卡。",
                        "This capture interface cannot be mapped to a Windows adapter.",
                    )
                    .into(),
            );
            cx.notify();
            return;
        };
        let observed = self.addresses_seen();
        let elevated = preferences::is_elevated();
        self.busy = Some(Busy::Loading);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let config = ip_config::read(guid, elevated)?;
            let sources = ip_config::subnets(&config, &observed);
            let subnets: Vec<_> = sources.keys().copied().collect();
            let addresses = ip_config::suggest(&adapter, &config, &subnets, &observed);
            Ok::<_, std::io::Error>((config, sources, addresses))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok((config, sources, addresses)) => {
                        let addresses = addresses.unwrap_or_else(|error| {
                            this.error = Some(error.to_string());
                            vec![None; sources.len()]
                        });
                        for ((subnet, source), address) in sources.into_iter().zip(addresses) {
                            this.add_row(Some(subnet), address, source, window, cx);
                        }
                        let gateway = config
                            .gateways
                            .first()
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        this.gateway
                            .update(cx, |input, cx| input.set_value(gateway, window, cx));
                        this.dns.update(cx, |input, cx| {
                            input.set_value(address_list(&config.dns), window, cx)
                        });
                        this.config = Some(config);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_row(
        &mut self,
        subnet: Option<Subnet>,
        ip: Option<Ipv4Addr>,
        source: SubnetSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subnet = subnet.map(|subnet| subnet.to_string()).unwrap_or_default();
        let ip = ip.map(|ip| ip.to_string()).unwrap_or_default();
        self.rows.push(SubnetRow {
            id: self.next_row,
            selected: true,
            subnet: cx.new(|cx| InputState::new(window, cx).default_value(subnet)),
            ip: cx.new(|cx| InputState::new(window, cx).default_value(ip)),
            source,
        });
        self.next_row += 1;
        self.saved = false;
        cx.notify();
    }

    fn selected_subnets<'a>(
        &'a self,
        cx: &App,
    ) -> Result<Vec<(&'a SubnetRow, Subnet)>, &'static str> {
        let locale = Locale::get(cx);
        let mut subnets = BTreeSet::new();
        self.rows
            .iter()
            .filter(|row| row.selected)
            .map(|row| {
                let subnet = Subnet::parse(&row.subnet.read(cx).value()).ok_or_else(|| {
                    locale.text(
                        "请为每个勾选的网段填写 IPv4 CIDR，例如 192.168.31.0/24。",
                        "Enter an IPv4 CIDR for each selected subnet, such as 192.168.31.0/24.",
                    )
                })?;
                if !subnets.insert(subnet) {
                    return Err(
                        locale.text("同一网段只需勾选一次。", "Select each subnet only once.")
                    );
                }
                Ok((row, subnet))
            })
            .collect()
    }

    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.config.clone() else {
            return;
        };
        let (ids, subnets): (Vec<_>, Vec<_>) = match self.selected_subnets(cx) {
            Ok(rows) => rows.iter().map(|(row, subnet)| (row.id, *subnet)).unzip(),
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        let adapter = self.adapters[self.active].clone();
        let observed = self.addresses_seen();
        self.busy = Some(Busy::Suggesting);
        self.error = None;
        self.saved = false;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { ip_config::suggest(&adapter, &config, &subnets, &observed) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(addresses) => {
                        for (id, address) in ids.into_iter().zip(addresses) {
                            if let Some(row) = this.rows.iter().find(|row| row.id == id) {
                                let value = address.map(|ip| ip.to_string()).unwrap_or_default();
                                row.ip
                                    .update(cx, |input, cx| input.set_value(value, window, cx));
                            }
                        }
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn plan(&self, config: &AdapterConfig, cx: &App) -> Result<Plan, &'static str> {
        let locale = Locale::get(cx);
        let mut used = BTreeSet::new();
        let addresses = self
            .selected_subnets(cx)?
            .into_iter()
            .map(|(row, subnet)| {
                let address = row
                    .ip
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .ok()
                    .and_then(|ip| subnet.address(ip))
                    .ok_or_else(|| {
                        locale.text(
                            "每个勾选的网段都需要一个有效的主机地址。",
                            "Enter a usable host address in each selected subnet.",
                        )
                    })?;
                if !used.insert(address.ip) {
                    return Err(locale.text(
                        "每个网段必须使用不同的 IP 地址。",
                        "Use distinct IP addresses for the selected subnets.",
                    ));
                }
                Ok(address)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let gateway_value = self.gateway.read(cx).value();
        let gateway = if addresses.is_empty() || gateway_value.trim().is_empty() {
            None
        } else {
            let gateway = gateway_value
                .trim()
                .parse::<Ipv4Addr>()
                .ok()
                .filter(|&ip| ip_config::usable_ip(ip))
                .ok_or_else(|| {
                    locale.text(
                        "请输入一个有效的 IPv4 默认网关。",
                        "Enter one valid IPv4 default gateway.",
                    )
                })?;
            let local = config
                .addresses
                .iter()
                .filter(|address| !address.dhcp && !used.contains(&address.ip));
            let connected = addresses
                .iter()
                .filter_map(|address| Subnet::new(address.ip, address.prefix))
                .chain(local.clone().filter_map(|address| address.subnet()));
            if used.contains(&gateway)
                || local.clone().any(|address| address.ip == gateway)
                || !connected.into_iter().any(|subnet| subnet.contains(gateway))
            {
                return Err(locale.text(
                    "默认网关须是网卡子网内的另一个可用地址。",
                    "The default gateway must be another usable address on an adapter subnet.",
                ));
            }
            Some(gateway)
        };
        let mut dns = Vec::new();
        for server in self
            .dns
            .read(cx)
            .value()
            .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == '，')
        {
            if server.is_empty() {
                continue;
            }
            let ip = server
                .parse::<Ipv4Addr>()
                .ok()
                .filter(|&ip| ip_config::usable_ip(ip))
                .ok_or_else(|| {
                    locale.text(
                        "DNS 请填写 IPv4 地址，用逗号或空格分隔。",
                        "Enter IPv4 DNS server addresses separated by commas or spaces.",
                    )
                })?;
            if !dns.contains(&ip) {
                dns.push(ip);
            }
        }
        let dns = (dns != config.dns || (!addresses.is_empty() && config.dhcp)).then_some(dns);
        if addresses.is_empty() && dns.is_none() {
            return Err(locale.text(
                "请勾选要设置的网段，或修改 DNS。",
                "Select a subnet to configure or change the DNS servers.",
            ));
        }
        Ok(Plan {
            addresses,
            gateway,
            dns,
        })
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || !preferences::is_elevated() {
            return;
        }
        let adapter = self.adapters[self.active].clone();
        let (Some(config), Some(guid)) = (&self.config, ip_config::adapter_guid(&adapter)) else {
            return;
        };
        let plan = match self.plan(config, cx) {
            Ok(plan) => plan,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        let expected_dhcp = config.dhcp;
        self.busy = Some(Busy::Applying);
        self.error = None;
        self.saved = false;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { ip_config::apply(&adapter, guid, plan, expected_dhcp) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                let locale = Locale::get(cx);
                match result {
                    Ok(config) => {
                        this.config = Some(config);
                        this.saved = true;
                        window.push_notification(
                            Notification::success(
                                locale.text("IPv4 设置已应用", "IPv4 settings applied"),
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        let message = if error.kind() == std::io::ErrorKind::AddrInUse {
                            format!(
                                "{} {error}",
                                locale.text(
                                    "地址冲突，请更换：",
                                    "Address conflict. Choose another address:"
                                )
                            )
                        } else {
                            format!(
                                "{} {error}",
                                locale
                                    .text("无法应用 IPv4 设置。", "Could not apply IPv4 settings.")
                            )
                        };
                        window.push_notification(
                            Notification::error(
                                locale.text("应用 IPv4 设置失败", "Could not apply IPv4 settings"),
                            ),
                            cx,
                        );
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn address_list(values: &[Ipv4Addr]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Render for IpConfigPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = Locale::get(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let danger = theme.danger;
        let border = theme.border;
        let busy = self.busy.is_some();
        let selected = self.rows.iter().any(|row| row.selected);
        let elevated = preferences::is_elevated();
        let status = self.busy.map(|state| match state {
            Busy::Loading => locale.text(
                "正在读取网卡并检查建议地址…",
                "Reading the adapter and checking suggested addresses…",
            ),
            Busy::Suggesting => {
                locale.text("正在检查地址冲突…", "Checking addresses for conflicts…")
            }
            Busy::Applying => locale.text(
                "正在重新检测冲突并应用配置…",
                "Rechecking conflicts and applying settings…",
            ),
        });
        let config_note = self.config.as_ref().map(|config| {
            let mode = if config.dhcp {
                if config.addresses.iter().any(|address| address.lease()) {
                    locale.text("DHCP。应用 IP 地址时会改为静态，勾选 DHCP 网段可保留当前租约地址。", "DHCP. Applying IP addresses switches to static. Select the DHCP subnet to keep the leased address.")
                } else {
                    locale.text("DHCP，未取得可用租约。应用 IP 地址时会改为静态。", "DHCP, with no usable lease. Applying IP addresses switches to static.")
                }
            } else {
                locale.text("静态 IPv4，可为勾选的网段添加地址。", "Static IPv4. Addresses can be added for the selected subnets.")
            };
            format!("{} · {mode}", config.name)
        });
        div().flex().flex_col().gap_3().pb_4()
            .child(Select::new(&self.picker).accessibility_label(locale.text("目标网卡", "Target adapter")).disabled(busy))
            .when_some(config_note, |panel, note| panel.child(div().text_sm().text_color(muted).child(note)))
            .when(self.observation_matches() && self.tagged, |panel| {
                panel.child(div().text_sm().text_color(muted).child(locale.text(
                    "带 VLAN 标签的流量请在对应 VLAN 网卡上配置。",
                    "Configure tagged traffic on its corresponding VLAN adapter.",
                )))
            })
            .when(!elevated, |panel| panel.child(div().text_sm().text_color(muted).child(locale.text(
                "应用设置需要以管理员权限运行小猫和鱼。", "Run 小猫和鱼 as administrator to apply settings.",
            ))))
            .when_some(status, |panel, status| panel.child(div().text_sm().text_color(muted).child(status)))
            .when_some(self.error.clone(), |panel, error| panel.child(div().text_sm().text_color(danger).child(error)))
            .when(self.saved, |panel| panel.child(locale.text("IPv4 设置已应用。", "IPv4 settings applied.")))
            .when(self.config.is_some(), |panel| panel
                .child(div().flex().items_center().justify_between().flex_wrap().gap_2()
                    .child(locale.text("要设置的网段", "Subnets to configure"))
                    .child(div().flex().gap_2()
                        .child(Button::new("add-subnet").label(locale.text("添加网段", "Add subnet")).disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.add_row(None, None, SubnetSource::Manual, window, cx))))
                        .child(Button::new("suggest-ips").label(locale.text("自动选址", "Find addresses")).disabled(busy || !selected)
                            .on_click(cx.listener(|this, _, window, cx| this.suggest(window, cx))))))
                .children(self.rows.iter().map(|row| {
                    let id = row.id;
                    let source = match row.source {
                        SubnetSource::Dhcp => locale.text("DHCP 租约", "DHCP lease"),
                        SubnetSource::Adapter => locale.text("网卡子网", "Adapter subnet"),
                        SubnetSource::Inferred => locale.text("由监听地址推断，请核对掩码", "Inferred from traffic. Check the prefix."),
                        SubnetSource::Manual => locale.text("手动网段", "Manual subnet"),
                    };
                    div().flex().flex_col().gap_2().p_2().rounded(px(6.)).border_1().border_color(border)
                        .child(Checkbox::new(("configure-subnet", id)).checked(row.selected).label(source).disabled(busy)
                            .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(row) = this.rows.iter_mut().find(|row| row.id == id) {
                                    row.selected = *checked;
                                    this.saved = false;
                                    cx.notify();
                                }
                            })))
                        .child(div().flex().flex_wrap().gap_2()
                            .child(div().min_w(px(180.)).flex_1().child(Input::new(&row.subnet)
                                .aria_label(locale.text("网段 CIDR", "Subnet CIDR"))
                                .prefix(div().text_color(muted).child(locale.text("网段", "Subnet")))
                                .disabled(busy || !row.selected)))
                            .child(div().min_w(px(148.)).flex_1().child(Input::new(&row.ip)
                                .aria_label(locale.text("要设置的 IPv4 地址", "IPv4 address to configure"))
                                .prefix(div().text_color(muted).child("IPv4"))
                                .disabled(busy || !row.selected))))
                }))
                .child(Input::new(&self.gateway).aria_label(locale.text("默认网关", "Default gateway"))
                    .prefix(div().text_color(muted).child(locale.text("默认网关", "Default gateway"))).disabled(busy || !selected))
                .child(div().text_sm().text_color(muted).child(locale.text("整张网卡只设置一个 IPv4 默认网关，留空表示不设置。", "Set one IPv4 default gateway for the adapter. Leave blank for no gateway.")))
                .child(Input::new(&self.dns).aria_label(locale.text("IPv4 DNS 服务器", "IPv4 DNS servers"))
                    .prefix(div().text_color(muted).child("DNS")).disabled(busy))
                .child(div().text_sm().text_color(muted).child(locale.text("DNS 可单独修改。多个地址用逗号或空格分隔。", "DNS can be edited independently. Separate addresses with spaces or commas.")))
                .child(div().flex().justify_end().child(Button::new("apply-ip-settings").primary()
                    .label(locale.text("检测冲突并应用", "Check conflicts and apply"))
                    .disabled(busy || !elevated)
                    .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)))))
            )
    }
}
