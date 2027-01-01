# Capswap 设计与开发指南

本文说明 Capswap 的键盘识别、映射读写、托盘联动和授权机制，并列出开发与验收入口。Linux 和 macOS 支持逐键盘操作，Windows 使用全机共享的设置，重启后对所有用户和键盘生效。

[安装和使用](usage.md) · [英文架构概览](architecture.md) · [硬件验收](testing.md) · [修改入口与验证](#修改入口与验证)

## 产品约束

Capswap 只交换物理 Caps Lock 和左 Ctrl，右 Ctrl 保持原样。典型场景是一台笔记本同时连接内置键盘和经显示器 KVM 接入的 HHKB。在 Linux 和 macOS 上，用户可以让内置键盘交换、HHKB 保持原样，也可以临时让所有键盘一起切换。应用不根据品牌、机型或操作系统猜测用户想要的布局。

下面五条约束决定了实现方式。

1. **显示可信。** 开关表示刚从设备读回的映射。读不到、存在歧义或映射异常时，显示原因，不能把未知画成关闭。
2. **按原生设置的范围操作。** 逐键盘后端无法区分设备时拒绝写入。换端口后允许出现新 ID，也接受同型号替换设备继承同一端口的配置。全机设置只显示一行。
3. **键位交给系统持久化。** Linux 通过 udev 在启动或热插拔时恢复。macOS 使用当前用户在本机的系统修饰键偏好，由系统在登录或重连时应用。Windows 重启时加载注册表中的扫描码映射。Capswap 不维护自己的持久化配置，退出托盘后设置仍然保留。固件和早期磁盘解锁界面不在保证范围内。
4. **联动只属于当前托盘进程。** 支持联动的平台每次启动都从独立模式读取当前映射。解除联动保留当前键位。
5. **保持交付简单。** CLI、Slint 托盘和受限提权入口共用一个二进制。Arch Linux 的安装、升级和卸载由包管理器负责。

## 三种状态

| 问题 | 数据来源 | 生命周期 | 谁可以改变它 |
| --- | --- | --- | --- |
| 此刻这两个键映射到什么 | `Keyboard.mapping`，CLI 的 `LIVE` | 当前设备或 HID 服务实例 | 驱动、udev、capswap 或其他改键工具 |
| 下次系统应用设置时是否请求交换 | `Keyboard.configured`，CLI 的 `SAVED` | Linux 的 udev 规则、macOS 的系统修饰键偏好或 Windows 的扫描码映射 | 显式设置、联动产生的设置或管理员修改规则 |
| 新接入的键盘应该跟随哪个值 | `Session.target` | 单个托盘进程 | 用户建立联动、改变联动目标或解除联动 |

三者允许暂时不同。`SAVED=on` 只说明当前设备有已保存的交换偏好，不能证明它已经生效。Linux 上 `LIVE` 反映物理设备的内核键位，keyd、桌面 XKB 或应用仍可能再次转换。检测到 keyd 虚拟键盘时仅提示，不接管其服务和配置。

| 读回结果 | CLI | 托盘与写入策略 |
| --- | --- | --- |
| 所有接口均为标准或交换后的键码对 | `off` 或 `on` | 按实际值显示开关。若已知设置与它不同，显示差异 |
| 同一把键盘的接口结果不一致 | `mixed` | 不显示开关。显式 `on` 或 `off` 可尝试统一，仍须逐接口预检 |
| 两个键中有其他自定义映射 | `custom` | 不显示开关，拒绝覆盖 |
| 设备消失、权限不足或查询失败 | `unknown` | 显示诊断。可申请只读验证，不用 `SAVED` 补值 |
| 只能读写重启后生效的设置 | `LIVE=unknown` | 显示保存值和重启后生效的操作按钮，隐藏实时开关 |

后端把额外的写入限制放进同一份快照的 `Keyboard.access`。例如，两把键盘的实时值分别为开和关，但系统只提供一个共享偏好键。后端返回 `WriteAccess::ReadOnly(reason)`，CLI 在最后一列注明原因，托盘显示禁用的开关和实测位置。其他后端即使没有保存层，也可以返回 `Writable`。真正执行时仍须重新枚举、选择和预检。

`ambiguous` 和 `restart_required` 是独立标志。前者禁用有歧义的选择，后者保持实测位置并禁用开关，另行显示重启后的目标。只有后端能判定是否需要重启。Linux 当前始终返回立即生效。

## 模块与调用路径

从 [main.rs](../src/main.rs) 进入。[platform/mod.rs](../src/platform/mod.rs) 在编译期选择 `Native`。[model.rs](../src/model.rs) 定义数据和接口，[app.rs](../src/app.rs) 负责授权分发和读取快照。只有托盘路径初始化桌面环境。

| 边界 | 职责 | 修改时保留的约束 |
| --- | --- | --- |
| `Platform` | 组装后端和授权实现，处理私有命令、管理命令和托盘启动 | 平台专用分支留在平台模块 |
| `Backend` | 枚举、匹配别名、查询映射、单设备或批量写入、报告联动能力 | 在执行端重新选择设备，不能依赖 UI 行号 |
| `Authorization` | 决定本地执行或委托，跟踪后台写入和只读验证 | 已委托的操作只执行一次，失败也不回到本地重复写入 |
| [CLI](../src/cli.rs) | 解析公开命令，格式化表格、结果和错误 | 支持没有图形会话的终端 |
| [Presenter](../src/tray/mod.rs) | 从快照导出可编辑状态，处理用户意图和联动 | 保持独立于窗口控件，可用模拟后端测试 |
| [Slint 视图](../src/tray/slint_view.rs) | 托盘注册、窗口、定时刷新、控件事件 | 点击只提交意图，等待读回后更新开关 |

`Platform::entry` 先区分普通请求、已处理的管理请求和受限请求。普通操作经 `Application::execute` 交给授权层。返回 `Dispatch::Local` 才执行 `Application::local`。CLI 和提权入口共用 `Action` 定义的操作名。Linux 和 Windows 分别校验受限参数，校验通过后直接执行本地操作，避免重复提权。

三个后端都按物理 Caps Lock、左 Ctrl 的顺序，将本平台的默认键码和实际目标键码交给 `Mapping::from_pair`。只有原位和完整互换允许写入。各平台自行校验原生格式并保留无关映射。Linux 和 macOS 还共用[设备名称清理、序列号筛选和指纹计算](../src/platform/identity.rs)，设备标识所用的硬件属性仍由各后端选择。

### 选择目标与批量操作

下表描述逐键盘后端。Windows 把所有键盘视作唯一的逻辑目标 [`system`](#windows-后端)。

| 操作 | 作用范围 | 决策位置 |
| --- | --- | --- |
| `list`、`status [ID]` | 全部或唯一匹配的键盘 | 只读。无匹配或多重匹配的指定 ID 报错 |
| `on`、`off`、`switch` 加 ID | 一把键盘 | 精确匹配 ID。`internal` 在 Linux 匹配 i8042，在 macOS 匹配内置键盘 |
| 写命令省略 ID | 恰好一把已识别键盘 | 零把或多把都报错 |
| `on --all`、`off --all` | 执行时已识别的全部键盘 | 一次授权，统一预检和写入。空集合报错 |
| `switch --all` | 同上 | 仅当所有实时值已知且相同时取反，混合状态要求明确选开或关 |

写入请求统一为 `Operation::Update(Action, Target)`。`Target::Only` 表示省略 ID，`Target::Id(id)` 表示显式指定，`Target::All` 表示一次批量操作。三者经过授权后仍保持原意。Linux helper 的命令行协议不变。

逐设备后端持锁重新枚举，再用 `Target::select` 选择目标。`Action::resolve` 只为 `switch` 读取实时值并取反。托盘根据已展示的值发送显式 `Action::Set`，避免授权等待期间再次取反。显式设置仍需后端预检。Linux 批量操作只影响执行时在线的键盘，不会改变另一个进程的联动目标。

CLI 查询以制表符分隔，列顺序为 `ID`、`SAVED`、`LIVE`、`KEYBOARD`。查询成功仍可能包含未知状态，调用方需要检查相应的列。读取 LIVE 失败的诊断写到 stderr。Linux 委托执行时由 helper 输出一次结果。Windows 提权进程没有共享输出流，由父进程读回保存值并输出一次结果。

## 联动交互

[link.rs](../src/tray/link.rs) 中的 `Session` 只保存待选状态、是否展开、当前目标、待确认目标和已见连接实例。没有联动前键位的副本。Linux 和 macOS 后端始终按键盘操作，由托盘把多个操作约束到同一目标。

| 当前情形 | 用户动作或事件 | 结果 |
| --- | --- | --- |
| 独立，所有键盘可编辑且读数相同 | 选择 Linked | 采用共同读数，不写设备或规则 |
| 独立，读数有开有关 | 选择 Linked | 提供 All on、All off、Cancel。选择期间行内容变化则取消本次选择 |
| 独立，存在不可编辑的键盘 | 选择联动 | 禁用入口，先解决读回、映射或身份问题 |
| 没有键盘 | 选择 Linked 并指定目标 | 只记住目标，等待设备，不发送空批次 |
| 选定统一值或切换联动开关 | 提交批次 | 本地写入成功后立即采用新目标。委托时暂存目标和提交时的连接实例，助手成功退出后采用，取消或失败则保留旧目标 |
| 联动，出现新连接 | 新实例首次可编辑 | 读数与目标不同时尝试一次单设备设置。每次刷新最多发出一次写入 |
| 联动，现有设备被外部修改或写入失败 | 下一次读取 | 展开差异，保留真实读数。当所有设备都可编辑时提供 Reapply to all |
| 联动 | 返回 Independent | 清空联动会话，保留各设备的当前映射和规则 |
| 任一模式 | 关闭面板或退出托盘 | 关闭面板仍刷新。Quit 结束会话，已生效的映射和规则保留 |

共享开关只有在非空集合内每一行都读到同一值时才显示。即使这个值与联动目标相反，开关也以读数为准。设备不同步时可检查每一行的状态。新连接按 `(id, instance)` 识别，写入前先标记已处理，避免失败后每秒弹窗。未验证的连接等到可编辑再判断。批次成功后，即使下一次枚举失败，已确认的目标也会保留。等待写入或无法读取时，界面不显示旧开关。

新连接第一次可编辑时，若 LIVE 已符合目标而 SAVED 恰好相反，托盘会多观察 3 秒。只有在此期间读到 LIVE 变成原先的 SAVED 且 SAVED 未变时，才自动请求一次修正。偏好改变、超时或已经尝试写入后，后续差异留给用户手动处理。

### 一次完整操作

假设内置键盘已交换，HHKB 未交换。选择 Linked 后点 All on，两把键盘的读数都变为 on，HHKB 获得自己的原生规则。此时拔掉 HHKB，保持 Linked 模式，关闭 All keyboards 下的交换开关。只有在线的内置键盘恢复正常。接下来有两种结果。

- 托盘仍联动时插回 HHKB，系统可能先按这把键盘自己的设置恢复交换。托盘观察到新实例后，若实时值仍为 on，就请求关闭交换，同时更新 macOS 修饰键偏好或删除 Linux 的交换规则。这个过程可能存在短暂差异。
- 先解除联动或退出托盘，再插回 HHKB，它仍沿用上次保存的交换规则。联动操作只更改执行时在线的键盘。

## Windows 后端

[Windows 后端](../src/platform/windows/native.rs) 通过 `SystemWide` 暴露 `system`。省略 ID、指定 `system` 或传入 `--all` 都操作同一个注册表值。读到的设置只代表下次重启时要加载的映射，无法据此判断当前映射或是否仍待重启。因此 `LIVE` 始终为 `unknown`，`switch` 在事务内对保存值取反。快照用 `WriteAccess::OnRestart` 表示可以修改重启后的设置。托盘显示保存值，点击按钮提交明确的开关目标，不启动联动会话。

[扫描码解析](../src/platform/windows/scancode.rs) 遵循 [微软的格式说明](https://learn.microsoft.com/en-us/previous-versions/windows/hardware/hid/keyboard-and-mouse-class-drivers#scan-code-mapper-for-keyboards)。只处理源键 Caps Lock（`003A`）和左 Ctrl（`001D`），按原顺序保留右 Ctrl（`E01D`）等其他源键的条目。值不存在表示关闭交换，格式错误或源键重复时报错，单向交换和这两个源键的自定义映射只读。

查询和已满足的显式设置无需提权。需要管理员权限时，[授权模块](../src/platform/windows/elevate.rs) 通过 UAC 启动同一程序的受限写入入口，托盘在工作线程等待。[注册表事务](../src/platform/windows/registry.rs) 重新读取 `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout` 下的 `Scancode Map`，只解析一次。已满足请求时跳过编码和写入，发生改动时逐字节核对再提交。移除最后一条映射时只删除该值。事务失败即停止。写入成功后提示重启，由用户决定重启时间，无需常驻服务。

## macOS 后端

[hid.rs](../src/platform/macos/hid.rs) 用 IOKit 枚举主用途为键盘的服务（Usage Page 1、Usage 6），跳过已标记的虚拟设备和复合键盘的多媒体接口。内置键盘用型号，外接键盘用型号和位置，缺少位置时尝试序列号摘要。注册表 ID 用于识别重连，也用于没有稳定标识的 `session:` 选择器。内置键盘缺少型号时用 `builtin:session:<registry>`，仍可通过 `internal` 匹配。CLI 的设备 ID 只用于定位当前连接。

**系统负责保存。** [saved.rs](../src/platform/macos/saved.rs) 调用系统设置使用的 MachineSettings 私有接口 `createKeyForKeyboard`，取得 `com.apple.keyboard.modifiermapping` 下的键盘偏好键。通过 [CFPreferences](https://developer.apple.com/documentation/corefoundation/cfpreferencessetvalue%28_%3A_%3A_%3A_%3A_%3A%29) 读写当前用户、当前主机的全局偏好。系统可能给不同端口上的同型号键盘分配同一个偏好键。设备 ID 重复时标记选择歧义。ID 各自唯一但共享偏好键时，两把键盘均为只读，各自的 LIVE 仍然可见。无法取得原生偏好键时，`SAVED` 显示 `unknown`，不推测键名。macOS 负责在登录和重连时恢复键位。Capswap 不写自有配置文件，不注册登录项。只有当前托盘会话启用联动时，Capswap 才会在重连后按联动目标调整键位。

枚举时对整个偏好域同步一次，成功后各键盘从同一份缓存读取。已找到偏好键且尚未保存过修饰键时，`SAVED` 为 `off`。如果系统偏好无法读取，或其中已有这两个键的自定义映射，托盘仍显示能读到的实时值，但禁用该键盘的开关和涉及它的批量操作。联动期间新接入的键盘会等到可编辑时才判断是否跟随。

**实时映射。** Simple 客户端能枚举键盘，但只允许访问部分属性。后端动态查找 `IOHIDEventSystemClientCreateWithType`，优先使用 [Passive 客户端](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/HID/Headers/HIDEventSystemClient.h#L35-L56) 读写设备属性，无法创建时退回 Simple。两种方式都不订阅按键事件。

优先读取当前服务的 `HIDKeyboardModifierMappingPairs`，空数组表示默认映射。仅在主属性返回 `NULL` 时，才检查同一服务的 `ServiceFilterDebug`。要求唯一的 [IOHIDKeyboardFilter 记录](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/IOHIDEventSystemPlugIns/IOHIDKeyboardFilter.mm#L2755-L2792) 同时包含修饰键和用户映射两张表。过滤器只提供 `Src` 和 `Dst`，无法保留其他修饰键字典中的额外字段，因此存在这类条目时拒绝通过过滤器重建整张表。两个来源都无法核实时保留 `unknown` 并阻止写入。清空后的验证使用相同规则。

直接查询时允许缺少可选属性 `UserKeyMapping`。Caps Lock 和左 Ctrl 的 HID 值分别为 `0x700000039` 和 `0x7000000e0`。保留右 Ctrl 等其他源键的原始字典。Apple 的 [HID 过滤器](https://github.com/apple-oss-distributions/IOHIDFamily/blob/777ccd9698845aadf711e32d843c8c9b777431d9/IOHIDEventSystemPlugIns/IOHIDKeyboardFilter.mm#L1708-L1716) 在修饰键映射之后应用 `UserKeyMapping`。若该属性另行改动了这两个源键中的任何一个，报告冲突并拒绝叠加交换。

[写入流程](../src/platform/macos/mod.rs) 对当前可执行文件加咨询锁，串行化同一安装的写操作。重新枚举并预检所有目标的实时映射和系统偏好，分别保留两者的无关条目。先写入并核实实时值。覆盖或回滚每份系统偏好前重新同步并检查当前值，写入时同步，最后统一同步并复查所有目标。关闭交换后若不再有其他条目，就删除该键盘的系统偏好键。失败时反向尝试恢复两层原值，跳过其他程序已改动的映射。IOKit 和 CFPreferences 之间没有原子提交保证。

## Linux 后端

### 四种设备标识

[discovery.rs](../src/platform/linux/discovery.rs) 扫描 `/sys/class/input/event*`，检查能力位、总线和硬件父节点。单把复合键盘可能暴露多个事件节点。发现逻辑排除没有硬件父节点的 keyd 虚拟设备，也排除同时报告 X 和 Y 相对位移的鼠标类节点。某些复合设备可能因此无法识别。

| 标识 | 用途 | 示例或约束 |
| --- | --- | --- |
| 物理父节点 | 把本次枚举中属于同一设备的多个接口归组 | 同名或同序列号的两把 USB 键盘仍是两组 |
| `Keyboard.id` | CLI 选择和托盘点击定位 | 普通 USB 包含型号、控制器和端口信息，可附加序列号摘要。`eventN` 不作为 ID |
| `selectors::key` 的指纹 | 选择持久规则文件名 | 普通 USB 去掉序列号后缀，接收器子设备保留子 ID。指纹冲突时拒绝操作 |
| `Keyboard.instance` | 区分同一 ID 的两次连接 | 由本次 sysfs 节点路径生成，供托盘识别快速重连，不持久化 |

[selectors.rs](../src/platform/linux/selectors.rs) 为每个节点交叉核对 sysfs 和 `/run/udev/data/c<major>:<minor>`。规则文件名帮助定位文件，决定匹配范围的是规则正文。硬件属性只允许受限字符集，不能把设备名称、CLI 参数或未经校验的字符串拼进规则。

| 设备 | 原生匹配条件 | 边界 |
| --- | --- | --- |
| AT Set 2 | 总线、`phys` 和 translated/raw 类型 | `internal` 是此类设备的别名。没有覆盖任意 I²C 内置键盘 |
| 普通 USB HID | 输入设备厂商和产品、控制器、根集线器版本、端口链和接口 | 优先使用 `ID_PATH_WITH_USB_REVISION`。仅有 `ID_PATH` 时另行匹配 Linux 根集线器，避免 USB 2 与 USB 3 路径重叠 |
| 接收器下独立的 HID 子设备 | USB 路径和子设备的 `uniq` 等 | 必须能识别独立子设备且标识可用 |
| 蓝牙 HID | 总线、厂商、产品和 `uniq` | 缺少可用标识时不推测身份 |

透明 KVM 暴露真实设备及端口链。KVM 若只暴露一个模拟键盘，后端只能控制这个端点。交换两把同型号普通 USB 键盘的插口时，持久化配置跟随端口。

### 即时写入与持久化

[evdev.rs](../src/platform/linux/evdev.rs) 和规则生成器共用 `scancodes`。扫描码定位物理键，Linux 键码决定其含义。顺序始终为物理 Caps Lock、物理左 Ctrl。

| 设备类型 | Caps Lock 扫描码 | 左 Ctrl 扫描码 |
| --- | --- | --- |
| AT Translated Set 2 | `0x3a` | `0x1d` |
| AT Raw Set 2 | `0x58` | `0x14` |
| HID | `0x70039` | `0x700e0` |

正常键码对为 `[58, 29]`，交换后为 `[29, 58]`。通过 `EVIOCGKEYCODE` 读取，`EVIOCSKEYCODE` 写入，`EVIOCGKEY` 检查目标键是否按下。无需读取按键事件流、独占输入设备或注入事件。

一次写入从 [linux/mod.rs](../src/platform/linux/mod.rs) 的 `update` 开始，单设备与批量共享流程。

1. 检查 root 身份，锁定规则目录。重新枚举并解析目标，对 `switch` 读取实时值并计算目标。
2. [rules.rs](../src/platform/linux/rules.rs) 为所有目标准备变更。`on` 需要可安全生成的规则。`off` 只删除可识别的规则，文件不存在时仍可恢复内核键位。
3. 打开全部目标节点，核对字符设备号和 sysfs 实例。先检查每个节点的原始键码，拒绝自定义映射。需要改动且目标键仍按下时停止。
4. 逐键修改，把每次成功的写入记录在内存中，然后读回全部节点。即使当前键位已经符合要求，也继续处理持久化差异。
5. 通过 [files.rs](../src/platform/linux/files.rs) 写入并同步临时文件，再原子替换对应规则，或删除已关闭的规则。若文件有变化，同步目录并调用一次 `/usr/bin/udevadm control --timeout=10 --reload`。

**失败处理。** 预检失败不改键。部分写入或读回失败时，按相反顺序恢复每次成功修改前的键码。文件发布或重载失败时，先尽力还原已发布的规则并重新加载，再回滚键码。目录锁只串行化遵守该锁的写入。拔线、断电、进程终止和外部写入都可能打断恢复，跨设备没有原子提交保证。出错后重新查询两列状态，不能直接假定所有设备已还原。

### 冷启动与热插拔

唯一的键位持久化载体是 `/etc/udev/rules.d/90-capswap-<fingerprint>.rules`。当 systemd-udev 处理匹配的输入设备 `add` 事件时，它设置两个 `KEYBOARD_KEY_*` 属性并调用 `keyboard` 内置功能。重载只让新规则可用于后续事件，当前设备由上面的 evdev 路径即时处理。无需触发全系统设备事件，也无需在 udev 中启动 capswap。

生成和识别规则时要注意以下三点。

- 同一行上的多个父节点匹配条件必须在同一祖先上成立。USB 设备只有 `ID_PATH` 时，需要把根集线器条件与输入设备条件拆成两行。
- `IMPORT{builtin}="keyboard"` 在单独一行执行，前一行先设置键码和带指纹的事件标记。同一行的匹配操作会早于属性赋值执行。
- 当前用生成文本逐字确认文件归属。缺失为 `SAVED=off`，完全一致为 `on`，不可读、不安全或不一致为 `unknown`。同名但内容不同的文件不会被覆盖或删除。更改注释、空格、排序、路径匹配或指纹算法时，要验证已生成的规则仍可被识别和关闭。指纹变化可能导致程序找不到仍在生效的规则，正文变化可能导致内容比对失败。

## 授权与快照

[access.rs](../src/platform/linux/access.rs) 和 [prompt.rs](../src/platform/linux/prompt.rs) 处理授权。[admin.rs](../src/platform/linux/access/admin.rs) 独立处理管理员的 grant / revoke。普通命令、受限 helper 和本地授权配置有不同的权限边界。

| 入口 | 行为 |
| --- | --- |
| 普通用户，无免密授权 | 查询优先本地只读。需要时手动验证，写入经 polkit 认证 |
| 已授权的本地活动用户 | CLI 和托盘可委托已安装的 helper。每次写入仍经 polkit 检查 |
| root CLI | 在当前二进制直接执行。适合只读核对刚编译的后端 |
| `__manage` | 校验有效 UID 和受限参数。只允许查询、只读 watch、单键盘或批量改键。不能提交任意程序、设备路径或授权管理命令 |

[软件包策略](../packaging/linux/io.github.yslib.capswap.policy) 绑定固定程序路径和第一个参数 `__manage`。[本地规则模板](../src/platform/linux/access/49-capswap.rules.in) 将授权限定为指定用户在本地活动会话中以 root 运行已安装程序的受限入口。免密授权覆盖该账户在这个会话中运行的所有进程。`/etc/capswap/access` 只记录 UID 和已安装程序路径，供前端决定何时请求委托。它不存键位，也不授予权限。

托盘写入与状态读取分开。写入使用短生命周期 helper，`Application::pending` 返回等待状态时隐藏开关，助手成功后再读取快照。[watch.rs](../src/platform/linux/watch.rs) 的高权限只读进程只向管道输出快照，不接受命令。每轮查询前记录 `CLOCK_BOOTTIME`，查询后等待 750 ms。前端只保留最新快照，要求采样开始时间晚于写入结束后的失效点，且距当前不足 2 秒。等待时显示 `Verifying`，避免延迟到达的快照覆盖当前状态。

关闭面板后托盘仍每秒刷新。托盘持有 Presenter 和联动会话，只保留面板的弱引用。Wayland 隐藏窗口时会销毁原生窗口，重新打开时创建新面板以保持尺寸限制。即使快照没变化也要渲染一次。失败的写入不会自动重试，但不同的新连接可能各自触发一次授权。修改授权或升级软件包后需重启托盘，结束已获授权的读取进程。Linux 的 [tray.rs](../src/platform/linux/tray.rs) 通过会话总线等待 StatusNotifierWatcher 出现，具体注册与窗口由 Slint 管理。

## 平台扩展

在 [platform/mod.rs](../src/platform/mod.rs) 选择 `Native`，按实际映射范围选择后端。`Platform::application` 只组装对象，`Backend::link_capability` 只报告能力，两者都要能在无设备权限和图形会话的情况下运行，保证 `--help` 可用。

| 能力 | 前端行为 | 后端责任 |
| --- | --- | --- |
| `IndependentOnly` | 逐把显示，不提供联动入口 | 默认能力。实现 `Backend`，对不支持的批量请求明确报错 |
| `Switchable` | 可在独立和联动间切换 | Linux 和 macOS 使用。`Backend::update` 在一次事务中处理一个或全部目标，联动策略留在托盘 |
| `LinkedOnly` | 固定显示一个共享设置或诊断 | Windows 使用。用 `SystemWide<S>` 包装一个系统设置，无需枚举物理键盘或跟踪热插拔 |

### 接入一个系统级设置

[system_wide.rs](../src/platform/system_wide.rs) 将系统设置表示为唯一的逻辑键盘 `system`。`capswap on`、`capswap on system` 和 `capswap on --all` 都只执行一次写入。其他 ID 会在进入写事务前被拒绝。CLI 帮助和托盘会自动适配这个范围。

平台只需为原生设置实现 `SystemSetting` 的两个方法。

1. `read` 返回 `State`，分别报告 `configured`、`mapping`、`access` 和 `restart_required`。无法核实实时值时返回带原因的 `Mapping::Unknown`。
2. `update` 在原生写事务内对正在编辑的映射调用一次 `resolve`，获得目标值。解析失败就终止。后端还要检查原生数据、保护无关映射、写入并报告 `ApplyResult`。需要重启时返回 `RestartRequired`，后续快照仍由系统状态决定，不缓存预期值。

### 授权与桌面集成

快速、无需弹窗的本地操作可直接使用 `Direct`。需要提权或异步执行时，实现 `Authorization`，后台写入用 `pending` 报告进度。仅在支持额外的只读验证时返回 `Verification::Local { can_verify: true }` 并实现 `verify`。只支持下次重启设置的后端提供单独的操作按钮。桌面初始化分别放入 `Platform::prepare_tray` 和 `Platform::tray_created`。Linux 在创建图标前等待托盘宿主，创建后、窗口显示前设置 XDG 应用 ID。

## Arch Linux 打包与安装

[Cargo.toml](../Cargo.toml) 中 Slint 采用 winit、软件渲染和内置系统托盘。release 使用体积优先优化、LTO、单个代码生成单元、符号剥离和 panic abort。约 10.5 MiB 是当前 Arch 二进制的参考体积，具体数值随工具链变化。评估新依赖时用同一工具链比较最终可执行文件，单独记录压缩包大小。替换 UI 时保留 Presenter 的事件、快照和读回约束。

在 x86_64 Arch Linux 上，用普通用户在仓库根目录运行 `cargo xtask package`。[xtask](../xtask/src/main.rs) 调用 [Linux 暂存模块](../xtask/src/linux.rs) 构建单个可执行文件并生成 `usr/` 目录树。[Arch 适配器](../xtask/src/arch.rs) 启用 RELR，计算归档校验和，渲染 [PKGBUILD](../packaging/arch/PKGBUILD.in)，再调用 `makepkg`。打包完成后，终端最后一行会打印 `target/dist/` 下的实际包路径。

- **安装、升级和重装**都使用 `sudo pacman -U` 加本次构建输出的包路径。更新前退出托盘，完成后重新启动。软件包提供 `/usr/bin/capswap`、桌面入口、图标、许可证和 polkit action。设备规则和本地授权由 Capswap 写入 `/etc`，更新时保留。详见 [安装步骤](usage.md#install-on-arch-linux)。
- **卸载**使用 `sudo pacman -R capswap`。如果要恢复默认键位或撤销免密授权，请在卸载前处理。卸载后保留的 udev 规则仍然生效。详见 [卸载步骤](usage.md#uninstall)。

## 修改入口与验证

| 要改的行为 | 先看哪里 | 关键回归场景 |
| --- | --- | --- |
| CLI 语法、批量操作 | [model.rs](../src/model.rs)、[app.rs](../src/app.rs)、[CLI 集成测试](../tests/cli.rs) | 空选择、多设备省略 ID、混合状态取反、受限参数和重复执行 |
| 托盘与联动 | [Presenter 测试](../src/tray/tests.rs)、[link.rs](../src/tray/link.rs) | 取消、授权失败、同时到达、同 ID 快速重连、外部修改、解除联动零写入 |
| Windows 全机设置 | [扫描码与模拟事务测试](../src/platform/windows/tests.rs)、[真机验收](testing.md#windows) | 保留无关映射、拒绝冲突、读回失败、取消授权、重启和还原 |
| 新键盘或选择器 | [discovery.rs](../src/platform/linux/discovery.rs)、[selectors.rs](../src/platform/linux/selectors.rs) | 同型号同序列号、复合接口、端口变化、USB 根集线器版本、属性特殊字符 |
| 写入与原生规则 | [evdev.rs](../src/platform/linux/evdev.rs)、[rules.rs](../src/platform/linux/rules.rs) | 第二个键写入失败、读回不符、规则冲突、重载失败、撤销部分写入 |
| 提权与读取 | [access.rs](../src/platform/linux/access.rs)、[watch.rs](../src/platform/linux/watch.rs) | 无授权、取消、管道断开、写入前的快照延迟到达、安装版本不同 |
| 软件包 | [Linux 暂存测试](../xtask/src/linux.rs)、[验收清单](testing.md) | 只含一个可执行文件，包内无本地授权或 udev 规则，升级保留已有设置 |

在仓库根目录执行 `cargo xtask check`，覆盖格式、Clippy 和工作区测试。各平台都会运行模拟 macOS 事务和 HID 判定测试，原生字典测试仅在 Mac 上运行。Linux 选择器测试在可用时调用 `udevadm verify`。只检查规则语法不能证明设备会匹配或驱动接受写入。调试时可先运行以下命令，不会安装应用或修改键位。

```sh
cargo xtask check
cargo build --release --locked
./target/release/capswap list
sudo ./target/release/capswap status
```

**区分工作树构建与已安装程序。** 本地有免密授权时，从工作树启动的 CLI 或托盘也可能把请求委托给已安装的 `/usr/bin/capswap`。上面的最后一条只读命令直接运行当前构建。对比已安装版本时分别记录命令路径以及 `SAVED` 和 `LIVE`。

没有外接键盘时，x86_64 Arch 用户可用普通账户运行 [`bash tests/linux-vm.sh`](testing.md#two-usb-keyboards-without-extra-hardware)。它在临时虚拟机中用 Linux 驱动和 systemd-udevd 测试 AT 键盘、两把同型号同序列号的 USB 键盘、重连与回滚。测试不会把主机键盘传入虚拟机。

涉及设备、权限或打包的变更，按 [各平台验收清单](testing.md) 分别验证模拟测试、真实键盘和实际桌面。特别检查关闭托盘后重新插拔、普通登录界面、VT、KVM 切换及相同型号键盘的独立性。记录哪些场景用模拟设备完成，哪些在真机上通过。
