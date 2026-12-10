# Mossbridge 架构与 V1 范围

- 状态：已接受，进入实现（2026-12-08）
- 最后更新：2026-12-10
- 适用版本：V1（Windows）
- 变更规则：关键决策变更时，同步更新本文档的“决策记录”，不要在实现中静默改变方向。
- 产品名：Mossbridge
- Tauri 应用标识：`com.mossbridge.launcher`

## 1. 产品定义

这是一个**非盈利的私人 Java 版 Minecraft 服务器启动器**，服务对象是开发者本人和朋友。

它不是通用启动器，而是“私服客户端发行器”：

- 一个主服务器
- 一个主整合包（允许少量备用包）
- 让朋友稳定地安装、更新、修复同一套客户端
- 启动后直接进入服务器
- 尽可能少的学习和操作成本

V1 只做 Windows 10/11 x64。安卓、macOS、Linux 暂不实现，但架构上保留扩展空间。

## 2. 目标与非目标

### 2.1 V1 目标

- Windows 10/11 x64 可安装、可启动、可卸载
- 启动 Minecraft Java 版
- 微软登录 + 离线模式
- 私服托管账户、稳定 UUID、换绑与 PNG 皮肤
- Java 检测与按需安装
- 原版 + 当前服务器使用的加载器
- 导入标准整合包与完全 zip 整合包
- 整合包安装、更新、修复、导出
- 基本设置：内存、Java、游戏目录、窗口大小、JVM 参数、语言、鼠标灵敏度、主音量
- 启动后自动进入服务器
- 客户端主动探测服务器更新清单，检查 mods、配置和资源包差异
- 日志保留与基础错误提示
- 核心逻辑可脱离 Tauri 独立测试
- V1 界面只展示一个主实例，但数据模型按多实例设计

### 2.2 V1 非目标

- 安卓、iOS、macOS、Linux
- 通用多服务器浏览器
- CurseForge/Modrinth 站内搜索与模组市场
- 公共社交系统、披风、跨服务器云同步
- Forge/NeoForge 全版本矩阵
- 自动搬家/云实例
- 启动器内自动更新所有模组生态
- 对恶意模组做完整沙箱隔离

## 3. 已锁定决策

| 编号 | 决策 | 理由 |
|---|---|---|
| D1 | V1 只做 Windows | 私服朋友以 Windows 为主，先压缩平台成本 |
| D2 | Tauri 2 + Rust Core + React/TypeScript | 包体小、UI 灵活、未来桌面/移动壳有复用空间 |
| D3 | Core 独立于 Tauri | 核心可 CLI 测试，不被 UI 框架绑死 |
| D4 | 完全重做，只借鉴 HMCL 的实现方式 | 避免 GPL 代码污染，保留产品和许可证自由 |
| D5 | Java 版私服，不做基岩版 | 当前服务器是 Java 版 |
| D6 | 加载器差异收敛到 LoaderProvider，启动只认 LaunchPlan | “启动统一、准备分离” |
| D7 | V1 支持原生包、Modrinth、CurseForge、完全 zip | 覆盖朋友最常见的包体 |
| D8 | 数据用 SQLite + 文件系统 | 任务可恢复，文件所有权可追踪 |
| D9 | 微软登录使用自有 Azure 应用 + 离线模式 | 不复用 HMCL 的 client ID，避免账号与合规风险 |
| D10 | 明确 clean-room 与安全边界 | 不复制 HMCL 代码/资产，不信任包体和模组 |

## 4. 架构总览

```text
React + TypeScript UI
        │
        │ typed IPC（tauri-specta）
        ▼
Tauri Command 层（薄适配）
        │
        ▼
launcher-core（不依赖 Tauri）
  ├─ packs          包体识别、描述、安装计划
  ├─ install        任务编排、下载、解压、校验、回滚
  ├─ loaders        Vanilla / Fabric / Forge / NeoForge
  ├─ launch         LaunchPlan 生成与进程管理
  ├─ auth           微软 / 离线账号、令牌刷新
  ├─ java           Java 检测、选择、运行时安装
  ├─ downloads      候选源、重试、断点、并发控制
  └─ storage        SQLite、实例清单、文件所有权
        │
        ▼
launcher-windows（Windows 平台实现）
  ├─ DPAPI / Credential Manager
  ├─ Registry / JAVA_HOME / 常见路径
  ├─ Job Object 进程树
  └─ 文件锁、长路径、原子替换
        │
        ▼
文件系统 / SQLite / HTTP / Java 进程
```

分层原则：

- UI 只负责展示和用户操作，不直接拼下载 URL、不直接解压、不直接启动进程。
- Tauri command 只做参数校验、调用 Core、转发事件。
- Core 不依赖 Tauri，可以在 CLI 和测试中独立运行。
- Windows 专属能力放在 `launcher-windows`，通过 trait 注入 Core。

