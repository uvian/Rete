# 02. 身份认证、多网卡发现与跃点穿透协议规范

本文件为 `lm-proto`、`lm-crypto` 与 `lm-net` 的冻结契约。内部二进制序列化统一使用 `postcard`（紧凑、无反射开销、跨端零歧义）。

## 1. 双层密码学身份体系（支撑异设备同账号）

不再以 IP 地址标识同事，而是采用两层密钥结构：

- **账号主身份（`UserID`）**：
  - 首次使用生成一对 `Ed25519` 主密钥 `(user_sk, user_pk)`。
  - `UserID = BLAKE3(user_pk)`（32 字节），唯一标识办公室中的“某一位同事”。
- **设备子身份（`DeviceID`）**：
  - 每台设备（台式机、笔记本、安卓手机）独立生成一对 `Ed25519` 设备密钥 `(dev_sk, dev_pk)` 以及一对用于密钥协商的 `X25519` 静态公钥 `dev_dh_pk`。
  - `DeviceID = BLAKE3(dev_pk)`（32 字节）。
  - **设备授权证书（`DeviceCert`）**：由 `user_sk` 对 `(user_pk, dev_pk, dev_dh_pk, device_name, device_type, issued_at)` 签名生成。任何同事收到该证书即可离线验证“这台手机确实属于张三”，防伪造。

### 异设备扫码配对流程（电脑 → 安卓）
1. 电脑端生成一次性 32 字节配对临时密钥 `pairing_secret` 与短时效二维码（含电脑的 `user_id`、`device_id`、`dev_pk`、本机直连地址列表、当前已知可达桥接地址列表、`pairing_secret`、过期时间 120s）。
2. **跨网段配对可达性**：安卓端扫码后优先尝试二维码中的直连地址；若电脑位于纯有线网段而手机位于 Wi-Fi 网段，手机自动查本地 `RouteTable` 中该 `device_id` 的 `BridgeGossip` 跃点路径（或二维码附带的桥接地址），通过 Stream `0x03` 跃点直达电脑的 Stream `0x05 (Pairing)`。
3. 双方在配对流上基于 `pairing_secret` 与临时 X25519 密钥协商并通过 `HKDF-SHA256` 派生一次性加密通道（`ChaCha20-Poly1305`），手机提交自身的 `(dev_pk, dev_dh_pk, device_name, device_type)`。
4. **最小权限签发原则**：默认情况下，电脑端**仅签发 `DeviceCert`**（由电脑持有的 `user_sk` 签名）及基础账号资料（`user_pk`, `display_name`, `department`, 头像哈希）下发给手机，**不向手机导出主私钥 `user_sk`**，从而降低手机丢失导致主身份泄露的风险（换机迁移主身份另走显式导出恢复密钥流程）。配对完成后立即作废 `pairing_secret`。
5. 同账号设备互连时，双方只要验签对方的 `DeviceCert` 具有相同的 `user_pk`（即同 `UserID`），即视为受信任的自有设备，无需额外维护静态共享同步密钥。

## 2. 多网卡感知与局域网发现

### 物理网卡过滤规则
`lm-net` 启动及网络变更时枚举本机全部 IPv4 接口，过滤以下接口：
- `Loopback`（127.0.0.0/8）、未启用（DOWN）接口、链路本地地址（169.254.0.0/16）。
- 已知虚拟网卡（名称或特征匹配 `vEthernet (WSL)`, `Docker`, `Hyper-V`, `VMware`, `VirtualBox`, `Tailscale`, `Clash`, `Meta`, `ZeroTier`, `WireGuard`, `Radmin`, `Hamachi`, `utun` 等，同时支持 `limes.toml` 中 `allow_nic_keywords` 白名单与 `ignored_nic_keywords` 黑名单覆盖）。

若剩余活跃接口覆盖 **≥ 2 个不同子网**（如同时连有线 `192.168.1.0/24` 和 Wi-Fi `10.10.0.0/24`），本机自动置位 `is_bridge = true`。

