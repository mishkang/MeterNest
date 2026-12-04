<p align="center"><img src="docs/previews/logo.png" width="96" height="96" alt="MeterNest 标志"></p>

# MeterNest

MeterNest 用来查看本机 Codex 账号的剩余额度，以及 WorkBuddy 的积分和模型倍率。macOS 版常驻菜单栏，Windows x64 测试版使用系统托盘，Ubuntu amd64 版提供 Codex 额度速览。点击 M 图标可打开额度速览。

## 界面预览

预览中的账号、额度、积分、公开动态和任务记录均为测试数据。

### macOS 状态栏与 Windows 托盘

| macOS 状态栏 | Windows 任务栏 |
| --- | --- |
| <a href="docs/previews/macos-menu-bar.png"><img src="docs/previews/macos-menu-bar.png" width="360" alt="macOS 状态栏示意，M 图标分别显示 Codex 64% 和 WorkBuddy 3,399.58 积分"></a> | <a href="docs/previews/windows-tray.png"><img src="docs/previews/windows-tray.png" width="360" alt="Windows 浅色和深色任务栏中，M 图标分别与 Codex 百分比和 WorkBuddy 演示积分并排显示"></a> |

在「显示与启动」里开启「在图标右侧显示数值」，可选择显示 Codex 额度或 WorkBuddy 积分。macOS 在状态栏图标旁显示数值。Windows 在主任务栏通知区左侧显示图标和数值，空间不足或任务栏不兼容时显示系统托盘的 M 图标。Windows 图中的 WorkBuddy 积分为示例，余额不可读时显示「—」。

### 额度速览

| Codex 额度速览 | 动态详情 | WorkBuddy 积分速览 |
| --- | --- | --- |
| <img src="docs/previews/codex.png" width="270" alt="Codex 演示账号的5小时额度、周额度和最近三条动态"> | <img src="docs/previews/codex-detail.png" width="270" alt="一条动态中的三条模拟消息"> | <img src="docs/previews/workbuddy.png" width="270" alt="WorkBuddy 演示账号的积分余额和三条有效积分明细"> |

### 设置窗口

| 显示与启动 | 刷新与网络 |
| --- | --- |
| <a href="docs/previews/display-startup.png"><img src="docs/previews/display-startup.png" width="350" alt="显示来源、菜单栏、登录启动和界面语言设置"></a> | <a href="docs/previews/refresh-network.png"><img src="docs/previews/refresh-network.png" width="350" alt="刷新间隔及代理设置"></a> |

| 自动任务 | 关于 |
| --- | --- |
| <a href="docs/previews/automation.png"><img src="docs/previews/automation.png" width="350" alt="Codex 预热、WorkBuddy 签到及系统通知设置"></a> | <a href="docs/previews/about.png"><img src="docs/previews/about.png" width="350" alt="MeterNest 关于页面与版本信息"></a> |

## 安装与使用

### macOS

当前 DMG 面向 **Apple 芯片（arm64）**，声明的最低系统版本为 **macOS 13.0（Ventura）**。安装包的 `Info.plist` 和主程序的部署目标均为 13.0。