## 5. 仓库结构

```text
.
├─ src/                          # React + TypeScript 前端
├─ src-tauri/
│  ├─ src/                       # Tauri app 与 command 层
│  └─ capabilities/              # Tauri 权限声明
├─ crates/
│  ├─ launcher-core/             # 领域核心，不依赖 tauri
│  └─ mossbridge-protocol/       # 客户端与服务端共享的清单协议和校验
├─ server-bridge/                # NeoForge 服务端登录桥接
├─ tools/
│  ├─ launcher-cli/              # 客户端核心 spike / 调试 CLI
│  └─ server-cli/                # Rust 服务端清单生成、校验与静态发布 CLI
├─ docs/
│  ├─ architecture.md
│  ├─ server-sync.md
│  └─ spike-plan.md
├─ Cargo.toml                    # Rust workspace
└─ README.md
```

建议技术选型：

- Rust：stable，edition 2024
- Tauri：2.x
- 前端：React 19 + TypeScript + Vite
- 状态：TanStack Query + Zustand（V1 可先只用 Zustand）
- UI：Tailwind CSS + shadcn/ui 或 Mantine
- 包管理：pnpm
- Node：LTS

### 5.1 V1 页面

- **首页**：服务器名、整合包版本、账号状态、Java 状态、开始游戏、更新/修复入口
- **导入/安装**：选择 zip、显示识别结果、确认版本/加载器、显示安装进度
- **设置**：内存、Java、游戏目录、窗口大小、JVM 参数、语言、鼠标灵敏度、主音量、下载源
- **日志**：启动器日志、游戏日志、打开数据目录、复制诊断信息
- **关于**：版本、许可证、项目链接

## 6. 核心契约

以下契约是 Core 的边界。实现可以调整字段，但不能把加载器差异泄漏到 UI 或启动引擎。

### 6.1 包描述

```rust
pub enum PackFormat {
    Native,
    Modrinth,
    CurseForge,
    MultiMc,
    CompleteZip,
    Unknown,
}

pub enum LoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

pub struct LoaderRef {
    pub kind: LoaderKind,
    pub version: String,
}

pub enum FileSide {
    Client,
    Server,
    Both,
}

pub enum FileSource {
    Remote { url: String, mirrors: Vec<String> },
    Embedded { archive_path: String },
}

pub struct PackFile {
    pub path: String,
    pub side: FileSide,
    pub size: u64,
    pub sha256: String,
    pub source: FileSource,
}

pub struct PackDescriptor {
    pub format: PackFormat,
    pub name: String,
    pub version: String,
    pub game_version: Option<String>,
    pub loader: Option<LoaderRef>,
    pub files: Vec<PackFile>,
    pub overrides: Vec<PackFile>,
    pub server: Option<ServerProfile>,
    pub confidence: f32,
    pub evidence: Vec<String>,
    pub missing: Vec<String>,
    pub warnings: Vec<String>,
}
```

`PackDescriptor` 是“识别结果”，不是“已安装实例”。它必须允许字段缺失，并用 `missing` 表达需要用户确认的信息。

S3 当前实现的最小结构：

- `PackFormat`：`Modrinth`、`CurseForge`、`MultiMc`、`CompleteZip`；`Native` 与 `Unknown` 仍是后续目标。
- `PackFile`：只表达已解析的远程文件（`path` / `side` / `size` / `sha1` / `sha512` / `downloads`）。
- `PackPackage`：表达 CurseForge 的 `projectID` / `fileID` / `required`，不伪造文件名、路径或哈希。
- `PackContent`：表达完整 ZIP 内按顶层目录聚合的文件数与字节数。
- `PackDescriptor` 新增 `packages`、`content`、`embedded_file_count`、`embedded_bytes`；`confidence` 允许低于 0.5，用于纯 Overlay 或元数据不足的包。
- `PackInspection` 只暴露 UI 需要的计数、内容分组和 `installSupported` / `installBlockedReason`，不把完整文件明细发给前端。

### 6.2 原生包格式

V1 的原生格式使用 `server-pack.json`，作为长期维护和增量更新的主格式：

```json
{
  "schemaVersion": 1,
  "id": "friends-server",
  "name": "Friends Server",
  "version": "1.0.0",
  "minecraft": "1.21.1",
  "loader": { "type": "fabric", "version": "0.15.11" },
  "server": {
    "name": "Friends Server",
    "address": "play.example.com",
    "port": 25565,
    "autoConnect": true
  },
  "packSource": {
    "manifestUrl": "https://example.com/packs/friends-server/server-pack.json"
  },
  "files": [
    {
      "path": "mods/example.jar",
      "side": "client",
      "size": 123456,
      "sha256": "…",
      "url": "https://example.com/files/example.jar"
    }
  ],
  "overrides": ["config/", "defaultconfigs/", "resourcepacks/"]
}
```