### 跨平台 UDP 套接字绑定与发现策略
- **默认端口**：UDP `47681`（组播地址 `239.255.76.77` + 各接口子网定向广播双保险，兼容禁用组播的廉价交换机）。
- **跨平台收发模型**：
  - **接收端**：绑定 `0.0.0.0:47681`（设置 `SO_REUSEADDR`），在每个活跃物理 IPv4 接口上分别执行 `join_multicast_v4(239.255.76.77, iface_ip)`；收到 UDP 包后，通过将来源 IP 与本机各活跃物理接口 `(ip, netmask)` 做子网掩码匹配来准确判定该邻居所属的物理网卡/网段（兼容 Windows 与 Linux/Android，避免 Linux 绑定单播 IP 丢广播的问题）。
  - **发送端**：为每个活跃物理 IPv4 接口独立创建发送套接字（绑定 `<iface_ip>:0` 并设置 `IP_MULTICAST_IF = iface_ip`），确保心跳与 Gossip 精准发出至每一个物理网段。
  - **Android 必备权限**：安卓端必须申请 `CHANGE_WIFI_MULTICAST_STATE` 并在前台服务运行时持有 `WifiManager.MulticastLock`，防止 Wi-Fi 芯片在硬件层丢弃组播发现包。
- **UDP 数据报封装与抗重放**：
  - 所有 UDP 发现包均以 4 字节魔数 + 1 字节包类型开头：`[b'L', b'M', b'0', b'1', packet_type]`（`0x01 = DiscoveryBeacon`，`0x02 = BridgeGossip`），后接 `postcard` 载荷；单个 UDP 数据报总长度严格限制 **`<= 1200 字节`**（避免以太网 MTU 1500 分片丢包）。
  - **局域网时钟漂移容错**：离线办公电脑常存在数分钟时钟偏差，防重放不依赖严格的系统时间窗口，而是采用每个发送节点进程内随机 `boot_id: u64` + 单调递增 `seq: u64`（接收方按 `(device_id, boot_id)` 拒绝 `seq <= last_seq` 的旧包；切换 `boot_id` 时允许重置）。
- **广播周期**：常态每 5 秒一次；上线/唤醒/切网时以 `0s, 1s, 3s` 退避突发发送；节点离线判定阈值 `20 秒` 无心跳。
- **静态种子与手动 IP 兜底（应对禁广播/L3 跨 VLAN 内网）**：
  - 借鉴 LocalSend 等成熟局域网工具的实战经验，当企业交换机禁用了组播/广播、或跨 VLAN 仅开放三层单播路由且无双网卡节点在线时，支持在 `limes.toml` 配置 `static_peers = ["<ip>:<quic_port>"]` 或在 UI 中通过“输入 IP 手动添加同事”直接发起 QUIC mTLS 建连。
  - 一旦与某三层可达网段中的任意一个种子节点建连，双方可通过 `BridgeGossip` / 邻居交换获知该网段其余同事，实现无广播环境下的自发现补全。
  - 桌面端设置页内置**网络与防火墙一键自检**（检测 Windows 当前网络配置文件是否为“公用网络 Public”、检测本地端口绑定与最近心跳接收状态），帮助普通办公同事 1 分钟定位防火墙拦截问题。

```rust
pub enum PresenceStatus {
    Online = 0,       // 在线
    Busy = 1,         // 忙碌（可自动降级震动弹窗）
    Away = 2,         // 离开（支持无操作自动切换）
    DoNotDisturb = 3, // 勿扰 / 会议中（静默声音与震动弹窗）
}

pub struct DiscoveryBeacon {
    pub proto_version: u16,          // 当前版本: 1
    pub app_version: String,         // 客户端版本（<= 16 bytes，如 "0.1.0"，用于版本排查与后续内网签名升级提醒）
    pub network_hash: [u8; 32],      // BLAKE3("limes-net:" || network_id)；默认空串零配置互通，设置团队暗号即隔离
    pub boot_id: u64,                // 进程启动随机 ID（抗重放且容忍局域网时钟漂移）
    pub seq: u64,                    // 单调递增序号
    pub user_id: [u8; 32],
    pub device_id: [u8; 32],
    pub dev_pk: [u8; 32],            // Ed25519 设备公钥，接收方必校验 BLAKE3(dev_pk) == device_id
    pub display_name: String,        // <= 64 bytes
    pub department: String,          // <= 64 bytes
    pub device_name: String,         // <= 64 bytes
    pub device_type: DeviceType,     // Desktop | Android
    pub presence: PresenceStatus,    // 当前在线状态（在线/忙碌/离开/勿扰）
    pub status_text: String,         // 个性签名（<= 128 bytes）
    pub profile_version: u64,        // 资料版本号（变化时通过 QUIC 0x01 按需拉取头像与离线提示语）
    pub quic_port: u16,              // 默认 47682（冲突时自动顺延）
    pub is_bridge: bool,
    pub bridge_load: u8,             // 0..=100，当前中继负载评分（越低越空闲）
    pub capability_flags: u32,       // bit0: ALLOW_RELAY, bit1: FOLDER_STREAM, bit2: CLIPBOARD, bit3: NUDGE
    pub timestamp_ms: u64,
    pub signature: [u8; 64],         // dev_sk 对上述字段（域分离前缀 "limes-beacon-v1"）的 Ed25519 签名
}
```
> **首包验签闭环**：接收方收到 `DiscoveryBeacon` 后立即校验 `BLAKE3(dev_pk) == device_id` 并用 `dev_pk` 验证 `signature`，在建立 QUIC 连接前即拦截伪造心跳与路由投毒；建立 QUIC Stream `0x01` 后进一步交换完整 `DeviceCert` 校验 `user_id` 归属并持久化至 `devices` 表。

