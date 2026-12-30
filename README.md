# 小猫和鱼

小猫和鱼是一款 Windows 网络工具，集局域网设备发现、被动二层监听和本机网卡 IPv4 配置于一体。源码公开，非商业使用免费。桌面端使用 Rust、GPUI 和 GPUI Kit。技术栈参照 Argus，设备发现参考 ThopterIoT。 [Argus](https://github.com/Ray-lea/Argus) · [ThopterIoT](https://github.com/MentatNOC/ThopterIoT)

## 小猫和鱼的特点

- **多协议发现，结果汇总到同一张表。** ARP、ONVIF、SSDP 和 mDNS 的结果按网卡和 IPv4 地址合并，再补充 NBNS 主机名和常用 TCP 开放端口。设备名称和主机名分列，多个来源的字段优先显示 ONVIF，悬停可看其他来源。MAC 厂商可离线查询。
- **本机网卡没有 IPv4 地址时也能查设备。** 二层监听使用 Npcap，被动观察所选网卡收到的 ARP 和以太网广播、组播帧。表格按 MAC 和 VLAN 汇总，设备未声明 IP 时也可显示已观察到的 MAC 和发现方式。
- **从观察网段直接配置本机地址。** 在二层监听页打开「设置 IP」，勾选要配置的网段，为同一网卡添加多个静态 IPv4 地址。支持复用可用的 DHCP 租约地址、应用前检测地址冲突，以及单独设置 DNS。每张网卡可通过抽屉配置一个 IPv4 默认网关。
- **面向现场排查的表格操作。** 两张设备表支持字段筛选、列排序、拖动列宽和按当前结果导出 CSV。双击 IP 或 MAC 即可复制。局域网主动扫描可选多个已有地址，单选时可用 CIDR 或起止地址限定范围。

## 界面截图

以下截图由应用界面渲染，网卡和设备记录均为示例数据。

### 局域网设备发现

一张表查看设备名、主机名、开放端口和发现来源。

![局域网设备发现，展示不同协议汇总后的设备表](docs/screenshots/lan-discovery.png)

### 二层设备监听

按 MAC 和 VLAN 查看观测结果，表中包含尚未声明 IP 的设备。

![二层设备监听，展示 MAC、VLAN、已观测 IP 和发现方式](docs/screenshots/layer2-listener.png)

### 网卡 IPv4 配置

在右侧抽屉挑选要配置的网段，核对建议地址、默认网关和 DNS。

![设置 IP 抽屉，展示 DHCP 租约、推断网段和候选地址](docs/screenshots/ip-configuration.png)

<details>
<summary>语言、外观与权限设置</summary>

![设置页面，展示语言、主题、字体和管理员权限选项](docs/screenshots/settings.png)

</details>

## 和其他网络工具怎么选

几款扫描器的设备发现能力有交集。选工具时，可以先确定要完成的是设备盘点、从二层观察到配置本机网卡，还是逐包分析。

| 工具 | 适合的工作 | 获取与许可 |
| --- | --- | --- |
| **小猫和鱼** | Windows 局域网 IPv4 设备盘点、摄像机和 IoT 识别、无本机 IPv4 时的被动二层监听、配置本机多网段地址 | 源码公开，非商业使用免费，商业使用须另行授权。局域网发现无需 Npcap，二层监听和设置 IP 的 ARP 检查需要 Npcap。 [许可证](LICENSE) |
| **SoftPerfect Network Scanner** | 更广的 IPv4/IPv6 资产盘点与自动化。官网列出 ONVIF、UPnP、mDNS、WMI、SNMP、共享目录发现、设备历史和差异报告，也提供命令行工具。 | 商业授权。官网提供不限试用时长、最多显示 20 台设备的试用。 [官方功能与截图](https://www.softperfect.com/products/networkscanner/) |
| **ThopterIoT** | 一次性发现 IP 摄像机和 IoT 设备。使用 ARP、ONVIF、SSDP、mDNS、NetBIOS 和轻量 TCP 探测，支持离线 OUI、CSV/JSON 导出和无界面扫描。 | 扫描器免费、Apache-2.0，Windows 发布版可免安装使用。 [官方仓库与说明](https://github.com/MentatNOC/ThopterIoT) |
| **MiTeC Network Scanner** | Windows 网络与主机信息盘点。官网列出 IPv4/IPv6、ARP、mDNS、WS-Discovery、SNMP、SMB、WMI 等来源，以及网卡属性视图。 | 官网列出 Basic 和 Professional 授权，试用或未注册版本适用非商业条款。 [官方功能与截图](https://www.mitec.cz/mns.html) · [许可条款](https://www.mitec.cz/support.html) |
| **Wireshark** | 实时抓包与离线协议分析。适合逐帧查看 ARP、DHCP、VLAN 等协议字段，使用显示过滤器定位问题，也有端点统计。 | 免费，GNU GPL v2，支持 Windows、macOS、Linux 等平台。 [官方功能](https://www.wireshark.org/about.html) · [主窗口截图](https://www.wireshark.org/docs/wsug_html_chunked/ChUseMainWindowSection.html) · [许可说明](https://www.wireshark.org/faq.html) |

小猫和鱼的主动扫描覆盖 IPv4 和一组常用 TCP 端口。需要 Windows 主机硬件、共享目录或交换机 SNMP 数据时，SoftPerfect 和 MiTeC 提供更丰富的查询方式。需要分析一帧数据包的完整协议内容时，可使用 Wireshark。

## 许可

本项目的原创代码和图标采用 PolyForm Noncommercial License 1.0.0，允许按协议用于非商业目的。商业使用须另行获得作者授权。第三方组件和随附数据适用各自的许可。 [查看完整协议](LICENSE) · [IEEE 数据许可](assets/ieee/LICENSE)

## 安装

[下载 Windows x64 MSI](https://github.com/Waitfish/catandfish/releases/latest/download/CatAndFish-windows-x64.msi) · [发布说明和 SHA-256 校验文件](https://github.com/Waitfish/catandfish/releases/latest)

在 Windows 10 或更新版本的 x64 电脑上双击 MSI。选择安装目录后点击「安装」。完成页可选择打开「小猫和鱼」，默认不勾选，也可稍后从开始菜单打开。

## 启动

需要 Rust 1.100 或更新版本、Windows MSVC 工具链，以及安装了 Windows SDK 的 Visual Studio C++ Build Tools。

```powershell
cargo run --locked
```

在 Windows PowerShell 中运行 `./installer/build-msi.ps1` 可生成本地安装包，产物位于 `target/installer`。在 GitHub Actions 手动运行「Windows MSI」可生成测试安装包。推送与 `main` 上 `Cargo.toml` 版本一致的 `vX.Y.Z` 标签时，GitHub 会构建 MSI，验证静默安装和卸载，并将 MSI 和 SHA-256 校验文件发布到 Releases。 [Windows MSI 工作流](.github/workflows/release.yml)

## 设置

顶部标签栏包含「局域网设备发现」「二层设备监听」和「设置」。两个设备页各自保留搜索词和表格状态。

「语言与外观」支持简体中文、English、跟随系统，浅色或深色主题，以及字号、界面字体和等宽字体。等宽字体用于 IPv4、MAC 和开放端口列。设置会立即应用并保存在 `%LOCALAPPDATA%\CatAndFish\settings.json`。此前保存的 Blenny 设置也可以读取。

「权限」显示当前运行权限，支持立即以管理员身份重启，也可以选择启动时请求管理员权限。Windows 会显示 UAC 授权提示。

## 二层设备监听

在「二层设备监听」选择网卡，再点击「开始监听」。这一页在打开时检查 Npcap。未安装时可自行下载安装，完成后点击「重新检测 Npcap」。局域网 IP 扫描无需 Npcap。 [Npcap 官网](https://npcap.com/#download)

监听网卡无需配置 IPv4 地址。小猫和鱼被动观察到达该接口的 ARP 和以太网广播、组播帧，按 MAC、VLAN 合并记录。设备未声明 IP 时，IP 列显示「未观测到」。ARP 探测和 DHCP 请求中的候选地址不会当作当前 IP。最近出现的时间以本次监听开始为零点。监听期间不会发送探测包。

二层设备表支持关键词筛选、列头排序和拖动列宽。可以用 `vlan:42` 或 `via:ARP` 精确筛选，并按当前筛选和排序导出 CSV。监听期间也可导出，内容以点击时的表格为准。

点击「设置 IP」可在右侧抽屉给所选网卡添加静态 IPv4 地址。勾选要设置的网段，核对地址、掩码和唯一的默认网关，再应用设置。仅从监听地址推断的网段可修改掩码。应用时使用 ARP 检查地址冲突，需要以管理员权限运行。DHCP 网卡有可用租约时会优先建议使用已获得的地址，应用 IP 地址会切换为静态。DNS 可独立修改。

## 发现设备

1. 在网卡下拉框勾选一个或多个 IPv4 地址。单选时可填写前缀长度（如 `24`）、IPv4 CIDR（如 `192.168.31.99/28`）或起止地址（如 `192.168.31.2~192.168.31.22`），留空使用网卡子网。多选时按各自子网扫描。悬停在范围输入框上可预览实际的起止地址。每个范围最多包含 65,536 个地址，且须位于对应网卡的子网内。
2. 点击「开始扫描」。各子网依次扫描，每个子网上 ARP、ONVIF WS-Discovery、SSDP 与 mDNS 并行运行。同一网卡上的同一 IPv4 地址合并为一行，随后对已发现的地址查询 NBNS 主机名与常用 TCP 开放端口。扫描期间可停止并保留已发现的设备。
3. 双击 IP 或 MAC 可复制对应地址，二层设备监听也支持此操作。点击列头排序，拖动列分隔线调整宽度，或在筛选框输入关键字。可用 `port:443` 匹配指定开放端口，也可用 `via:ONVIF` 匹配发现方式。导出 CSV 会使用当前筛选和排序结果。

ARP 通过 Windows IP Helper API 查找同链路 IPv4 设备。ONVIF、SSDP 和 mDNS 在所选网卡上发送组播发现请求，只纳入扫描范围内的结果。TCP 使用连接成功确认固定的常用端口，端口列表见 `src/tcp.rs`。

表格分别显示设备名称和主机名。多来源字段优先显示设备报告的 ONVIF 值，悬停可查看来源和其他不同的值。ONVIF 没有主机名时，依次使用 mDNS 和 NBNS。厂商可回退到 IEEE 注册表的 MAC 匹配结果。

离线厂商表源自 IEEE Registration Authority 的 MA-L、MA-M 和 MA-S 注册表。项目内使用 ThopterIoT 在提交 `a1c1748dab55235d5f188fcbe353468173f40395` 中整理的 [数据快照](https://github.com/MentatNOC/ThopterIoT/blob/a1c1748dab55235d5f188fcbe353468173f40395/src/Thopter.Discovery/Oui/oui.tsv)。随表附带 [Apache-2.0 许可](assets/ieee/LICENSE) 和 [原项目 NOTICE](assets/ieee/NOTICE)。

`src/main.rs` 管理标签页。`src/dashboard.rs` 和 `src/device_table.rs` 管理扫描界面与表格，`src/discovery.rs` 管理网卡、地址范围和后台发现。`src/layer2.rs` 处理二层观察数据，`src/ip_config.rs` 和 `src/ip_config.ps1` 负责网卡 IPv4 配置。