同一个格式同时支持：

- 标准包：文件来自 `url`
- 完全包：文件来自 zip 内的 `Embedded`
- 更新：按版本和哈希做差异

### 6.3 安装计划

```rust
pub struct InstallPlan {
    pub id: String,
    pub instance_id: String,
    pub steps: Vec<InstallStep>,
}

pub struct InstallStep {
    pub id: String,
    pub kind: InstallStepKind,
    pub depends_on: Vec<String>,
    pub state: StepState,
    pub progress: f32,
    pub attempts: u32,
    pub error: Option<String>,
}
```

安装必须是“计划 + 执行”，而不是一个巨大的 `install_pack()` 函数。

### 6.4 启动计划

```rust
pub struct LaunchPlan {
    pub java_path: PathBuf,
    pub main_class: String,
    pub classpath: Vec<PathBuf>,
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
    pub natives_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub working_dir: PathBuf,
    pub env: Vec<(String, String)>,
}
```

启动引擎只消费 `LaunchPlan`。Forge、NeoForge、Fabric 的差异必须在生成 `LaunchPlan` 之前解决。

### 6.5 实例清单

SQLite 是权威状态，`instance.json` 是可携带快照；两者冲突时以 SQLite 为准。

```rust
pub struct InstanceManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub game_version: String,
    pub loader: Option<LoaderRef>,
    pub java: JavaConfig,
    pub memory_mb: u32,
    pub game_dir: PathBuf,
    pub pack: Option<PackRef>,
    pub managed_files: Vec<ManagedFile>,
    pub created_at: String,
    pub updated_at: String,
}

pub enum FileOwner {
    Pack,
    Launcher,
    User,
}

pub struct ManagedFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub side: FileSide,
    pub owner: FileOwner,
    pub last_written_sha256: String,
}
```

## 7. 包体识别

### 7.1 原则

- 不信任扩展名，`.zip` 可能是任何东西。
- 先读 zip 中央目录，不先全量解压。
- 如果所有文件都在单一顶层目录下，先剥掉这一层。
- 识别结果必须带置信度、证据和缺失字段。
- 置信度不足或元数据冲突时，必须让用户选择，不能静默猜。
- 识别阶段不执行任何程序，不运行 installer。
- Windows 大小写不敏感，必须检测大小写冲突路径。

### 7.2 识别矩阵

| 包体 | 关键标记 | 自动得到版本/加载器 | 处理方式 |
|---|---|---|---|
| 原生包 | `server-pack.json` | 是 | 按清单安装 |
| Modrinth | `modrinth.index.json` + `overrides/` | 是（`dependencies`） | 下载 files + 解压 overrides |
| CurseForge | `manifest.json` + `overrides/` | 是（`minecraft` / `modLoaders`） | 解析 project/file ID；可能需要 API key 或手动下载 |
| MultiMC/Prism | `mmc-pack.json` + `instance.cfg` | 是（components） | 解析组件、安装 loader、导入 `minecraft/` |
| Packwiz | `pack.toml` + `index.toml` | 是 | V1 可延后，通过 Reader 扩展 |
| 完全 zip | `mods/`、`config/`、`options.txt`、`versions/` 等 | 不一定 | 识别布局；缺元数据让用户选 |
| 未知散包 | 只有 `mods/` 或 `config/` | 否 | 用户选版本/加载器，作为 overlay 导入 |

V1 实现优先级：原生包、Modrinth、CurseForge、完全 zip。
MultiMC/Prism 先做识别和友好提示，Reader 可以在后续版本补齐；Packwiz 延后。

### 7.3 完全 zip 的三种子类型

1. **Overlay 包**：只有 `mods/`、`config/`、`resourcepacks/`，需要先安装原版 + 加载器。
2. **完整实例包**：有 `mmc-pack.json`、`instance.cfg` 或类似实例配置，带 `minecraft/` 目录；仍依赖共享的 libraries/assets。
3. **完整游戏目录**：包含 `versions/`、`libraries/`、`assets/`，体量很大，基本可以独立启动。

处理规则：

- 完整游戏目录导入为独立实例目录，不合并进全局 `.minecraft`。
- 默认跳过 `logs/`、`crash-reports/`、`screenshots/`。
- `saves/`、`options.txt`、`servers.dat` 是否导入由用户选择，默认不导入。
- 导入后生成原生 `server-pack.json` 或 `managed-files.json`，否则后续无法做增量更新和修复。
- 任意完全 zip 更适合“导入一次”，不应直接作为长期更新源；长期更新使用原生清单。

### 7.4 元数据推断

完全 zip 可能没有清单，可以从以下位置推断：

