<p align="center"><img src="docs/previews/logo.png" width="96" height="96" alt="MeterNest 标志"></p>

# MeterNest

MeterNest 用来查看本机 Codex 账号的剩余额度，以及 WorkBuddy 的积分和模型倍率。MeterNest 常驻 macOS 菜单栏。点击 M 图标可打开额度速览。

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

MeterNest 启动后常驻菜单栏。点击 M 图标打开额度速览，再次点击或按 Esc 收起。右键图标可直接进入账号管理、打开设置、查看关于信息或退出应用。关闭设置窗口后，MeterNest 继续在后台运行。

## 界面预览

以下为 MeterNest 1.0.0 的界面预览。速览和设置窗口使用「海湾蓝」主题，账号、额度、积分、公开动态和任务记录均为模拟数据。菜单栏为示意图。

### macOS 状态栏

<a href="docs/previews/macos-menu-bar.png"><img src="docs/previews/macos-menu-bar.png" width="360" alt="M 图标分别显示 Codex 64% 和 WorkBuddy 3,399.58 积分"></a>

在「显示与启动」里开启「在图标右侧显示数值」，可选择在 M 图标旁显示 Codex 额度或 WorkBuddy 积分。

### 额度速览

| Codex 额度速览 | WorkBuddy 积分速览 |
| --- | --- |
| <img src="docs/previews/codex.png" width="270" alt="Codex 额度和公开动态"> | <img src="docs/previews/workbuddy.png" width="270" alt="WorkBuddy 积分和明细"> |


### 设置窗口

| 账号管理 · Codex | 账号管理 · WorkBuddy |
| --- | --- |
| <a href="docs/previews/codex-accounts.png"><img src="docs/previews/codex-accounts.png" width="350" alt="Codex 账号列表和额度"></a> | <a href="docs/previews/workbuddy-accounts.png"><img src="docs/previews/workbuddy-accounts.png" width="350" alt="WorkBuddy 账号列表和积分"></a> |

| 显示与启动 | 刷新与网络 |
| --- | --- |
| <a href="docs/previews/display-startup.png"><img src="docs/previews/display-startup.png" width="350" alt="显示来源、菜单栏、登录启动和界面语言设置"></a> | <a href="docs/previews/refresh-network.png"><img src="docs/previews/refresh-network.png" width="350" alt="刷新间隔及代理设置"></a> |

| 自动任务 · WorkBuddy 签到 | 自动任务 · Codex 预热 |
| --- | --- |
| <a href="docs/previews/automation.png"><img src="docs/previews/automation.png" width="350" alt="WorkBuddy 签到通知、每日自动签到和手动签到"></a> | <a href="docs/previews/codex-automation.png"><img src="docs/previews/codex-automation.png" width="350" alt="Codex 账号预热设置"></a> |

## 额度速览

| 来源 | 可查看的信息 |
| --- | --- |
| Codex | 本机账号、套餐、各额度窗口的剩余比例与恢复时间，以及可用重置次数（若客户端提供）。 |
| WorkBuddy | 本机账号、剩余积分、积分明细和模型倍率。 |
| 公开额度动态 | Codex 可查看公开动态，每页 3 条。Codex 的新动态及状态变更会触发系统通知，同一动态的每个状态只提醒一次。 |

WorkBuddy 的「有效期内」明细优先展示还有余额的积分，同组内按到期时间从近到远排序。已用完但仍在有效期内的记录排在后面，也可另查看「已过期」明细。「模型」页展示积分倍率和限时优惠。

Codex 查询需要本机已安装并登录 Codex 客户端或 CLI。WorkBuddy 默认读取本机客户端当前账号，也可在「账号管理」通过浏览器授权其他账号并分别刷新积分。使用本机通信接口回退时，需要 WorkBuddy 正在运行。第三方公开动态仅供参考，不能用于判断个人账号是否已重置。


## 设置

