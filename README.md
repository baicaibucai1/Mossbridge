# Mossbridge

面向私人 Java 版 Minecraft 服务器的 Windows 启动器。

## 当前状态

- 阶段：S1 原版启动、S2 Java 检测与自动安装、S3 包体识别与导入、S5 四类加载器运行时已完成；S4 微软登录已实现，等待 Azure client ID 做真实联调，Tauri 2 安装版 UI 已可运行
- 平台：Windows 10/11 x64（V1）
- 技术路线：Tauri 2 + Rust Core + React/TypeScript
- 首个启动目标：Minecraft 1.21.1（Java 21）
- 产品性质：非盈利、朋友私服使用
- 当前能力：一体式无边框窗口、多服务器实例隔离与切换、服务器状态、Mossbridge 服务器托管账户与皮肤预览、微软设备码登录与安全凭据存储、Java 21 检测与 Temurin JRE 自动安装、NeoForge / Forge / Fabric / Quilt 运行时安装、客户端文件事务化安装与失败回滚、Modrinth `.mrpack` / CurseForge / 完整实例 ZIP 导入、MultiMC 识别、实例导出 `.mrpack`、服务端整合包目录与 Bearer 鉴权、整合包内置服务器地址、Tauri 签名自动更新、Mossbridge 客户端同步探测与服务端发布 CLI、NeoForge 登录桥接、启动后直接进入服务器、启动状态与日志事件、离线用户名启动
- 安装包：`target/release/bundle/nsis/Mossbridge_0.1.3_x64-setup.exe`
- 最后更新：2026-12-10

## 产品原则

启动器只做“私服客户端发行器”：让朋友稳定地拿到同一套客户端、连同一个服，而不是做通用启动器。

## 文档

- [Mossbridge 架构与 V1 范围](docs/architecture.md)
- [客户端同步协议](docs/server-sync.md)
- [微软登录](docs/microsoft-auth.md)
- [服务器账户与皮肤](docs/accounts.md)
- [NeoForge 登录桥接](server-bridge/README.md)
- [Spike 计划](docs/spike-plan.md)
- [应用图标](app-icon.svg)
- [界面标志](src/assets/mark.svg) · [Mossbridge 字标](src/assets/wordmark.svg)

## 首页与实例封面

点击左上角 Mossbridge 返回首页。点击实例名打开快速切换菜单，或用封面两侧的箭头切换实例。点击在线人数或版本栏可查看服务器简介、运行环境和进程。下载图标打开任务与日志，右上角头像打开账户。

在「实例库 → 编辑封面」中选择内置场景、浮岛线稿，或使用一张不超过 10 MB 的本地 JPG、PNG 或 WebP 图片。点击首页图片可以临时隐藏或显示题字。清空标题和寄语后保存可只显示图片。封面和文字按照实例 ID 存在本机 WebView 的 IndexedDB 中，不上传到服务器，不随整合包导出。默认实例使用松林主题，其他未配置的实例以及无法加载图片的实例显示浮岛线稿。

## 安装版

```powershell
Start-Process 'target\release\bundle\nsis\Mossbridge_0.1.0_x64-setup.exe'
```

默认安装到当前用户目录 `%LOCALAPPDATA%\Mossbridge`。游戏数据位于 `%APPDATA%\Mossbridge\minecraft`，日志位于 `%LOCALAPPDATA%\com.mossbridge.launcher\logs`。

多实例数据布局：

- `%APPDATA%\Mossbridge\minecraft`：默认实例的游戏目录，同时保存共享的 `versions`、`libraries`、`assets`。
- `%APPDATA%\Mossbridge\instances\<instance-id>`：新建实例的独立游戏目录，只存放该服务器的 mods、config、存档、资源包等。
- `%APPDATA%\Mossbridge\instances.json`：实例名称、服务器地址和当前实例。
- `%APPDATA%\Mossbridge\java\runtime\temurin-21`：Mossbridge 管理的 Java 运行时，位于游戏目录之外，避免整合包覆盖文件被误当成 Java。

顶部「实例库」可以切换或新建实例。不同实例的服务器地址和游戏文件互不影响，版本、运行库和资源文件继续共用。「整合包」页可扫描服务端 CLI 的 `.mrpack` 目录，也可直接拖入本地 `.mrpack` / `.zip`；Modrinth、CurseForge 和元数据完整的完整实例 ZIP 会创建独立实例并安装客户端文件，MultiMC/Prism 当前只做识别与展示。「导出当前实例」可以生成可重新导入的 `.mrpack`，默认不含存档和个人设置。关闭主窗口时应用会隐藏到系统托盘通知区域，不在任务栏保留窗口；点击托盘图标或菜单可重新打开，托盘菜单也可彻底退出。

首次以 Mossbridge 启动时，如果新数据目录不存在且旧目录 `%APPDATA%\MCLauncher\minecraft` 存在，启动器会尝试将旧目录原子迁移到新位置；迁移失败时继续使用旧目录，保证已有客户端仍可启动。