- `mmc-pack.json` / `instance.cfg`
- `versions/*/*.json`
- `logs/latest.log`
- `mods` 内的 `fabric.mod.json`、`META-INF/mods.toml`、`META-INF/neoforge.mods.toml`
- `manifest.json` / `modrinth.index.json`

推断失败时，让用户选择游戏版本和加载器。**宁可多问一句，不要装错。**

S3 实现状态（2026-12-09）：

- 已实现 Modrinth、CurseForge、MultiMC/Prism、完整实例 ZIP 四类识别。
- CurseForge 解析 `manifest.json` 后，安装阶段通过官方批量 API 解析 `projectID/fileID`，校验项目类型、文件身份、大小、SHA-1 和下载 URL；需要运行时配置个人 API key。
- MultiMC/Prism 解析 `mmc-pack.json` 与 `instance.cfg`，只读取 `name`，绝不执行 `instance.cfg` 中的任何命令字段。
- 完整 ZIP 支持无包装、单层目录、`.minecraft/`、`minecraft/`；只接受唯一最佳游戏根，多个同分候选直接拒绝。
- 识别到 `server.properties` + `eula.txt` 或 `world/` 时拒绝为客户端整合包。
- 安装流水线支持 Modrinth、CurseForge 和元数据完整的完整实例 ZIP；MultiMC/Prism 仍只识别。完整 ZIP 缺少 Minecraft 版本，或包含 `mods/` 但无法识别加载器时，后端会在写入前拒绝。

## 8. 安装流水线

### 8.1 状态机

```text
Created
  → Detecting
  → NeedsUserInput（可选）
  → Planned
  → EnsuringBase
  → EnsuringLoader
  → Downloading
  → Extracting
  → Applying
  → Verifying
  → Completed

任意阶段 → Failed / Cancelled / RolledBack
```

每次状态变化写入 SQLite，进程重启后从最后一个已完成步骤继续。

### 8.2 步骤

1. **Detect**：识别包体，生成 `PackDescriptor`
2. **Plan**：把描述转换成 `InstallPlan`
3. **EnsureBase**：确保原版版本、libraries、assets
4. **EnsureLoader**：安装加载器，合并 version JSON
5. **Download**：下载远程文件，校验大小和 SHA-256
6. **Extract**：安全解压 overrides/embedded 文件
7. **Apply**：写入实例目录，遵守文件所有权
8. **Verify**：复验 managed files，生成实例清单
9. **Finalize**：标记实例可用，清理 staging

### 8.3 事务与回滚

- 每个实例的写入使用 `.mossbridge-tx` 事务工作区；日志记录目标相对路径、是否存在和备份位置。
- 覆盖型写入在安装前把原文件移入 backup；新文件失败时删除。
- `launcher_profiles.json` 这类需要 installer 原地修改的文件使用保留式备份：先复制备份，文件留在原位，失败时用备份恢复。
- 成功提交后清理事务目录；失败或进程中断时按日志逆序恢复。
- 启动安装任务时先调用 `FileTransaction::recover()`，恢复上次中断的事务。
- 每个实例一把写锁，避免并发安装/更新。
- 下载缓存可以全局共享，但实例写入必须串行。

### 8.4 文件所有权与更新

每个文件标记 `Pack` / `Launcher` / `User`：

- Pack 管理且当前哈希等于上次写入哈希：更新时替换或删除。
- Pack 管理但当前哈希不同：保留用户修改，标记冲突并提示。
- Launcher 管理：启动器自行维护，用户不可直接编辑。
- User：存档、截图、日志、个人配置等，更新时永不覆盖。

导出时默认排除 User 文件；需要包含存档/设置时，让用户明确勾选。

### 8.5 网络与进度

- 下载默认 HTTPS。
- 官方源优先，镜像地址配置化；BMCLAPI 只作为可选候选，遵守其使用规则。
- 支持重试、断点续传、镜像回退、并发上限。
- 每个文件校验 size + SHA-256；Mojang 资源按协议校验 SHA-1。
- 进度通过 Tauri event/channel 发到前端，前端只展示，不参与调度。
- 取消是协作式的：在安全点停止，保留已完成步骤。

## 9. 加载器与启动

### 9.1 LoaderProvider

```rust
pub trait LoaderProvider {
    fn resolve(&self, game_version: &str, loader: &LoaderRef) -> Result<ComponentManifest>;
    fn install(&self, ctx: &InstallContext, component: &ComponentManifest) -> Result<()>;
    fn build_launch_plan(&self, instance: &InstanceManifest) -> Result<LaunchPlan>;
}
```

V1 实现：

- Vanilla
- Fabric
- Quilt
- Forge
- NeoForge

当前只验证 Minecraft `1.21.1` 的精确版本，不追求全版本矩阵。