## 3. 跃点穿透协议（TTL=1 双宿主桥接）

### A. 邻居路由摘要（`BridgeGossip`）
仅当 `is_bridge == true` 且允许中继（`ALLOW_RELAY` 开启）时，桥接节点 B 每 10 秒向其每个活跃网卡发送**来自其他网卡**的在线邻居摘要（严格限制 `TTL = 1`，接收方绝不再二次转发，从根源杜绝广播风暴与路由环路）。若邻居数量超过单包 MTU 安全上限（1200 字节，约 6–8 个邻居/包），按 `chunk_index / chunk_total` 自动分包发送：

```rust
pub struct BridgeGossip {
    pub proto_version: u16,
    pub network_hash: [u8; 32],      // 仅接收与本机相同团队暗号哈希的 Gossip
    pub boot_id: u64,
    pub epoch: u64,                  // 单调递增 Gossip 轮次号（配合 chunk 聚合与防重放）
    pub chunk_index: u8,             // 当前分包索引（0-based）
    pub chunk_total: u8,             // 总分包数（>= 1）
    pub bridge_device_id: [u8; 32],
    pub bridge_dev_pk: [u8; 32],     // 必校验 BLAKE3(bridge_dev_pk) == bridge_device_id
    pub bridge_quic_port: u16,
    pub bridge_load: u8,
    pub ttl: u8,                     // 恒为 1
    pub timestamp_ms: u64,
    pub peers: Vec<RemotePeerSummary>,
    pub signature: [u8; 64],         // bridge_dev_sk 对上述字段（域分离前缀 "limes-gossip-v1"）签名
}

pub struct RemotePeerSummary {
    pub user_id: [u8; 32],
    pub device_id: [u8; 32],
    pub dev_pk: [u8; 32],
    pub display_name: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub presence: PresenceStatus,
    pub rtt_ms: u16,
}
```

### B. 选路策略（`RouteTable`）
节点 A 维护 `HashMap<DeviceID, PeerRoute>`：
1. **直连优先**：只要同网段直接收到过目标 C 的 `DiscoveryBeacon`，始终选用 `Route::Direct(SocketAddr)`。
2. **智能桥接**：仅通过 `BridgeGossip` 发现目标 C 时，从所有能到达 C 的桥接节点中，按 `bridge_load` 最低且 `rtt_ms` 最小选出最优中继 `Route::Relayed { bridge_id, bridge_addr }`；若当前桥接下线，自动无缝切换至备用桥接。

### C. QUIC mTLS 证书绑定与千兆局域网吞吐调优
- **mTLS 身份绑定（抗局域网 MITM）**：
  - 每个设备启动时基于自身的 `Ed25519` 设备密钥对 `(dev_sk, dev_pk)`，使用 `rcgen` 生成自签名 X.509 证书（供 `quinn` / `rustls` TLS 1.3 使用）。
  - 直连 QUIC 均启用 **双向 TLS（mTLS）**：双方使用自定义 `ServerCertVerifier` / `ClientCertVerifier` 跳过公网 CA 链校验，改为严格提取对方证书的 Ed25519 公钥（SPKI），校验其与目标 `dev_pk` 一致（或在首连时计算 `BLAKE3(cert_pk)` 作为对端已认证的 `DeviceID`）。从而在 1-RTT QUIC 握手阶段即完成密码学身份认证，杜绝局域网 MITM。