| 页面 | 主要选项 |
| --- | --- |
| 显示与启动 | Codex 和 WorkBuddy 默认都显示，至少保留一个。可独立控制 Codex 公开动态和 WorkBuddy 积分与模型明细。登录时启动和图标旁数值默认关闭。 |
| 刷新与网络 | 默认每 1 分钟刷新 Codex 额度，每 5 分钟刷新 WorkBuddy 积分。公开动态和 WorkBuddy 模型配置均默认每 10 分钟刷新。四项间隔可独立设置。 |
| 账号管理 | 在 Codex 和 WorkBuddy 页签切换。通过各账号的「⋯ → 自动任务」管理预热、签到和通知。 |

macOS 的「刷新与网络」默认选择代理模式，预填地址为 `http://127.0.0.1:7897`。可按本机环境选择代理或直连。设置支持 HTTP、HTTPS、SOCKS4 和 SOCKS5 地址。WorkBuddy 使用独立的连接方式，Codex 预热访问本机回环地址时始终直连。

### ChatGPT 客户端代理

在「刷新与网络 → 客户端代理」中开启，默认关闭。点击「设置」可跟随 MeterNest 的 HTTP 代理或填写独立地址。自定义地址预填 `http://127.0.0.1:7899`。跟随模式遇到直连、非 HTTP 代理或包含凭据的地址时暂停恢复。「测试代理」检查 TCP 端口，无法证明所有请求均经过代理。

在额度速览的 Codex 页签，点击「刷新」左侧的「启动」可按客户端代理设置启动。已使用相同代理的客户端会直接激活，参数不匹配时需确认重启。从 Dock 打开客户端时，MeterNest 仅在启动后检查代理配置，无需无障碍权限。

监听仅在 MeterNest 运行期间生效。需要登录后自动监听时，请同时打开「显示与启动」中的登录启动。仅处理 `/Applications/ChatGPT.app`（`com.openai.codex`）。启动后先检查参数，系统允许时同时核对环境变量。自动恢复时，MeterNest 仅在本次启动的主进程日志出现初始化完成标记后才尝试重启，启动后 30 秒内未确认则跳过。若配置缺失且端口可连接，可能正常退出并重启一次，首次启动到恢复前仍可能产生直连请求。为避免中断任务，MeterNest 启动时只接管最近 15 秒内启动的客户端。已有会话请保存进度后点击「使用代理启动」。退出等待上限为 30 秒，60 秒内最多请求一次重启。关掉监听不会撤销当前进程已经使用的代理。


### WorkBuddy 客户端登录与网页授权

同一个 WorkBuddy 账号可以同时保存客户端登录备份和网页授权。两者分别管理，过期后也分别恢复。

| 方式 | 用途 | 如何设置 |
| --- | --- | --- |
| 客户端登录 | 供 WorkBuddy 客户端使用。导入登录备份后，可在 MeterNest 切换本机 WorkBuddy 的登录账号。 | 在 WorkBuddy 客户端完成登录，再到「账号管理 → WorkBuddy → 检测到的本机账号」点击「导入」。 |
| 网页授权 | 让 MeterNest 独立查询该账号的积分，并执行已启用的签到。授权有效时，WorkBuddy 退出后仍可使用这些功能。 | 在「账号管理 → WorkBuddy」点击「添加账号」，在浏览器完成授权。已在列表中的账号可通过「⋯ → 重新授权积分」恢复授权。 |