### 9.2 各加载器注意事项

- **Vanilla**：Mojang version manifest、client jar、libraries、assets、natives、arguments。
- **Fabric/Quilt**：meta JSON、profile 合并、libraries；相对简单。
- **Forge/NeoForge**：installer、`install_profile.json`、processors、输出校验；不能当普通 zip 处理。

Forge/NeoForge 的约束：

- 只支持服务器实际使用的精确版本。
- installer 在受控游戏目录运行，不提升权限。
- 捕获 stdout/stderr，失败时保留日志。
- 校验生成的 version JSON、加载器 client jar 和运行库下载结果。
- 失败保留日志并明确报错；版本目录与 `launcher_profiles.json` 已纳入事务回滚，共享 libraries 作为缓存保留。

S5 实现补充：NeoForge 与 Forge 通过官方 installer 的 headless `--installClient` 安装，并在下载阶段校验安装器哈希。Fabric/Quilt 获取官方 meta profile 后复用 `prepare_local_version`。启动器只合并生成后的版本 JSON，不自行复刻 installer processors。Java installer 与 Rust HTTP 客户端共享代理探测；当前 Java 侧只传代理主机和端口，不传凭据。

### 9.3 启动窄腰

```text
LoaderProvider.resolve/install
        ↓
ComponentManifest
        ↓
LaunchPlan
        ↓
Launch Engine（loader-agnostic）
```

差异应该变成数据，而不是散落在启动代码里的 `if/else`。

## 10. 数据与存储

### 10.1 目录

```text
%APPDATA%\Mossbridge\
  config.json
  launcher.db
  instances\
    <instance-id>\
      instance.json
      minecraft\
      logs\

%LOCALAPPDATA%\Mossbridge\
  cache\
  shared\
    meta\
    libraries\
    assets\
    java\
```