- **千兆 / 2.5GbE 局域网传输调优（避免 QUIC 默认广域网参数拖慢速度）**：
  - **OS UDP 套接字缓冲**：创建 QUIC 底层 `UdpSocket`（`socket2`）时主动申请 **8 MiB** 收发缓冲区（若系统上限较小则优雅降级记录告警），防止突发高速传输在内核层丢包。
  - **Quinn `TransportConfig` 参数**：将 `stream_receive_window` 设为 `16 MiB`、`receive_window` 与 `send_window` 设为 `64 MiB`，启用 PMTUD，并将拥塞控制工厂配置为 **BBR**（`quinn::congestion::BbrConfig`，放大初始窗口以避免慢启动拖慢百兆级中小文件），力争千兆有线直连跑满 100–115 MB/s。

### D. 零落盘流式中继与 E2EE 隔离
1. **独立逻辑流防队头阻塞（HoL）**：当 A 需经桥接节点 B 向 C 发起业务流（如 `0x01` 控制聊天流、每条 `0x02` 文件传输流、`0x04` 临时流或 `0x05` 配对流）时，A 在与 B 的 QUIC 连接上为每条逻辑流打开一条独立的 `0x03 (RelayStream)` 双向流，借助 QUIC 原生流多路复用，确保经中继传大文件绝不阻塞文字消息。
2. 首帧发送明文路由头 `RelayHeader { target_device_id: C, src_device_id: A }`（B 校验 `src_device_id` 必须等于当前 QUIC mTLS 连接认证的对端 `DeviceID`，防止冒名伪造源地址）。
3. B 检查当前并发中继流总数未超过 `max_relay_streams`（默认 64），查表连上 C 的 QUIC 端口（若未连接则建连），打开流并转发 `RelayHeader`，随后将两端流包装在共享令牌桶限流器 **`ThrottledStream`**（实现 `AsyncRead`/`AsyncWrite`）与空闲超时包装器（默认 `120s`）中，调用 `tokio::io::copy_bidirectional` 进行零落盘内存流式转发。
4. **带宽保护**：B 对所有中继流应用共享令牌桶限流器（默认上限 `40 MB/s`，在 `limes.toml` 中由 `max_relay_mb_per_sec` 配置），保障桥接同事自身办公不卡顿。
5. **端到端加密（E2EE）冻结握手规范**：
   - 在每条 `0x03` 中继流打通后，A 与 C 在流内立即执行 1-RTT 认证临时密钥交换：
     - A 发送 `E2eeHello { eph_pk_a: [u8; 32], dev_pk_a: [u8; 32], device_cert_a, sig_a }`，C 回复 `E2eeHelloAck { eph_pk_c: [u8; 32], dev_pk_c: [u8; 32], device_cert_c, sig_c }`；
     - 其中 `sig_a` 为 `dev_sk_a` 对 `("limes-e2ee-v1" || eph_pk_a || device_id_a || device_id_c)` 的签名，`sig_c` 为 `dev_sk_c` 对 `("limes-e2ee-v1" || eph_pk_a || eph_pk_c || device_id_a || device_id_c)` 的签名（绑定双方临时公钥与设备身份，防止 B 篡改/降级/反射攻击）。
     - 双方计算 `shared = X25519(eph_sk, peer_eph_pk)`（提供前向保密 PFS），通过 `HKDF-SHA256`（salt = `eph_pk_a || eph_pk_c`）派生两个严格分离的方向密钥：`key_a2c`（info = `"limes-a2c"`）与 `key_c2a`（info = `"limes-c2a"`）。
   - 后续所有业务数据按长度前缀帧加密传输：`[u32 LE ciphertext_len (<= 2 MiB)][ChaCha20-Poly1305 ciphertext + 16B tag]`，Nonce 为 12 字节 `[0u8; 4] || u64_le(frame_seq)` 单调递增永不复用（溢出前强制重建流）。
   - 桥接节点 B 仅搬运密文流，**无法解密消息或文件，无法篡改握手，也不写入任何磁盘文件**。

