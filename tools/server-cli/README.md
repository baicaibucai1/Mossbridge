# Mossbridge Server CLI

Mossbridge 项目的正式服务端组件。它把一份客户端文件目录转换成可校验的更新清单，并通过只读 HTTP 服务提供给启动器。

服务端和客户端共享 [`mossbridge-protocol`](../../crates/mossbridge-protocol/src/lib.rs) 中的清单数据结构、路径规则和 URL 校验。Linux 发布产物是静态 musl 单文件，不依赖 Python、JVM 或其他运行时。

完整协议见 [`docs/server-sync.md`](../../docs/server-sync.md)。

## 构建

Windows 或本机调试：

```powershell
cargo build -p mossbridge-server --release
```

Linux 静态二进制：

```bash
rustup target add x86_64-unknown-linux-musl
RUSTFLAGS="-C linker=$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld -C link-self-contained=yes" \
cargo build -p mossbridge-server --release --target x86_64-unknown-linux-musl
```

产物：

```text
target/x86_64-unknown-linux-musl/release/mossbridge-server
```

可以把二进制复制到任意相同架构的 Linux 服务器。`file` 应显示 `statically linked`。

上面的命令使用 Rust 工具链自带的 `rust-lld` 和 self-contained 链接，不需要额外安装 `musl-gcc`。如果目标机已经准备了 musl 交叉工具链，也可以把 `linker` 换成 `musl-gcc`。

## 生成清单

```powershell
target\release\mossbridge-server.exe build `
  --root D:\MossbridgeClient `
  --out D:\MossbridgeUpdate `
  --name "Rhyme MC" `
  --pack-version 1.5.1 `
  --minecraft 1.21.1 `
  --loader-kind neoforge `
  --loader-version 21.1.268 `
  --server mcp16.rhymc.com:1083
```

输出目录结构：

```text
MossbridgeUpdate/
  manifest.json
  files/
    <sha256>/
      mods/...
      config/...
```

`build` 会：

- 计算每个文件的 SHA-256 和大小。
- 生成稳定的 `revision`，客户端可据此判断是否有更新。
- 默认排除存档、日志、截图、崩溃报告和用户选项等本地文件。
- 拒绝符号链接、路径穿越、Windows 保留文件名、大小写冲突以及文件/目录同名。
- 校验服务器地址、加载器类型、外部 URL 和公告字段。
- 使用内容寻址文件路径，并最后原子替换 `manifest.json`。
- 对已存在且哈希正确的内容文件直接复用，损坏时自动修复。

需要排除其他文件时可重复传入 `--exclude`：

```powershell
target\release\mossbridge-server.exe build ... --exclude "*.bak" --exclude "config/private/*"
```

## 外部下载链接

文件可以托管在对象存储或其他下载服务器。传入一个路径到 URL 的 JSON 映射：

```json
{
  "mods/example.jar": "https://cdn.example.com/mods/example.jar",
  "resourcepacks/example.zip": "https://cdn.example.com/packs/example.zip"
}
```

```powershell
target\release\mossbridge-server.exe build ... --links D:\links.json
```

被映射的文件仍参与 SHA-256 校验，但不会复制到清单服务器的输出目录。客户端会把相对 `url` 解析为相对清单地址的路径；绝对 URL 则直接作为下载源。

## 检查清单

```powershell
target\release\mossbridge-server.exe inspect --root D:\MossbridgeUpdate
target\release\mossbridge-server.exe inspect --root D:\MossbridgeUpdate --json
```

## 启动服务

```powershell
target\release\mossbridge-server.exe serve `
  --root D:\MossbridgeUpdate `
  --bind 0.0.0.0 `
  --port 35384
```

服务端口必须是 **Minecraft 游戏端口 + 1**，否则客户端无法自动发现：

```text
https://<server>:<game-port + 1>/manifest.json
```

例如游戏地址是 `mc3.rhymc.com:35383`，发布服务就应监听 `35384`。也可以把清单反向代理到 `https://<server>/.well-known/mossbridge.json`。

## 发布整合包目录

实例管理可以从服务端 CLI 获取 `.mrpack` 整合包目录。把一个或多个 `.mrpack` 文件放在单独目录的顶层，然后启用目录接口：

```powershell
target\release\mossbridge-server.exe serve `
  --root D:\MossbridgeUpdate `
  --packs-dir D:\MossbridgePacks `
  --bind 0.0.0.0 `
  --port 35384
```

访问密钥建议通过环境变量提供，避免出现在 shell 历史和进程参数中：

