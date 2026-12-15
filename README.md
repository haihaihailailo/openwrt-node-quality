# openwrt-node-quality (`luci-app-node-quality`)

面向 OpenWrt + OpenClash (Mihomo) 的轻量原生节点纯净度动态优选软件。

## 核心特性

- **零常驻内存**：无后台守护进程，通过 OpenWrt `rpcd` 按需触发，定时由系统 `cron` 调度。
- **纯 Rust 静态编译（`aarch64-unknown-linux-musl`）**：零系统库依赖，内置纯 Rust `rustls` TLS 1.3，不依赖路由器旧版 OpenSSL，兼容 OpenWrt 21.02 与 OpenWrt 24/25。
- **多槽隔离并发探测**：对当前激活订阅自动注入 4 路仅回环 `127.0.0.1:17896..17899` 隔离探测入站与隐藏选择组，绝不干扰日常上网策略组。
- **多订阅切换与隔离沙盒检测（v1.2.0+）**：自动发现 `/etc/openclash/config/` 下的全部订阅配置，在 LuCI 看板自由切换查看与检测任意订阅。检测**非当前激活订阅**时自动启动仅回环临时隔离沙盒 Mihomo（动态回环端口、继承主 OpenClash 绕过 GID 防止透明代理套娃、0 规则集、测完自动清理进程与临时目录），**全屋零断网、零常驻进程**。支持单订阅检测与一键「检测全部」，并支持将非 6 大地区节点归入「其他」分类统一展示。
- **8 档统一纯净度模型与地区/AI 策略解耦（v1.3.0+）**：完整支持 6 源出口/质量判定（`ipLocate`、`ipApiIs`、`proxyCheck`、`ipQuery`、`ip-api.com`、多源出口 IP），按 `T1`（住宅纯净）→ `T2`（商宽/移动）→ `T3`（机房干净）→ `T4a/T4b/T4c` → `T5` → `T6` 分层，带 72h IP 共享缓存、AI 最高档粘性防飘 IP 与防震荡零重启指纹。`*-AI-自动` 始终锁定最高纯净度；普通地区自动组支持 3 种可配策略：**低延迟优先（默认 `latency_first`，保持 Mihomo 原生实时 `url-test` 不锁慢家宽）**、**均衡（`balanced`，同区高延迟自动降档兜底）**与**严格纯净度优先（`purity_first`）**。
- **原生 LuCI 界面**：挂载在 **服务 → 节点质量**，复用路由器管理员登录认证，支持订阅切换、8 档质量看板、多条件筛选搜索、单订阅/全订阅检测与强制刷新、实时阶段与沙盒进度、参数设置、运行日志与 **GitHub Releases 在线检查更新 / SHA-256 校验一键更新**。
- **自动发版**：推送 `v*` 标签后由 GitHub Actions 自动测试、交叉编译并发布 `.ipk` 与 `SHA256SUMS.txt` 至 Releases。

## 常用命令行（OpenWrt）

```sh
# 列出已发现的全部 OpenClash 订阅
node-quality profiles

# 检测当前激活订阅（现网热通道）
node-quality run

# 使用隔离沙盒检测指定订阅（不切换不重启主 OpenClash）
node-quality run --profile <订阅名>

# 依次检测全部订阅（非当前订阅自动走隔离沙盒）
node-quality run --all

# 检查/应用 GitHub Releases 在线更新
node-quality update --check
node-quality update --apply
```

## 本地测试与构建

```powershell
# 运行单元测试
cargo test

# 校验 LuCI 前端 JS 语法
node --check openwrt/www/luci-static/resources/view/node-quality/index.js

# 交叉编译 ARM64 musl Release 二进制
cargo build --release --target aarch64-unknown-linux-musl

# 打包标准 OpenWrt .ipk 安装包
python tools/build_ipk.py
```

## 安装与卸载（OpenWrt）

```sh
opkg install /tmp/luci-app-node-quality_1.3.0-1_aarch64_cortex-a53.ipk
opkg remove luci-app-node-quality
```
