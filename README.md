# openwrt-node-quality (`luci-app-node-quality`)

面向 OpenWrt + OpenClash (Mihomo) 的轻量零常驻节点质量动态优选插件：融合 8 档 IP 纯净度、延迟与多线程限流下载测速的三维综合评分、AI 组纯净度防低速降档保护、多订阅隔离沙盒与原生 LuCI 界面。

## 核心特性

- **零常驻内存**：无后台守护进程，通过 OpenWrt `rpcd` 按需触发，定时由系统 `cron` 调度。
- **纯 Rust 静态编译（`aarch64-unknown-linux-musl`）**：零系统库依赖，内置纯 Rust `rustls` TLS 1.3，不依赖路由器旧版 OpenSSL，兼容 OpenWrt 21.02 与 OpenWrt 24/25。
- **多槽隔离并发探测**：对当前激活订阅自动注入 4 路仅回环 `127.0.0.1:17896..17899` 隔离探测入站与隐藏选择组，绝不干扰日常上网策略组。
- **多订阅切换与隔离沙盒检测（v1.2.0+）**：自动发现 `/etc/openclash/config/` 下的全部订阅配置，在 LuCI 看板自由切换查看与检测任意订阅。检测**非当前激活订阅**时自动启动仅回环临时隔离沙盒 Mihomo（动态回环端口、继承主 OpenClash 绕过 GID 防止透明代理套娃、0 规则集、测完自动清理进程与临时目录），**全屋零断网、零常驻进程**。支持单订阅检测与一键「检测全部」，并支持将非 6 大地区节点归入「其他」分类统一展示。
- **地区 / AI 独立多策略 + 场景预设（v1.5.0+）**：在 LuCI 设置页将**普通地区自动组**与**AI 自动组**清晰分区，并提供「日常均衡」「极致速度」「原生低延迟」「严格纯净」一键场景预设，无需改代码即可按需切换：
  - **普通地区自动组（4 档）**：综合评分固定顺位（默认 `weighted_fallback`）、低延迟优先（`latency_first`）、均衡降档（`balanced`）、严格纯净度优先（`purity_first`）。
  - **AI 自动组（3 档）**：纯净优先 · 低速安全让位（默认 `purity_balanced`，`<15 Mbps` 降 1 档、`<5 Mbps` 降 2 档，干净节点封顶只降至 `T3` 同级、绝不降进脏 IP）、严格纯净度优先（`purity_strict`）、三维综合评分（`weighted`）。
- **8 档统一纯净度模型 + 决赛圈串行限流测速（v1.4.0+）**：完整支持 6 源出口/质量判定（`ipLocate`、`ipApiIs`、`proxyCheck`、`ipQuery`、`ip-api.com`、多源出口 IP），按 `T1`（住宅纯净）→ `T2`（商宽/移动）→ `T3`（机房干净）→ `T4a/T4b/T4c` → `T5` → `T6` 分层，带 72h IP 共享缓存与 24h 速度缓存。巡检决赛圈采用**单槽串行独占带宽 + 节点内多线程流**（默认 2 线程、`3s / 25 MB` 封顶、零落盘）避免多节点并发互相抢宽带，按可配权重（默认纯净度 25 / 延迟 35 / 速度 40）计算三维综合分。
- **按需多线程单节点 / 当前出口测速（v1.4.1+）**：支持在 LuCI 顶栏一键测试当前「节点选择」或任意策略组实际落地的出口节点，或在节点明细表对单个节点直接测速；全程走独立回环探测槽多线程并发流式限流（默认 4 线程、`5s / 200 MB` 封顶），充分跑满高带宽节点且不干扰日常上网，结果实时写入速度缓存与看板。
- **原生 LuCI 界面**：挂载在 **服务 → 节点质量**，复用路由器管理员登录认证，支持订阅切换、8 档质量与三维综合分看板、当前出口/单节点一键测速、多条件筛选搜索、单订阅/全订阅检测与强制刷新、实时阶段与沙盒进度、权重与测速参数设置、运行日志与 **GitHub Releases 在线检查更新 / SHA-256 校验一键更新**。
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

# 手动测试当前「节点选择」落地出口的实时下载速度（隔离探测槽执行）
node-quality speedtest --group "节点选择"

# 手动测试指定节点的实时下载速度（可选 --secs 5 --mb 200 --threads 4）
node-quality speedtest --node "<节点名>" --secs 5 --mb 200 --threads 4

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
opkg install /tmp/luci-app-node-quality_1.5.0-1_aarch64_cortex-a53.ipk
opkg remove luci-app-node-quality
```