```powershell
$env:MOSSBRIDGE_ACCESS_KEY = "<至少 8 位的访问密钥>"
target\release\mossbridge-server.exe serve --root D:\MossbridgeUpdate --packs-dir D:\MossbridgePacks --port 35384
```

也可以显式传入 `--access-key`，但只建议在临时联调时使用。服务启动日志只显示鉴权是否启用，不会打印密钥。

访问密钥必须是 8–512 位可见 ASCII 字符；服务本身只提供 HTTP，公网部署必须在前面配置 HTTPS 反向代理，否则 Bearer 密钥会以明文经过网络。

接口：

- `GET /v1/packs`：返回整合包目录 JSON。
- `GET /v1/packs/<id>/download`：下载对应的 `.mrpack`。
- `HEAD` 与 `GET` 行为一致，但不返回响应体。

配置了访问密钥后，这两个接口必须携带：

```text
Authorization: Bearer <访问密钥>
```

`healthz`、`manifest.json` 和 `files/` 仍然公开，以兼容现有客户端同步协议。整合包目录只接受与目录接口同 scheme、host 和 port 的下载地址，避免 Bearer 密钥被转发到第三方站点。

目录在服务启动时扫描一次，只读取 `--packs-dir` 顶层的普通 `.mrpack` 文件；符号链接、子目录和非 `.mrpack` 文件会被忽略。新增或替换整合包后需要重启服务才能刷新目录。目录为空时接口仍返回有效空列表。

目录条目包含 `id`、`name`、`fileName`、`size`、`sha256` 和 `downloadUrl`。`id` 由文件名稳定生成，整合包内容更新不会改变 `id`；客户端下载后会校验目录给出的 SHA-256。

`--packs-dir` 必须位于 `--root` 发布目录之外，否则服务会拒绝启动，防止整合包通过静态文件路由绕过 Bearer 鉴权。静态文件路由只公开 `manifest.json`、`files/` 和 `.well-known/mossbridge.json`。

健康检查：

```text
http://<server>:35384/healthz
```

服务只允许读取输出目录中的普通文件，目录列表关闭。清单使用 `no-cache`；内容寻址文件使用 `public, max-age=31536000, immutable`；404 和错误响应使用 `no-store`。

旧版本的内容寻址文件不会在每次构建时自动删除，可按需清理 `files/` 下不再被 `manifest.json` 引用的哈希目录。

`--server` 是必填项。`--name`、`--pack-version`、`--minecraft`、加载器版本和外部 URL 都有长度与字符校验；发布前失败会直接退出，不会留下半份输出目录。

## 生成整合包

`pack` 从客户端目录生成 `.mrpack`，并把服务器地址写入 `overrides/.mossbridge/server.json`：

```powershell
target\release\mossbridge-server.exe pack `
  --root D:\MossbridgeClient `
  --out D:\MossbridgePacks `
  --name "Rhyme MC" `
  --pack-version 1.5.1 `
  --minecraft 1.21.1 `
  --loader-kind neoforge `
  --loader-version 21.1.268 `
  --server mc3.rhymc.com:35383
```

输出文件为 `<输出目录>/mossbridge-<名称>-<版本>.mrpack`，其中 `files` 为空，客户端文件全部放在 `overrides/`。元数据格式为：

```json
{
  "schemaVersion": 1,
  "server": "mc3.rhymc.com:35383",
  "name": "Rhyme MC"
}
```

客户端识别后会自动使用该地址创建实例；安装时 `.mossbridge/` 会被排除，不会写入游戏目录。与 `build` 共用同一套排除规则：存档、日志、截图、`options.txt`、`servers.dat` 和启动器账号文件不会被打包。`pack` 的输出目录必须在源目录之外。

默认服务是 HTTP，适合内网或临时联调。公网部署应在前面加 Nginx/Caddy HTTPS 反向代理；当前清单还没有签名。

## 测试

```powershell
cargo test -p mossbridge-protocol -p mossbridge-server
```

覆盖共享协议、路径冲突、URL 校验、构建、内容寻址、外部链接、篡改修复、HTTP 缓存头和目录列表关闭。

## Linux systemd

仓库内提供了收紧权限后的服务单元。先把静态二进制安装到 `/opt/mossbridge/mossbridge-server`：

```bash
install -m 755 mossbridge-server /opt/mossbridge/mossbridge-server
install -m 644 mossbridge-update.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now mossbridge-update.service
```

服务默认读取 `/opt/mossbridge/public`，监听 `35384`，并以无登录权限的 `mossbridge` 用户运行。若游戏端口不是 `35383`，需要同步修改 unit 中的 `--port`。