实例记录会保存 Minecraft 版本和加载器。当前默认实例使用 Minecraft `1.21.1` + NeoForge `21.1.268`；从整合包或服务端同步清单读到版本信息后会自动更新实例记录。首次启动缺少加载器运行时时，启动器按实例选择 NeoForge、Forge、Fabric 或 Quilt：NeoForge/Forge 调用官方 installer 的 headless `--installClient` 流程并校验安装器哈希，Fabric/Quilt 使用官方 meta profile；日志写入游戏目录下的 `logs/loaders/`。加载器安装和整合包写入使用事务日志，失败会恢复旧版本目录和 `launcher_profiles.json`；安装期间会阻止重复启动任务。

启动器会按以下顺序查找 Java 21：`MOSSBRIDGE_JAVA`（兼容 `MC_LAUNCHER_JAVA`）、受管运行时、`JAVA_HOME`、Windows 注册表与常见安装目录、`PATH`。没有可用 Java 时，首页和设置页可以一键安装 Eclipse Temurin JRE 21：元数据来自 Adoptium，优先使用清华镜像下载，失败后回退到 Adoptium 官方 GitHub Release；安装前校验 Adoptium 提供的 SHA-256 与文件大小，安装后执行 `java -version` 复验。自动安装当前仅支持 Windows x64。

## 开发与构建

只调整界面时优先使用浏览器预览，不必反复启动或编译 Tauri：

```powershell
pnpm dev
```

打开 <http://127.0.0.1:1420/>。浏览器预览提供三个示例实例，可以切换封面和演示过桥动画，不探测本机 Java，也不会启动游戏。预览的封面设置与桌面版独立。修改 `src/` 后会即时热更新。功能完成后仍需执行 `pnpm build` 和 `pnpm tauri build` 验证桌面产物。

```powershell
pnpm install
pnpm tauri dev
pnpm tauri build
```

如果 Tauri 下载 NSIS 超时，但本机已有 NSIS 缓存，可先设置：

```powershell
$env:NSIS_PATH = "$env:LOCALAPPDATA\tauri\NSIS"
pnpm tauri build
```

CLI 仍可用于独立验证 Core：

```powershell
cargo build --workspace --offline
target\debug\launcher-cli.exe doctor
target\debug\launcher-cli.exe auth status
target\debug\launcher-cli.exe auth login
target\debug\launcher-cli.exe java install --root .minecraft-test
target\debug\launcher-cli.exe launch --version 1.21.1 --root .minecraft-test --username Dev --memory 2048 --server play.example.com:25565
target\debug\launcher-cli.exe pack inspect <file.mrpack|zip>
target\debug\launcher-cli.exe server sync mc.example.com:35383 --root .minecraft-test
target\debug\launcher-cli.exe server update mc.example.com:35383 --root .minecraft-test
```

服务端 CLI 位于 [`tools/server-cli`](tools/server-cli/README.md)，是项目的正式 Rust 组件。它生成内容寻址清单、校验客户端文件并提供只读 HTTP 服务；Linux 发布产物是静态 musl 单文件，不需要 Python 或其他运行时。运行测试：

```powershell
cargo test -p mossbridge-protocol -p mossbridge-server
```

构建服务端二进制：

```powershell
cargo build -p mossbridge-server --release
```

Linux 静态发布：

```bash
rustup target add x86_64-unknown-linux-musl
RUSTFLAGS="-C linker=$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld -C link-self-contained=yes" \
cargo build -p mossbridge-server --release --target x86_64-unknown-linux-musl
```

产物位于 `target/x86_64-unknown-linux-musl/release/mossbridge-server`，可直接复制到相同架构的 Linux 服务器。若系统已安装 `musl-gcc`，也可以把 linker 换成 `musl-gcc`。

发布服务默认使用 Minecraft 游戏端口的下一个端口，例如游戏端口 `35383` 对应清单端口 `35384`。公网长期部署仍应在前面增加 HTTPS 反向代理。

首次启动会下载版本 JSON、client jar、libraries、assets 和 natives。未登录微软账户时使用离线用户名；登录后启动器会在每次启动前刷新微软令牌并使用正版档案。

点击右上角头像管理服务器账户。服务端 CLI 的 `offline`、`managed`、`mixed` 模式都可以登记账户；`managed` 必须配置访问密钥。创建时会显示一次 6 位换绑码，设备令牌保存在 Windows 凭据管理器。托管账户支持改名、换绑和 PNG 皮肤上传；`mixed` 模式仍允许游客按原名进入。稳定 UUID 需要部署 [`server-bridge`](server-bridge/README.md)，否则原版离线服务端仍会按游戏名计算 UUID。原版客户端不接受未签名的服务器皮肤，因此皮肤目前只在启动器中预览。详见 [服务器账户与皮肤](docs/accounts.md)。

微软登录需要自有 Azure 应用 client ID。可在账户页填写 Azure 应用 ID，也可设置 `MOSSBRIDGE_MS_CLIENT_ID` 或在构建时提供同名环境变量。登录只把 refresh token 与公开档案写入 Windows Credential Manager，access token 仅存在内存中。Minecraft Services 对新 Azure 应用有独立准入要求，具体配置与验证方法见 [微软登录](docs/microsoft-auth.md)。