便携模式：如果 exe 同目录存在 `portable.flag`，使用 exe 同目录的 `data\`。

品牌迁移兼容：首次启动时，如果 `%APPDATA%\Mossbridge\minecraft` 不存在，启动器尝试把旧目录 `%APPDATA%\MCLauncher\minecraft` 原子迁移到新位置；迁移失败则继续使用旧目录，且不会覆盖已存在的新目录。

### 10.2 SQLite

使用 `rusqlite` bundled SQLite，WAL 模式，`busy_timeout`，迁移前备份。

建议表：

- `instances`
- `pack_sources`
- `install_tasks`
- `install_steps`
- `managed_files`
- `accounts`（只存元数据，令牌进系统凭据库）
- `settings`
- `launcher_state`

所有数据库调用放到 blocking 线程池，不阻塞 UI。

### 10.3 缓存与去重

V1 先做共享 `libraries/assets/java` 缓存和逐实例 mods 复制。
硬链接/reflink 去重作为后续优化，不进入 V1 关键路径。

## 11. 账号与安全

### 11.1 账号

- 微软设备码流程，使用自有 Azure 应用注册。
- 不使用 HMCL 的 client ID。
- 链路：Microsoft OAuth → Xbox Live → XSTS → Minecraft Services。
- 离线模式：用户名 + UUID 生成；是否允许由服务器 `online-mode` 决定。
- 令牌存 Windows Credential Manager/DPAPI，不写明文 JSON。
- 刷新失败时引导重新登录，不静默清空账号。

Mossbridge 还提供私服自己的托管账户，用来代替“游戏名就是身份”的离线账号：

- `offline`：接受游客；游客不能占用已登记游戏名。
- `managed`：只接受已登记并通过设备证明校验的账户；必须启用 CLI 访问密钥，否则拒绝启动。
- `mixed`：同时接受托管账户和游客；托管账户优先使用稳定身份。
- `accountId` 与 `playerUuid` 相同，创建后永不改变；改名不影响 UUID。
- 登记时只显示一次 6 位换绑码；服务端保存 Argon2id 哈希，不保存明文。
- 设备令牌由服务端生成并在换绑时轮换；Windows 客户端保存到 Credential Manager。
- 皮肤只接受 PNG，支持 64×64 和 64×32、Classic/Slim，上限 256 KiB；文件按 SHA-256 内容寻址。
- 没有邮箱或密码找回流程；丢失换绑码后由服务器管理员处理。

### 11.1.1 登录证明与 NeoForge 桥接

- 启动前，客户端用设备令牌做域分离派生，得到 UUID v8 形式的 128 位证明，并通过 Minecraft `auth_uuid` 传入登录包；原始设备令牌不进入游戏命令行或 Java 进程环境。
- 服务端单独保存登录证明的哈希，不从前缀复用设备令牌哈希；泄露账户文件不足以直接生成登录证明。
- `server-bridge` 只拦截 NeoForge 1.21.1 离线服务端的登录阶段，调用本地 CLI 的 `/v1/session/verify`，校验成功后替换 GameProfile。
- 桥接默认失败即拒绝；`-Dmossbridge.fail-open=true` 只用于调试，正式服务器不得开启。
- 桥接要求服务端 `online-mode=false`，并允许服务端进程访问 CLI；未部署桥接时，原版离线服务端仍按游戏名计算 UUID。
- 登录证明是静态 bearer 值，离线登录链路未加密，抓包后可在有效期内重放；它只是朋友私服的身份便利机制，不是强认证。
- 首次启用稳定 UUID 不会自动迁移旧世界中的玩家数据，服务器管理员需要自行制定迁移策略。
- 当前只把账户 UUID 和游戏名注入 GameProfile。原版客户端不接受未签名的服务器皮肤属性，因此皮肤目前用于启动器账户中心预览，不等于游戏内皮肤同步。

### 11.2 桌面安全

- Tauri 使用最小 capabilities。
- 不使用 `tauri-plugin-shell` 执行任意命令。
- IPC 命令白名单，所有路径参数校验在允许根目录内。
- 前端设置 CSP，禁止任意远程脚本。
- 日志脱敏：Authorization、refresh token、Microsoft/Xbox 响应中的敏感字段。
- 设备令牌、换绑码和 CLI 访问密钥不写入普通 JSON、日志、命令行参数或游戏进程环境。

### 11.3 包体安全

必须防：

- Zip Slip：`..`、绝对路径、盘符、UNC、NUL
- 符号链接/硬链接
- Zip bomb：总解压大小、文件数、压缩比、单文件大小上限
- Windows 大小写不敏感导致的重复路径
- 保留设备名（CON、NUL、COM1 等）
- 路径末尾空格/点
- 自动执行包内 `.exe`、`.bat`、`.ps1`

Forge installer 不属于普通包体，必须单独走受控安装流程。

### 11.4 信任边界

- 模组是未沙箱的 Java 代码，启动器无法保证其安全。
- 不把“文件校验通过”当成“模组可信”。
- 下载 URL 显示来源域名，异常来源给出警告。
- 不盗用第三方 API key、CDN、整合包资源。

## 12. 更新与修复

### 12.1 整合包更新

- V1 不搭后端，`server-pack.json` 和文件放在静态站点、对象存储或 GitHub Releases。
- 启动器只读 HTTPS 清单；需要国内速度时再接对象存储/CDN。
- 服务器可以在 Minecraft 端口的下一个端口提供 Mossbridge `manifest.json`，客户端据此判断“支持服务器 / 常规服务器”。
- 客户端只对清单中的客户端文件做 SHA-256 差异检查；完全一致时允许启动，有差异时提示更新、提供一键更新并阻止绕过。
- 服务端使用 `tools/server-cli` 生成清单和只读文件服务，文件中可以指向对象存储等外部 HTTP(S) 下载地址。
- 客户端支持多个服务器实例：默认实例沿用 `minecraft` 目录，新实例使用 `instances/<id>` 作为独立游戏目录，`versions`、`libraries`、`assets` 继续共享；受管 Java 运行时放在游戏目录之外。
- 读取新版本 `server-pack.json`
- 对比 managed files
- 下载变化文件
- 应用文件所有权规则
- 失败回滚
- 更新实例清单

### 12.2 启动器更新

- 已接入 Tauri updater 与 process 插件，更新端点为 `https://github.com/baicaibucai1/Mossbridge/releases/latest/download/latest.json`。
- 安装包使用 minisign 签名；公钥写入 `src-tauri/tauri.conf.json`，私钥只保存在发布机，不进入仓库。
- 发布时必须上传安装包、`.sig` 签名和 `latest.json`；`latest.json` 的 `platforms.windows-x86_64.url` 指向 NSIS 安装包。
- 启动后自动检查更新，设置页提供手动检查和安装入口；安装完成后调用 `relaunch` 重启启动器。
- Windows 代码签名证书不是 V1 硬要求，但公开分发前建议配置。
- 便携版可以手动下载覆盖；安装版不要自替换正在运行的 exe。

### 12.3 修复

- 校验所有 Pack/Launcher 管理的文件。
- 缺失或哈希不符的重新下载。
- 用户文件不参与修复。
- 修复结果写入日志，不静默修改用户配置。

### 12.4 整合包导出

- 原生导出：`server-pack.json` + 选中的 overrides + 可选嵌入文件。
- 默认排除 User 文件：存档、截图、日志、账号信息、个人设置。
- 需要包含存档/设置时，必须由用户明确勾选。
- 导出前校验：无绝对路径、无重复路径、无敏感信息、无未授权再分发文件。
- `.mrpack` 导出已实现：当前将实例内容写入 `overrides/`、`files` 为空，生成可被本启动器重新识别和安装的包；导出目标不能位于实例目录内部。
- `.mrpack` 可以在 `overrides/.mossbridge/server.json` 携带服务器地址和显示名；服务端 CLI `pack` 命令会自动写入，客户端识别后自动填入实例，安装时不会把 `.mossbridge/` 写入游戏目录。
- CurseForge 导出暂不做。

