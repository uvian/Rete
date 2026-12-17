# 01. Limes 总体架构大纲

## 1. 项目背景与定位

Limes 面向企事业单位与设计院等典型局域网办公环境，解决老旧内网通讯软件（如内网通、飞秋）存在的界面陈旧、仅限 Windows、跨网段无法自动发现、缺乏移动端以及大文件传输易中断等痛点。

**核心设计目标**：
- **零运维去中心化**：无需中心服务器、无需路由器特殊配置、无需管理员权限，局域网内开箱即用。
- **跨网段跃点穿透**：自动利用办公室内同时连接有线与 Wi-Fi 的双宿主节点做加密流式中继，打通有线台式机与无线笔记本/安卓手机之间的孤岛。
- **7×24 长期稳定**：低内存常驻、断网/休眠自动自愈、大文件断点续传与秒传、协议向前兼容。
- **大厂级离线效率**：集成隐藏窗口截图、桌面贴图、纯离线 OCR、文件夹流式传输与异设备同账号协同。

## 2. 分层架构（Headless Core + Thin UI）

```text
+-----------------------------------------------------------------------+
|                           Thin UI Layer                               |
|  +------------------------------+  +-------------------------------+  |
|  | Windows Desktop (Tauri v2)   |  | Android Native (Kotlin/Compose)| |
|  | - React+TS+Tailwind+Lucide   |  | - Share Sheet / Foreground Svc|  |
|  | - 关闭主窗即销毁 WebView2    |  | - 原生列表流畅滚动            |  |
|  | - 纯Win32 原生截图/长截/贴图 |  | - UniFFI 调用 .so             |  |
|  +--------------+---------------+  +---------------+---------------+  |
+-----------------|----------------------------------|------------------+
                  | Tauri IPC / Events               | UniFFI Bindings
+-----------------|----------------------------------|------------------+
|                 v            lm-core               v                  |
|  会话与联系人状态机 | 多端增量同步 | 传输调度器 | 统一事件总线        |
+--------+----------------+----------------+----------------+-----------+
         |                |                |                |
  +------+------+  +------+------+  +------+------+  +------+------+
  |  lm-proto   |  |  lm-crypto  |  |   lm-net    |  | lm-storage  |
  | 协议与版本  |  | 双层密钥    |  | 多网卡发现  |  | SQLite WAL  |
  | 序列化定义  |  | E2EE/BLAKE3 |  | QUIC/跃点   |  | FTS5 / CAS  |
  +-------------+  +-------------+  +-------------+  +-------------+
```

## 3. Monorepo Workspace 目录结构

```text
limes/
├── Cargo.toml                  # Workspace 根配置与统一依赖版本管理
├── AGENTS.md                   # Antigravity 工程宪法
├── docs/                       # 冻结的设计规格与分阶段执行文档
├── scripts/                    # verify.ps1 / verify.sh 验收门禁脚本
├── assets/
│   └── models/ocr/             # 本地离线 RapidOCR/PP-OCRv4 ONNX 模型目录（不入 Git）
├── crates/
│   ├── lm-proto/               # 纯数据结构、版本号、能力位、Postcard 编解码
│   ├── lm-crypto/              # Ed25519 UserID/DeviceID 证书链、X25519+ChaCha20-Poly1305、BLAKE3
│   ├── lm-storage/             # SQLite (WAL+FTS5)、Schema Migration、CAS 缓存、.part 分片管理
│   ├── lm-net/                 # 物理网卡枚举、UDP Beacon/Gossip、QUIC (quinn)、跃点中继转发
│   ├── lm-ocr/                 # 独立离线 OCR crate（基于 ort ONNX Runtime，桌面端按需启用）
│   ├── lm-core/                # 应用层业务编排：账号配对、消息路由、群聊补偿、文件队列、事件广播
│   └── lm-ffi/                 # UniFFI 接口封装，供 Android Kotlin 编译为 .so 调用
├── apps/
│   ├── desktop/                # Tauri v2 工程（src-tauri + 前端工程 + 原生截图贴图模块）
│   └── android/                # 原生 Android 工程（Kotlin + Jetpack Compose + ForegroundService）
└── tools/
    └── cli-node/               # 无头命令行节点（用于多进程模拟局域网与双网卡跃点集成测试）
```

## 4. 长期稳定运行（7×24）四大工程保障

1. **进程与内存治理**：
   - 单实例文件锁（Single Instance Lock），防止重复双击抢占端口或锁死数据库。
   - 桌面端关闭主窗口退至系统托盘时，主动销毁 WebView2 窗口实例，后台常驻内存控制在 10–20MB；再次点击托盘时毫秒级重建 UI 并从 `lm-core` 同步当前状态。
2. **休眠唤醒与网络抖动自愈**：
   - 监听操作系统网络接口变更事件（Windows IP Helper / Android ConnectivityManager），网卡增减或系统从睡眠唤醒后，自动重建多网卡 UDP Socket，立即发送全网段 `DiscoveryBeacon` 宣告回归，并触发同账号及群聊的离线消息补偿拉取。
   - 传输层基于 QUIC（`quinn`），支持原生多路复用（发大文件绝不阻塞发文字）与连接迁移（有线拔线切 Wi-Fi 不中断）。
3. **版本协商与数据库自动迁移**：
   - 所有握手与广播包携带 `proto_version` 与 `capability_flags`，保证办公室新老版本混用时平滑降级。
   - `lm-storage` 内置按序递增的 SQLite Migration 机制，升级客户端自动平滑迁移历史记录与索引。
4. **磁盘配额与自清理**：
   - 运行日志采用按日轮转与体积上限（默认单文件 10MB，最多保留 7 个）。
   - CAS 小媒体缓存支持自动按天/按容量 LRU 清理，防止多年使用撑爆系统盘。