- **切换客户端账号**：先退出 WorkBuddy，再在 MeterNest 的账号列表中选择「⋯ → 切换账号」。此操作需要目标账号已有客户端登录备份。下次打开 WorkBuddy 时，客户端会读取切换后的登录信息。
- **恢复客户端登录**：看到「需重新登录」时，通过「⋯ → 重新登录」打开 WorkBuddy 并登录同一账号。对于已经保存过客户端登录备份的账号，MeterNest 会在下次打开账号管理或刷新 WorkBuddy 积分时核对身份并更新备份。首次保存客户端登录仍需导入一次。
- **独立查询多个账号**：为需要查询的账号分别完成网页授权。点击 WorkBuddy 积分页的「刷新」可查询所有独立授权有效的账号。网页授权只供 MeterNest 查询积分和执行已启用的签到，客户端登录需在 WorkBuddy 中完成。若 WorkBuddy 服务端要求在客户端签到，请按账号页提示操作。
- **在速览中查看其他账号**：WorkBuddy 速览默认显示本机客户端当前账号。点击双向箭头可以查看其他账号的积分，客户端继续使用原来的登录账号。仅导入客户端登录的账号可通过本机读取路径查询当前账号的积分。使用本机通信接口回退时，需要 WorkBuddy 正在运行。

### 自动任务（macOS）

新添加或导入的 Codex 账号默认开启操作通知、每周和 5 小时窗口到期预热、系统睡眠时到点唤醒。每日定时预热默认关闭，预存本地时间 06:00、11:02、16:05、21:06。系统唤醒需授权安装组件后生效。已有账号配置保持不变，WorkBuddy 自动签到默认关闭。

- **Codex 预热**支持手动执行、在每日指定的本机时间执行，以及在 5 小时或每周额度窗口到期时检查。手动预热会先检查所选账号的可用额度窗口，5 小时窗口空闲或到期、或周窗口到期时才发出预热请求。预热会消耗少量额度，不会增加或重置额度。
- **WorkBuddy 签到**支持手动执行或按北京时间每日执行，签到开关和记录按账号保存。由服务端要求在客户端签到时，账号页会显示「请在 WorkBuddy 客户端签到」。
- **系统唤醒**可配合 Codex 预热计划，在电脑睡眠时尝试提前约 30 秒唤醒。定时唤醒系统后等待 30 秒，再重新检查账号和额度。Mac 已醒时立即检查，屏幕熄灭时也可执行。此功能需在正式安装的应用中授权组件，关机后不执行。

- **额度速览 → Codex → 刷新** 只刷新当前登录账号的额度和已开启的公开动态。设置里的「Codex 额度」间隔只用于当前登录账号，公开动态按自己的间隔自动刷新。
- **账号管理 → Codex → 切换账号** 时请先保存任务。若客户端正在运行，确认后先验证目标账号和已启用的代理，再正常退出客户端，等待原进程结束后切换并重新启动。启用客户端代理时直接带代理启动。退出等待超过 30 秒会取消切换，不强制退出。原本未运行时只切换账号。
- **账号管理 → Codex → 刷新列表** 位于「添加账号」左侧。点击后重新读取账号和登录状态，更新所有可用账号的额度、重置次数、套餐和有效期，不切换账号。
- **账号列表自动检查** 在启动时执行一次，之后按各账号的 5 小时额度恢复、7 天额度恢复和套餐到期时间分别刷新，每个账号每 30 分钟保底一次。多个时间重合时只查一次。列表检查不会唤醒电脑，离线或休眠期间错过的检查在恢复后补做。

WorkBuddy 积分页的「刷新」会查询所有独立授权有效的账号。

同一账号的额度刷新和预热检查共用查询结果。普通额度复查失败只记本机诊断，已到期的任务连续查询失败时才通知。菜单栏显示客户端当前登录的 Codex 账号。额度速览默认显示当前登录账号，也可通过卡片上的双向箭头查看其他已添加账号上次读取的额度与可用重置次数。打开速览或切换页签时，卡片恢复为当前登录账号。

来源隐藏时，相应的自动任务会暂停。应用退出后，自动任务停止执行。

每日定时使用本机时区，WorkBuddy 每日签到按北京时间划分日期。5 小时或每周窗口到期预热按服务返回的窗口判断，其他窗口仍可独立配置每日定时预热。预热结果未确认时保留状态，避免自动重发造成重复消耗；账号切换后，旧请求的结果只归入原账号记录。