## 13. 许可证与 clean-room

- HMCL 是 `GPL-3.0-or-later WITH AdditionRef-HMCL`。
- 本项目**不复制 HMCL 源码、资源、图标、文案或构建产物**。
- HMCL 只作为行为参考和黑盒对照，不作为依赖。
- 优先依据公开规范实现：
  - Mojang version manifest / launchermeta
  - Fabric meta
  - NeoForge/Forge 公开安装文档
  - Modrinth `.mrpack` 规范
  - CurseForge 整合包 manifest 文档
  - MultiMC/Prism 实例格式文档
- AI 生成代码时，不把 HMCL 源码贴进提示词；用规格、JSON 样例和黑盒测试描述行为。
- 第三方库只使用 MIT/Apache-2.0/BSD 等宽松许可；引入 GPL 依赖前必须重新评估项目许可证。
- 不使用 HMCL 的 Microsoft client ID、CurseForge API key、官方更新签名。
- 公开分发前，项目许可证需单独确定。

## 14. 测试策略

### 14.1 单元测试

- 包体识别与置信度
- ZIP 路径安全
- manifest 解析与字段映射
- 哈希、大小、版本解析
- classpath/arguments 生成
- 文件所有权与更新规则

### 14.2 集成测试

- 本地 HTTP 测试服务器（下载、重试、断点）
- 小型 fixture 包：原生、mrpack、CurseForge、完全 zip
- 损坏包：缺 manifest、路径穿越、大小写冲突、zip bomb
- SQLite 迁移与任务恢复

### 14.3 手工矩阵

- 干净 Windows 10/11 虚拟机
- 未安装 Java
- 无 WebView2
- 中文路径/空格路径
- 断网、限速、断点续传
- 磁盘空间不足
- 无管理员权限
- 杀毒软件误报
- 安装中断后重启恢复

### 14.4 黑盒对照

同一个整合包分别用 HMCL 和本项目安装，比较：

- 生成的 version JSON
- classpath 与启动参数
- 最终文件清单
- 实际启动结果

只比较行为，不复制实现。

## 15. V1 完成定义

V1 完成时，以下场景必须走通：

1. 干净 Windows 10/11 x64，无 Java，安装启动器。
2. 微软登录成功，或离线模式可用。
3. 导入 `.mrpack`、CurseForge zip、完全 zip 各一个样本。
4. 安装原版 + 当前服务器加载器。
5. 启动游戏并自动进入服务器。
6. 修改内存/Java/窗口设置后，重启仍生效。
7. 整合包更新只改 managed files，不覆盖用户存档和设置。
8. 文件损坏后可修复。
9. 安装中断后可恢复，失败可回滚。
10. 日志可定位常见错误，敏感信息不落盘。
11. Core 可以在 CLI 中独立运行测试。

## 16. 里程碑

| 阶段 | 内容 | 退出条件 |
|---|---|---|
| M0 | 架构文档 + spike | 文档评审通过，spike 结论明确 |
| M1 | Core 原版启动 | CLI 可安装并启动原版 1.21.1 |
| M2 | 包体与安装流水线 | 能识别并安装四类包 |
| M3 | 加载器 | 当前服务器加载器可安装/启动 |
| M4 | UI | 首页、设置、整合包、日志可用 |
| M5 | 加固 | 更新、修复、异常、干净环境测试通过 |

## 17. 待确认

这些问题不阻塞文档定稿，但会在对应阶段前确认：

1. 服务器精确的 Minecraft 版本、加载器类型和加载器版本。
2. 服务器是否 `online-mode=true`；朋友是否都有微软账号。
3. 朋友实际使用的整合包格式：CurseForge、Modrinth、完全 zip 各占多少。
4. 项目是否开源；如果开源，选 MIT 还是 Apache-2.0。
5. 是否允许使用 CmlLib/PortableMC 这类宽松许可库作为底层加速器，还是全部自研。
6. 启动器分发方式：GitHub Releases、对象存储、群文件。
7. 是否需要便携模式作为默认。
8. 最低 Windows 版本是否只支持 Windows 10/11。
9. CurseForge 下载已确定使用用户自己的 API key；项目不内置共享 key，后续如需公开分发再评估申请组织 key。

## 18. 决策记录