使用 Homebrew 安装，或从 [GitHub Releases](https://github.com/mishkang/MeterNest/releases/latest) 下载 macOS ARM64 DMG。

```sh
brew install --cask mishkang/tap/meternest
```

手动安装步骤如下。

1. 打开下载的 `MeterNest_<版本>_aarch64.dmg`。
2. 将 `MeterNest.app` 拖入「应用程序」，再从「应用程序」启动。
3. 安装完成后，在 Finder 中推出安装镜像。

MeterNest 启动后常驻菜单栏。点击 M 图标打开额度速览，再次点击或按 Esc 收起。右键图标可以刷新数据、进入设置或退出应用。关闭设置窗口后，MeterNest 继续在后台运行。

### Windows x64 测试版

从 [GitHub Releases](https://github.com/mishkang/MeterNest/releases/latest) 下载并运行 `MeterNest_<版本>_x64-setup.exe`。安装后，从系统托盘的 M 图标打开额度速览。左键打开或收起速览，右键打开菜单。

Windows 版提供 Codex 本机额度、公开额度动态与详情，以及 WorkBuddy 本机模型倍率和优惠缓存。WorkBuddy 原生积分余额与逐笔明细仍待验证。设置包含「显示与启动」「刷新与网络」和「关于」，首次使用默认直连。

### Ubuntu amd64

Ubuntu 版面向 Ubuntu 24.04 LTS 和 26.04 LTS，显示本机 Codex 账号与额度，以及可翻页查看的 Codex 公开额度动态。设置包含「显示与启动」「刷新与网络」和「关于」。

从 [GitHub Releases](https://github.com/mishkang/MeterNest/releases/latest) 下载 `MeterNest_<版本>_amd64.deb`，在下载目录安装。

```sh
sudo apt install ./MeterNest_0.9.2_amd64.deb
```

通过应用启动器打开 MeterNest。启用 GNOME AppIndicator 扩展后，顶栏可显示 M 图标与可选的 Codex 额度百分比。

## 额度速览

| 来源 | 可查看的信息 |
| --- | --- |
| Codex | 本机账号、套餐、各额度窗口的剩余比例与恢复时间，以及可用重置次数（若客户端提供）。 |
| WorkBuddy | macOS 显示本机账号、剩余积分、积分明细和模型倍率。Windows 测试版读取模型倍率和优惠缓存。 |
| 公开额度动态 | 查询近期公开额度动态。新动态及「预告」「进行中」「已完成」的状态推进会触发系统通知，同一动态的每个状态只提醒一次。 |

WorkBuddy 的「有效期内」明细优先展示还有余额的积分，同组内按到期时间从近到远排序。已用完但仍在有效期内的记录排在后面，也可另查看「已过期」明细。「模型」页展示积分倍率和限时优惠。

Codex 查询需要本机已安装并登录 Codex 客户端或 CLI。macOS 上的 WorkBuddy 查询沿用本机客户端的登录状态，优先通过已安装客户端的运行时查询。使用本机通信接口回退时，需要 WorkBuddy 正在运行。第三方公开动态仅供参考，不能用于判断个人账号是否已重置。

## 设置

| 页面 | 主要选项 |
| --- | --- |
| 显示与启动 | Codex 与 WorkBuddy 默认都显示，至少保留一个。可独立控制公开动态和 WorkBuddy 积分与模型明细。登录时启动和图标旁数值默认关闭。 |
| 刷新与网络 | 默认每 1 分钟刷新 Codex 额度，每 5 分钟刷新 WorkBuddy 积分，每 10 分钟刷新公开动态和模型配置。四个周期可以分别调整。 |
| 自动任务（macOS） | 管理 Codex 预热、WorkBuddy 签到和系统唤醒，也可以手动触发预热或签到。 |

macOS 的「刷新与网络」默认选择代理模式，预填地址为 `http://127.0.0.1:7897`。可按本机环境选择代理或直连。设置支持 HTTP、HTTPS、SOCKS4 和 SOCKS5 地址。WorkBuddy 使用独立的连接方式，Codex 预热访问本机回环地址时始终直连。

### 自动任务（macOS）

预热、签到和系统唤醒的自动开关默认关闭。

- **Codex 预热**支持手动执行、在每日指定的本机时间执行，以及在 5 小时或每周额度窗口到期时检查。手动预热会先检查当前账号的两个额度窗口，5 小时窗口空闲或到期、或周窗口到期时才发出预热请求。预热会消耗少量额度，不会增加或重置额度。
- **WorkBuddy 签到**支持手动执行或按北京时间每日执行，签到记录按账号保存。
- **系统唤醒**可配合 Codex 预热计划，在电脑睡眠时尝试提前约 30 秒唤醒。定时唤醒系统后等待 30 秒，再重新检查账号和额度。Mac 已醒时立即检查，屏幕熄灭时也可执行。此功能需在正式安装的应用中授权组件，关机后不执行。

来源隐藏时，相应的自动任务会暂停。应用退出后，自动任务停止执行。

每日定时使用本机时区，WorkBuddy 每日签到按北京时间划分日期。5 小时或每周窗口到期预热按服务返回的窗口判断，其他窗口仍可独立配置每日定时预热。预热结果未确认时保留状态，避免自动重发造成重复消耗；账号切换后，旧请求的结果只归入原账号记录。

设置页按账号缓存三个时间。MeterNest 预热请求成功完成，或读到客户端对话开启的已使用 5 小时窗口时，原「本次预热完成时间」移到「上次」，新记录写入「本次」，「下次额度恢复时间」取当时 5 小时和 1 周额度窗口中最近的未来恢复时间。额度尚未读到时，恢复时间由下一次查询补齐。客户端窗口的开始时间用其恢复时间减去 5 小时推算，同一窗口重复刷新只记一次。三个时间在应用重启后保留，等下一次完成记录再轮转。实际任务按设置和额度窗口调度。

## 本地数据

MeterNest 使用客户端已有的登录状态。额度、积分和模型查询为只读，预热和签到会联系相应服务执行操作。应用配置不保存登录凭据。

macOS 的偏好设置、公开动态缓存、通知记录和自动任务记录保存在 `~/Library/Application Support/MeterNest/meternest.json`。自动任务历史使用账号指纹区分记录。系统唤醒的计划文件是同一目录下的 `wake-plan.json`。

应用标识为 `com.meternest.desktop`，npm 包名为 `meternest`，应用名称为 `MeterNest`。修改设置通过设置界面保存。配置读取或备份失败时应保留原文件并提示错误，写盘成功后才更新内存状态；排查问题时避免在应用运行期间手动覆盖配置。

## 开发与打包

桌面程序由 Rust 实现，使用 Tao 管理原生窗口、Wry 调用系统 WebView，托盘和菜单由 tray-icon 与 Muda 提供。界面交互编译为 WebAssembly，并沿用 HTML 和 CSS。构建需要 Rust stable、WebAssembly 标准库和与前端依赖同版本的 wasm-bindgen CLI。macOS 需要 Xcode Command Line Tools。Windows 本机构建需要 MSVC、Windows SDK 和 NSIS。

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
| `cargo run --locked -p xtask -- win` | 沿用版本构建 Windows x64 NSIS。 |
| `./ubuntu/package.sh` | 在 Ubuntu amd64 上沿用版本构建 `.deb`。依赖见 [Ubuntu 构建说明](ubuntu/README.md#build-the-debian-package)。 |

`xtask` 先生成 WASM 界面资源，再构建 Rust 主程序。macOS 构建同时编译唤醒组件。macOS 上交叉构建 Windows 安装包需要 cargo-xwin、MSVC SDK 和 NSIS。可使用 `METERNEST_WASM_BINDGEN` 或 `METERNEST_MAKENSIS` 指定工具路径。

DMG 保留 660 × 400 的 Finder 安装布局和 100 px 图标，挂载过程中保持 Finder 安装窗口关闭。macOS 应用沿用 ad-hoc 签名。构建结果写入 `release/`。开发、检查和 Windows 打包均沿用当前版本。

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

运行 `cargo run --locked -p meternest -- --desktop-smoke` 可在桌面会话中使用隔离状态检查 WebView 加载、Rust IPC 和设置页签。同一平台使用固定的测试数据、时间、语言、缩放和 WebView 版本对比截图。原生菜单栏、窗口定位、睡眠唤醒以及 Windows Explorer 托盘交互在相应桌面环境验证。构建产物沿用现有 MeterNest 应用标识和数据格式，以支持安装升级。