## 4. QUIC 业务流定义

所有直连或 E2EE 中继隧道内，复用以下 5 类 Stream（首字节标识）：

| Stream Tag | 名称 | 用途与关键帧 |
| :--- | :--- | :--- |
| `0x01` | Control & Chat | 握手 `DeviceCert` 交换（同步校验 `network_hash` 隔离与本地 `is_blocked` 屏蔽过滤）、`ProfileSync`（头像哈希/个性签名/自定义离线提示语）、`ChatMessage`（含 `is_auto_reply` 防循环标记）、`GroupAnnouncement`（群公告置顶更新）、送达 `DeliveryAck`、单聊/群聊已读回执 `ReadReceipt`、撤回、**震动强提醒 `NudgeFrame`/`NudgeAck`**（含 `<= 200` 字符自定义呼唤文案，双方强制 15s 频控冷却）、同账号增量同步（`SyncRequest`/`SyncBatch`）、群聊离线补偿 |
| `0x02` | File Transfer | `FileOffer`（含 `file_id`, `size`, `blake3_file_hash`, `chunk_size=1MB`, `rel_path`）→ 接收方强制校验目标盘剩余空间（`< size + 512 MiB` 直接回 `FileReject(DiskFull)`）并按阈值回复 `FileAccept { chunk_bitmap }` 或 `FileReject { reason }` → 连续分片流（每片带 `chunk_index` + `blake3_chunk`）→ `FileComplete`；全部分片到齐后对 `.part` 做一次异步全文件 BLAKE3 复核再原子重命名 |
| `0x03` | Relay Tunnel | 仅用于桥接节点 B 的跃点转发，内层承载完整的 E2EE 加密逻辑流（内部首字节同样为 `0x01`/`0x02`/`0x04`/`0x05`） |
| `0x04` | Ephemeral | 跨端剪贴板同步（**安全硬约束：仅允许验签同 `UserID` 的自有设备收发，拒绝其他同事账号**）、正在输入状态、在线状态探测（不落库） |
| `0x05` | Pairing | 一次性扫码配对专用流（基于 `pairing_secret` 加密，配对完毕立即关闭并作废密钥，与正常 `0x01` 业务流隔离） |

### 离线投递与去中心化群聊一致性（轻量最终一致）
- **单聊离线补偿（Outbox）**：发给离线同事（无任何在线设备）的消息持久化至 `delivery_outbox` 表；一旦通过 `DiscoveryBeacon` 或 `BridgeGossip` 检测到目标同事任意设备重新上线，立即自动投递并清理 Outbox；若对方拥有多台在线设备，优先向全部在线设备投递，未在线设备后续通过其同账号增量同步补齐。
- **群聊版本与同步**：群组由创建者生成 `group_id = ULID`，在本地 `groups` 表持久化维护成员 `UserID` 列表、群主 `owner_uid` 与递增的 `member_version`（成员变更由群主签名广播）。
- **抗时钟漂移的增量拉取**：离线成员重新上线或同账号同步时，向在线群友 / 同账号在线设备发送 `GroupSyncRequest { group_id, since_ts }` 或 `SelfSyncRequest { since_ts }`，其中 `since_ts` 主动向前**回溯 10 分钟安全重叠窗口**（`last_msg_ts.saturating_sub(600_000)`），拉取后按 `msg_id`（ULID 主键）幂等去重入库，彻底避免办公室电脑系统时间不一致导致的漏消息问题。
- **去中心化自定义离线提示与自动回复**：
  - **离开/忙碌实时自动回复**：当本机状态为 `Away` / `Busy` / `DoNotDisturb` 且用户开启自动回复时，收到普通单聊消息自动回复预设文案并置位 `is_auto_reply = true`；系统强制执行双保险防循环——对同一同事冷却 `600 秒` 内最多自动回复 1 次，且收到 `is_auto_reply == true` 的消息**绝不**再次触发自动回复。
  - **彻底关机离线提示语（预同步缓存）**：用户预设的 `offline_notice`（如“出差至周五，急事电联”）随 `ProfileSync` 在自己在线时自动同步并持久化至同事本地的 `peers.offline_notice`；当用户关机离线后，同事向其发消息时本地即刻展示该离线提示横幅，同时消息进入 `delivery_outbox` 等待其下次开机自动送达。