| 日期 | 决策 | 备注 |
|---|---|---|
| 2026-12-08 | V1 Windows-only | 安卓后续单独评估 |
| 2026-12-08 | Tauri 2 + Rust Core + React/TS | 接受 Rust 开发成本，换取包体与移植性 |
| 2026-12-08 | 完全重做，HMCL 仅行为参考 | 不使用 HMCLCore，不复制 HMCL 代码 |
| 2026-12-08 | 包体识别支持标准包 + 完全 zip | 统一映射到 PackDescriptor |
| 2026-12-08 | 首个包体识别器支持 Modrinth `.mrpack` | 只读中央目录与清单，不执行安装；已接入 UI 与 CLI |
| 2026-12-08 | 加载器差异收敛到 LoaderProvider | 启动引擎只认 LaunchPlan |
| 2026-12-09 | 启动后直接进入服务器 | Minecraft 1.21.1 使用 `--quickPlayMultiplayer`，不进入主界面 |
| 2026-12-09 | Windows 使用一体式无边框窗口 | 品牌栏承担拖动区域，并提供最小化、最大化与关闭控制 |
| 2026-12-09 | 增加 Mossbridge 服务器同步探测 | 清单必须匹配服务器地址；支持外部下载 URL；客户端先做差异检查 |
| 2026-12-09 | 服务端 CLI 迁移到 Rust 静态二进制 | 客户端和服务端共享 `mossbridge-protocol`；Linux 发布不再依赖 Python |
| 2026-12-09 | 增加多服务器实例切换 | 实例拥有独立游戏目录；默认实例兼容现有 `minecraft` 数据 |
| 2026-12-09 | 受管 Java 运行时移出游戏目录 | 自动安装 Temurin JRE 21，校验 SHA-256；避免整合包 overrides 写入可执行 Java |
| 2026-12-09 | NeoForge 使用官方 installer headless 安装 | 安装器校验 SHA-256；启动器负责版本继承合并与启动计划，不复制 Forge 安装器逻辑 |
| 2026-12-09 | 系统代理自动探测 | Windows 读取 Internet Settings；Rust HTTP 与 Java installer 共用主机/端口，展示时忽略用户信息 |
| 2026-12-09 | 微软登录使用标准设备码与 Windows Credential Manager | 不内置第三方 client ID；refresh token 安全存储，access token 不落盘，启动参数注入 `msa` 身份 |
| 2026-12-09 | CurseForge 使用官方批量 API 与用户个人 API key | 不绕过官方 key 限制；key 存 Windows Credential Manager，支持环境变量覆盖 |
| 2026-12-09 | 完整实例 ZIP 作为可安装格式 | 跳过运行库、资源、日志、存档和个人文件；版本或加载器不明确时阻止安装 |
| 2026-12-09 | Fabric/Quilt 使用官方 meta profile | 先安装原版，再合并 loader profile 和 Maven 运行库；不自行复刻加载器逻辑 |
| 2026-12-09 | 安装写入使用可恢复文件事务 | 事务日志落盘；覆盖前备份，失败逆序恢复；`launcher_profiles.json` 使用复制备份避免丢失用户配置 |
| 2026-12-09 | 实例导出为 `.mrpack` | 文件写入 `overrides/`，默认排除存档和个人设置；导出包可被本启动器重新导入 |
| 2026-12-10 | 服务器控制是否自动直连 | `autoJoin` 缺省为 `true`；服务器可设为 `false`，启动器随后只进入游戏主界面 |
| 2026-12-10 | 启动前同步统一游戏偏好 | 默认简体中文、50% 鼠标灵敏度、100% 主音量；以事务方式更新当前实例 `options.txt` 的 `lang:`、`mouseSensitivity:` 和 `soundCategory_master:`，保留其他设置 |
| 2026-12-10 | 私服账户使用稳定 UUID 与换绑码 | `offline` / `managed` / `mixed` 三种模式；账户 ID 永不随游戏名变化，换绑码只存 Argon2id 哈希 |
| 2026-12-10 | NeoForge 登录桥接使用设备证明 | 客户端只把令牌派生的证明放入 `auth_uuid`；服务端 Mixin 调用 CLI 验证并替换离线 GameProfile，默认失败关闭 |
| 2026-12-10 | 账户文件分离令牌与证明哈希 | 设备证明使用域分离和 UUID v8 标记，服务端保存独立证明哈希；`managed` 模式强制要求 CLI 访问密钥 |

## 19. 后续扩展（非 V1）

- **Android**：单独做 Kotlin/Java 壳，接入 FCL/Amethyst 运行时；可以复用包格式、Core 的部分领域逻辑和 UI 设计，但不能假设 Tauri UI 复用就等于游戏运行时复用。
- **Rust 服务端**：客户端只关心服务器地址、版本和协议；服务端实现变化不影响 V1 启动器。
- **跨平台桌面**：Tauri 前端可以复用；Windows 专属能力继续留在 `launcher-windows`，通过平台 trait 隔离。