设置页按账号缓存三个时间。MeterNest 预热请求成功完成，或读到客户端对话开启的已使用 5 小时窗口时，原「本次预热完成时间」移到「上次」，新记录写入「本次」，「下次额度恢复时间」取当时 5 小时和 1 周额度窗口中最近的未来恢复时间。额度尚未读到时，恢复时间由下一次查询补齐。客户端窗口的开始时间用其恢复时间减去 5 小时推算，同一窗口重复刷新只记一次。三个时间在应用重启后保留，等下一次完成记录再轮转。实际任务按设置和额度窗口调度。

## 本地数据

MeterNest 使用客户端已有的登录状态。额度、积分和模型查询为只读，预热和签到会联系相应服务执行操作。应用配置文件保存账号设置和任务记录。

MeterNest 将已添加的 Codex 和 WorkBuddy 账号凭据用 AES-256-GCM 加密，保存到 `~/Library/Application Support/MeterNest/accounts.enc`。主密钥由 macOS 钥匙串中的「MeterNest Accounts」保管。请勿单独删除密钥或加密文件。

首次升级时，MeterNest 会自动迁移旧凭据，macOS 可能逐条请求授权。每条凭据写入并解密核对成功后才清理旧记录。拒绝授权的记录会保留，后续访问时重试。迁移完成后，旧版本无法直接使用已迁移的凭据。客户端自己的登录存储不参与迁移。

macOS 的偏好设置、公开动态缓存、通知记录和自动任务记录保存在 `~/Library/Application Support/MeterNest/meternest.json`。自动任务历史使用账号指纹区分记录。额度复查失败的脱敏诊断保留在同一配置文件的 `codexQuotaCheckFailures` 字段。系统唤醒的计划文件是同一目录下的 `wake-plan.json`。

应用标识为 `com.meternest.desktop`，应用名称为 `MeterNest`。修改设置通过设置界面保存。配置读取或备份失败时应保留原文件并提示错误，写盘成功后才更新内存状态；排查问题时避免在应用运行期间手动覆盖配置。

## 开发与打包

**仅在用户明确要求打包时才生成安装包。** 日常功能开发、界面调整和问题修复默认只做修改与必要验证，不自动打包，也不自动递增版本号。一次打包请求仅适用于当次任务，不延续到后续需求。

打包时不备份上一版安装包。同名 DMG 直接覆盖，除非用户明确要求保留备份。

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
| `cargo run --locked -p xtask -- mac` | 递增版本并构建 macOS ARM64 DMG。 |
| `cargo run --locked -p xtask -- mac --no-bump` | 保持当前版本并构建 macOS ARM64 DMG。 |

`xtask` 先生成 WASM 界面资源，再构建 Rust 主程序。macOS 构建同时编译唤醒组件。可使用 `METERNEST_WASM_BINDGEN` 指定 wasm-bindgen 路径。

DMG 保留 660 × 400 的 Finder 安装布局和 100 px 图标，挂载过程中保持 Finder 安装窗口关闭。macOS 应用沿用 ad-hoc 签名。构建结果写入 `release/`。默认打包时递增版本，使用 `--no-bump` 保持当前版本。

### macOS 打包汇报格式

每次打包完成后，按以下顺序汇报，并把本次打包的版本、主要改动和验证结果记在对应版本的维护记录中。

1. **打包结果和版本**。写明 MeterNest macOS Apple 芯片（ARM64）打包完成。升版时写「版本 旧版本 → 新版本」，使用 `--no-bump` 时写「版本保持 原版本」。
2. **本次改动**。用一小段话说明安装包包含的主要变更和用户能看到的效果。
3. **验证结果和签名**。列出实际执行的测试、实机验证和 DMG 完整性校验，注明尚未验证的关键流程，并如实写明应用的签名状态。
4. **安装包下载**。最后单独一行放本次生成的 DMG 下载链接，链接文字使用「下载 MeterNest_<版本>_aarch64.dmg」。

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
