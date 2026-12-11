<p align="center"><img src="docs/previews/logo.png" width="96" height="96" alt="MeterNest 标志"></p>

# MeterNest

MeterNest 用来查看本机 Codex 和 Claude Code 账号的剩余额度，以及 WorkBuddy 的积分和模型倍率。MeterNest 常驻 macOS 菜单栏。点击 M 图标可打开额度速览。

## 安装与使用

适用于 **Apple 芯片（arm64）** 的 Mac，最低支持 **macOS 13.0 Ventura**。

使用 Homebrew 安装，或从 [GitHub Releases](https://github.com/mishkang/MeterNest/releases/latest) 下载 macOS ARM64 DMG。

```sh
brew install --cask mishkang/tap/meternest
```

手动安装步骤如下。

1. 打开下载的 `MeterNest_<版本>_aarch64.dmg`。
2. 将 `MeterNest.app` 拖入「应用程序」，再从「应用程序」启动。
3. 安装完成后，在 Finder 中推出安装镜像。

MeterNest 启动后常驻菜单栏。点击 M 图标打开额度速览，再次点击或按 Esc 收起。右键图标可以刷新数据、进入设置或退出应用。关闭设置窗口后，MeterNest 继续在后台运行。

## 界面预览

预览中的账号、额度、积分、公开动态和任务记录均为测试数据。

### macOS 状态栏

<a href="docs/previews/macos-menu-bar.png"><img src="docs/previews/macos-menu-bar.png" width="360" alt="M 图标分别显示 Codex 64% 和 WorkBuddy 3,399.58 积分"></a>

在「显示与启动」里开启「在图标右侧显示数值」，可选择在 M 图标旁显示 Codex 额度或 WorkBuddy 积分。

### 额度速览

| Codex 额度速览 | Claude Code 额度速览 | WorkBuddy 积分速览 |
| --- | --- | --- |
| <img src="docs/previews/codex.png" width="270" alt="Codex 的 5 小时额度、周额度和公开动态"> | <img src="docs/previews/claude.png" width="270" alt="Claude Code 的 5 小时额度、周额度、Fable 周额度和公开动态"> | <img src="docs/previews/workbuddy.png" width="270" alt="WorkBuddy 的积分余额和有效积分明细"> |

### 设置窗口

| Codex 账号 | Codex 预热 |
| --- | --- |
| <a href="docs/previews/codex-accounts.png"><img src="docs/previews/codex-accounts.png" width="350" alt="Codex 模拟账号列表、额度和本机账号导入入口"></a> | <a href="docs/previews/codex-automation.png"><img src="docs/previews/codex-automation.png" width="350" alt="从账号菜单打开的独立 Codex 预热设置"></a> |

| 显示与启动 | 刷新与网络 |
| --- | --- |
| <a href="docs/previews/display-startup.png"><img src="docs/previews/display-startup.png" width="350" alt="显示来源、菜单栏、登录启动和界面语言设置"></a> | <a href="docs/previews/refresh-network.png"><img src="docs/previews/refresh-network.png" width="350" alt="刷新间隔及代理设置"></a> |

| 自动任务 · WorkBuddy 签到 | 关于 |
| --- | --- |
| <a href="docs/previews/automation.png"><img src="docs/previews/automation.png" width="350" alt="WorkBuddy 签到通知、每日自动签到和手动签到"></a> | <a href="docs/previews/about.png"><img src="docs/previews/about.png" width="350" alt="MeterNest 关于页面与版本信息"></a> |

## 额度速览

| 来源 | 可查看的信息 |
| --- | --- |
| Codex | 本机账号、套餐、各额度窗口的剩余比例与恢复时间，以及可用重置次数（若客户端提供）。 |
| Claude Code | 本机账号、套餐、5 小时与周额度的剩余比例和恢复时间。账号返回 Fable 专属额度时，额外显示「Fable 周额度」。 |
| WorkBuddy | 本机账号、剩余积分、积分明细和模型倍率。 |
| 公开额度动态 | Codex 和 Claude Code 均可查看公开动态，每页 3 条。Codex 的新动态及状态变更会触发系统通知，同一动态的每个状态只提醒一次。 |

WorkBuddy 的「有效期内」明细优先展示还有余额的积分，同组内按到期时间从近到远排序。已用完但仍在有效期内的记录排在后面，也可另查看「已过期」明细。「模型」页展示积分倍率和限时优惠。

Codex 查询需要本机已安装并登录 Codex 客户端或 CLI。macOS 上的 WorkBuddy 查询沿用本机客户端的登录状态，优先通过已安装客户端的运行时查询。使用本机通信接口回退时，需要 WorkBuddy 正在运行。第三方公开动态仅供参考，不能用于判断个人账号是否已重置。

### Claude Code 本机额度

MeterNest 优先使用 Claude Code CLI 留在本机的额度缓存，并可通过已登录的 `claude` 命令读取个人额度。只有 Claude 桌面版登录时，MeterNest 目前无法读取个人额度。安装并登录 CLI 后，可先在 Claude Code 中用 `/usage` 确认账号额度，再回到 MeterNest 刷新。[Claude Code 官方安装说明](https://code.claude.com/docs/en/overview)

Claude Code 的公开动态可独立浏览。列表简介与状态取自详情页，打开详情可查看到账时间、覆盖范围和消息来源。Codex 公开动态来自 Codex Reset FM，Claude Code 公开动态来自 AI 哨兵。[Codex Reset FM](https://codex-reset.pro/) · [AI 哨兵 · Claude Code](https://airesetalert.com/claude-code/)

## 设置

| 页面 | 主要选项 |
| --- | --- |
| 显示与启动 | Codex、Claude Code 和 WorkBuddy 默认都显示，至少保留一个。可独立控制 Codex 和 Claude Code 的公开动态，以及 WorkBuddy 积分与模型明细。登录时启动和图标旁数值默认关闭。 |
| Codex 账号 | 添加、导入和切换账号。通过「⋯ → 自动任务」分别设置预热、系统唤醒和通知。 |
| 刷新与网络 | 默认每 1 分钟刷新 Codex 额度，每 5 分钟刷新 WorkBuddy 积分。Claude Code 额度、两项公开动态和 WorkBuddy 模型配置均默认每 10 分钟刷新。六项间隔可独立设置。 |
| 自动任务 | 管理 WorkBuddy 自动签到和操作通知，也可以手动签到。 |

macOS 的「刷新与网络」默认选择代理模式，预填地址为 `http://127.0.0.1:7897`。可按本机环境选择代理或直连。设置支持 HTTP、HTTPS、SOCKS4 和 SOCKS5 地址。WorkBuddy 使用独立的连接方式，Codex 预热访问本机回环地址时始终直连。

### 自动任务（macOS）

预热、签到和系统唤醒的自动开关默认关闭。

- **Codex 预热**支持手动执行、在每日指定的本机时间执行，以及在 5 小时或每周额度窗口到期时检查。手动预热会先检查所选账号的可用额度窗口，5 小时窗口空闲或到期、或周窗口到期时才发出预热请求。预热会消耗少量额度，不会增加或重置额度。
- **WorkBuddy 签到**支持手动执行或按北京时间每日执行，签到记录按账号保存。
- **系统唤醒**可配合 Codex 预热计划，在电脑睡眠时尝试提前约 30 秒唤醒。定时唤醒系统后等待 30 秒，再重新检查账号和额度。Mac 已醒时立即检查，屏幕熄灭时也可执行。此功能需在正式安装的应用中授权组件，关机后不执行。

同一账号的额度刷新和预热检查共用查询结果。普通额度复查失败只记本机诊断，已到期的任务连续查询失败时才通知。菜单栏和额度速览显示当前登录的 Codex 账号。

来源隐藏时，相应的自动任务会暂停。应用退出后，自动任务停止执行。

每日定时使用本机时区，WorkBuddy 每日签到按北京时间划分日期。5 小时或每周窗口到期预热按服务返回的窗口判断，其他窗口仍可独立配置每日定时预热。预热结果未确认时保留状态，避免自动重发造成重复消耗；账号切换后，旧请求的结果只归入原账号记录。

设置页按账号缓存三个时间。MeterNest 预热请求成功完成，或读到客户端对话开启的已使用 5 小时窗口时，原「本次预热完成时间」移到「上次」，新记录写入「本次」，「下次额度恢复时间」取当时 5 小时和 1 周额度窗口中最近的未来恢复时间。额度尚未读到时，恢复时间由下一次查询补齐。客户端窗口的开始时间用其恢复时间减去 5 小时推算，同一窗口重复刷新只记一次。三个时间在应用重启后保留，等下一次完成记录再轮转。实际任务按设置和额度窗口调度。

## 本地数据

MeterNest 使用客户端已有的登录状态。额度、积分和模型查询为只读，预热和签到会联系相应服务执行操作。已添加的 Codex 账号凭据保存在 macOS 钥匙串中。应用配置文件保存账号设置和任务记录。

macOS 的偏好设置、公开动态缓存、通知记录和自动任务记录保存在 `~/Library/Application Support/MeterNest/meternest.json`。自动任务历史使用账号指纹区分记录。额度复查失败的脱敏诊断保留在同一配置文件的 `codexQuotaCheckFailures` 字段。系统唤醒的计划文件是同一目录下的 `wake-plan.json`。

应用标识为 `com.meternest.desktop`，应用名称为 `MeterNest`。修改设置通过设置界面保存。配置读取或备份失败时应保留原文件并提示错误，写盘成功后才更新内存状态；排查问题时避免在应用运行期间手动覆盖配置。

## 开发与打包

桌面程序由 Rust 实现，使用 Tao 管理原生窗口、Wry 调用系统 WebView，托盘和菜单由 tray-icon 与 Muda 提供。界面交互编译为 WebAssembly，并沿用 HTML 和 CSS。构建需要 Rust stable、WebAssembly 标准库和与前端依赖同版本的 wasm-bindgen CLI。macOS 需要 Xcode Command Line Tools。

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
cargo run --locked -p xtask -- prepare
cargo test --locked
```

| 命令 | 用途 |
| --- | --- |
| `cargo run --locked -p xtask -- dev` | 构建界面资源并启动开发应用。 |
| `cargo run --locked -p xtask -- mac` | 沿用版本构建 macOS ARM64 DMG。 |
| `cargo run --locked -p xtask -- mac --bump` | 按十进制递增版本并构建 macOS ARM64 DMG。 |

`xtask` 先生成 WASM 界面资源，再构建 Rust 主程序。macOS 构建同时编译唤醒组件。可使用 `METERNEST_WASM_BINDGEN` 指定 wasm-bindgen 路径。

DMG 保留 660 × 400 的 Finder 安装布局和 100 px 图标，挂载过程中保持 Finder 安装窗口关闭。macOS 应用沿用 ad-hoc 签名。构建结果写入 `release/`。仅使用 `--bump` 打包时递增版本。

### 实现目录

| 目录 | 内容 |
| --- | --- |
| [frontend](frontend/) | Rust/WASM 界面交互、渲染与本地化。 |
| [ui](ui/) | HTML、CSS 与 WebView 启动入口。 |
| [app](app/) | Rust 主程序、原生窗口、托盘、查询、通知和自动任务。 |
| [model-rules](model-rules/) | WorkBuddy 模型顺序、倍率、优惠与说明规则。 |
| [wake-helper](wake-helper/) | 调用 macOS IOKit 的 Rust 唤醒组件。 |
| [xtask](xtask/) | WASM、版本、唤醒组件和安装包构建。 |

macOS 查询 WorkBuddy 时，受限的运行时桥接仍从已安装的客户端调用原有的凭据解码、请求传输和客户端图标读取能力。积分明细、分页、型号和优惠规则、签到结果判断由 Rust 执行。密钥、令牌和请求头保留在 WorkBuddy 的短时运行进程内。

### 回归验证

```sh
cargo run --locked -p xtask -- prepare
cargo test --locked -p meternest -p meternest-model-rules -p meternest-wake-helper -p xtask
```

运行 `cargo run --locked -p meternest -- --desktop-smoke` 可在桌面会话中使用隔离状态检查 WebView 加载、Rust IPC 和设置页签。同一平台使用固定的测试数据、时间、语言、缩放和 WebView 版本对比截图。原生菜单栏、窗口定位和睡眠唤醒在 macOS 桌面环境验证。构建产物沿用现有 MeterNest 应用标识和数据格式，以支持安装升级。