服务器默认在启动 1.21.1 时使用 Minecraft 的 `--quickPlayMultiplayer` 参数直接连接，不进入单人游戏主界面。服务端可通过清单或整合包元数据设置 `autoJoin: false`，让客户端只启动到主界面。

设置中的“游戏偏好”统一管理 Minecraft 显示语言、鼠标灵敏度和主音量，默认值分别为简体中文、50% 和 100%。这些偏好对所有实例一致；启动前会以事务方式更新当前实例 `options.txt` 的 `lang:`、`mouseSensitivity:` 和 `soundCategory_master:`，保留画面、按键等其他游戏设置。

整合包识别支持四类包体：

- Modrinth `.mrpack`：读取 `modrinth.index.json`，解析 Minecraft/加载器版本、文件哈希、下载源、`env` 标记与 `overrides`。
- CurseForge：校验 `manifestType = minecraftModpack`、`manifestVersion = 1`、`minecraft.version` 与 primary 加载器，输出 `projectID/fileID` 引用和 `overrides` 计数；安装时通过官方批量 API 解析文件，校验文件身份、大小、SHA-1 和下载地址。
- MultiMC / Prism：读取根级 `mmc-pack.json` 与 `instance.cfg`，解析 `net.minecraft` 和加载器组件；当前只识别。
- 完整实例 ZIP：剥离单层目录或 `.minecraft` / `minecraft` 根，识别 `mods/`、`config/`、`versions/`、`libraries/`、`assets/` 等布局；能从 `versions/<id>/<id>.json` 推断版本和常见加载器，推断失败时写入 `missing` 并降低置信度。

识别阶段不会解压或执行包内文件；安装阶段会下载 client/both 文件并解压 overrides 或完整实例 ZIP 中的客户端文件，绝不执行包内程序。完整实例 ZIP 会跳过 `versions/`、`libraries/`、`assets/`、`logs/`、存档、`options.txt`、`servers.dat` 和启动器账号文件；未声明 Minecraft 版本，或包含 `mods/` 但无法识别加载器时会阻止安装。所有格式都会拒绝路径穿越、重复/大小写冲突路径、符号链接、Windows 保留设备名和明显的服务端目录。

CurseForge 安装需要个人 API key。可以在“设置 → 整合包下载”中保存到 Windows 凭据管理器，也可以设置 `MOSSBRIDGE_CURSEFORGE_API_KEY`；项目不内置任何第三方 key。

服务端 CLI 的 `pack` 命令可以把客户端目录打成带服务器元数据的 `.mrpack`。元数据位于 `overrides/.mossbridge/server.json`，客户端识别后会直接填入服务器地址；从服务端整合包目录下载时，也会使用目录响应中的 `server` 字段作为回退。`.mossbridge/` 只用于识别和实例配置，安装时不会写入游戏目录。

服务器同步探测会优先检查 Minecraft 端口的下一个端口（HTTPS，失败后回退 HTTP，如 `35383` → `35384`）以及 `/.well-known/mossbridge.json`。清单必须声明同一个 Minecraft 服务器地址；本地 mods、配置和资源包一致时显示“Mossbridge · 已同步”，有差异时显示“需更新”，可在界面内一键下载并校验。服务端发布工具见 [tools/server-cli](tools/server-cli/README.md)。

## 自动更新

启动器使用 Tauri updater，更新端点为 `https://github.com/baicaibucai1/Mossbridge/releases/latest/download/latest.json`。发布包使用 minisign 签名，公钥写在 `src-tauri/tauri.conf.json`，私钥只保留在发布机上，不进入仓库。构建安装包时需要设置 `TAURI_SIGNING_PRIVATE_KEY` 指向私钥文件；每次发布必须同时上传安装包、`.sig` 签名和 `latest.json`。

测试或迁移时可以用 `MOSSBRIDGE_HOME`（兼容 `MC_LAUNCHER_HOME`）覆盖游戏数据根目录。

HTTP 客户端会依次读取 `MOSSBRIDGE_PROXY`、`MC_LAUNCHER_PROXY`、`HTTPS_PROXY` / `HTTP_PROXY` 等环境变量；Windows 下环境变量为空时，读取当前用户的系统代理设置。Java 安装器会复用同一个代理地址，因此安装版不需要额外配置环境变量。系统代理包括需要认证的地址时，Java installer 目前只传递主机和端口，不传递认证凭据。手动配置示例：

```powershell
$env:MOSSBRIDGE_PROXY = "http://127.0.0.1:7890"
```

## 下一步

CurseForge、完整 ZIP、Forge、Fabric、Quilt、实例导出、安装回滚、整合包内置服务器地址、服务器账户与自动更新已完成；NeoForge 登录桥接已提供可构建源码，仍需在实际 NeoForge 服务端完成登录联调。剩余阻塞项是 S4 微软登录的真实联调：需要自有 Azure 应用 client ID，并确认应用获准调用 Minecraft Services。
