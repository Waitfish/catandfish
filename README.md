# 小猫和鱼

Windows 网络工具。桌面端使用 Rust、GPUI 和 GPUI Kit，沿用 [Argus](https://github.com/Ray-lea/Argus) 的技术栈。扫描交互参考 [ThopterIoT](https://github.com/MentatNOC/ThopterIoT)。

## 许可

本项目的原创代码和图标采用 PolyForm Noncommercial License 1.0.0，允许按协议用于非商业目的。商业使用须另行获得作者授权。第三方组件和随附数据适用各自的许可。 [查看完整协议](LICENSE) · [IEEE 数据许可](assets/ieee/LICENSE)

## 安装

在 Windows 10 或更新版本的 x64 电脑上双击 MSI。选择安装目录后点击「安装」。完成页可选择打开「小猫和鱼」，默认不勾选，也可稍后从开始菜单打开。要重新生成安装包，在 Windows PowerShell 中运行 `installer/build-msi.ps1`，产物位于 `target/installer`。

## 启动

需要 Rust 1.100 或更新版本、Windows MSVC 工具链，以及安装了 Windows SDK 的 Visual Studio C++ Build Tools。

```powershell
cargo run --locked
```

## 设置

顶部标签栏在「局域网设备发现」和「设置」之间切换。切换标签会保留扫描状态、设备结果和表格设置。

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

`src/main.rs` 管理标签页。`src/dashboard.rs` 和 `src/device_table.rs` 管理扫描界面与表格，`src/discovery.rs` 管理网卡、地址范围和后台发现。网卡 IPv4 修改及辅助地址管理留待后续版本。
