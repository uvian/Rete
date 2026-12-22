import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { AlertCircle, ArrowUpCircle, CheckCircle2, X } from "lucide-react";
import { AppLockScreen } from "./components/AppLockScreen";
import { AvatarCropModal } from "./components/AvatarCropModal";
import { ChatPane } from "./components/ChatPane";
import type { CreateRaffleSubmitPayload } from "./components/CollabCards";
import { ContactDetailPane } from "./components/ContactDetailPane";
import { ContactsSidebar } from "./components/ContactsSidebar";
import { ConversationSidebar } from "./components/ConversationSidebar";
import { RemoveContactModal } from "./components/RemoveContactModal";
import {
  BroadcastModal,
  CreateGroupModal,
  ForwardModal,
  GroupManageModal,
  GroupReadStatusModal,
} from "./components/Modals";
import { NavRail } from "./components/NavRail";
import {
  OcrResultModal,
  type OcrTargetRequest,
} from "./components/OcrResultModal";
import type { SettingsCategory } from "./components/SettingsPane";
import type { WorkbenchSection } from "./components/ToolsPane";
import { BrandLogo } from "./components/ui/BrandLogo";
import type { TypingUserEntry } from "./components/ui/TypingDots";
import type { UnifiedSearchTab } from "./components/UnifiedSearchModal";
import { WindowControls } from "./components/WindowControls";

const SettingsPane = lazy(() =>
  import("./components/SettingsPane").then((m) => ({
    default: m.SettingsPane,
  })),
);
const ToolsPane = lazy(() =>
  import("./components/ToolsPane").then((m) => ({ default: m.ToolsPane })),
);
const TransferCenterPane = lazy(() =>
  import("./components/TransferCenterPane").then((m) => ({
    default: m.TransferCenterPane,
  })),
);
const UnifiedSearchModal = lazy(() =>
  import("./components/UnifiedSearchModal").then((m) => ({
    default: m.UnifiedSearchModal,
  })),
);
import {
  applyAppearanceToDocument,
  DEFAULT_ACCENT_COLOR,
  loadCachedAppearance,
  resolveIsDark,
} from "./lib/appearance";
import { primeAvatarCache } from "./lib/avatarCache";
import { peerLabel } from "./lib/format";
import { isTauriRuntime, limesApi } from "./lib/ipc";
import type {
  AppSettingsDto,
  ClipboardEntryDto,
  ClipboardMonitorStatusDto,
  ClockProbeResponseDto,
  CustomStickerDto,
  DraftDto,
  GroupReadStatusDto,
  LiveTransferProgress,
  MessageDto,
  NavTab,
  PeerDto,
  PollMode,
  QuickPhraseDto,
  ThemeMode,
  TransferCleanupScope,
  UiCoreEvent,
  UiPresence,
  UpdateAppSettingsPatch,
  UpdateStatusDto,
  WorkbenchSnapshotDto,
} from "./types/limes";

const THEME_STORAGE_KEY = "limes.desktop.theme";
const SEND_MODE_STORAGE_KEY = "limes.desktop.send_mode";
const SIDEBAR_WIDTH_STORAGE_KEY = "limes.desktop.sidebar_width";
const DEFAULT_SIDEBAR_WIDTH = 280;
const MIN_SIDEBAR_WIDTH = 220;
const MAX_SIDEBAR_WIDTH = 420;
const NAV_RAIL_WIDTH = 64;
const MIN_DETAIL_WIDTH = 360;
const TYPING_EXPIRY_MS = 5500;
const EMPTY_TYPING_USERS: TypingUserEntry[] = [];
const CLOCK_MANUAL_REF_KEY = "limes.desktop.clock_manual_ref";
const CLOCK_TRUSTED_DEVICES_KEY = "limes.desktop.clock_trusted_devices";
const CLOCK_DRIFT_BADGE_THRESHOLD_MS = 30_000;
const CLOCK_INITIAL_DELAY_MS = 15_000;
const CLOCK_POLL_INTERVAL_MS = 15 * 60_000;
const SNAPSHOT_REFRESH_DEBOUNCE_MS = 80;
const COMPACT_MEDIA_QUERY = "(max-width: 759px)";

function getInitialClockManualRef(): boolean {
  try {
    return localStorage.getItem(CLOCK_MANUAL_REF_KEY) === "true";
  } catch {
    return false;
  }
}

function getInitialClockTrustedDevices(): string[] {
  try {
    const raw = localStorage.getItem(CLOCK_TRUSTED_DEVICES_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      return parsed.filter((v): v is string => typeof v === "string");
    }
  } catch {
    // Ignore storage restriction or malformed entry
  }
  return [];
}

function buildPreviewClockReport(
  manualRef: boolean,
  trustedIds: string[],
): ClockProbeResponseDto {
  const now = Date.now();
  const trustedSet = new Set(trustedIds);
  const localStratum = manualRef ? 1 : 4;
  const peers: ClockProbeResponseDto["peers"] = [
    {
      user_id: "0000000000000000000000000000000000000000000000000000000000000001",
      device_id: "preview-own-phone",
      display_name: "林工",
      device_name: "Pixel-Android",
      device_type: "android",
      is_own_device: true,
      is_trusted: true,
      supported: true,
      stratum: 2,
      source_kind: "MobileNetwork",
      offset_ms: 42_300,
      rtt_ms: 4,
      sample_count: 3,
      rejected_sample_count: 0,
      eligible_as_reference: localStratum > 2,
    },
    {
      user_id: "0000000000000000000000000000000000000000000000000000000000000002",
      device_id: "preview-peer-pc",
      display_name: "张建国",
      device_name: "CAD-WIN11-04",
      device_type: "desktop",
      is_own_device: false,
      is_trusted: trustedSet.has("preview-peer-pc"),
      supported: true,
      stratum: 2,
      source_kind: "ExternalNtp",
      offset_ms: 41_800,
      rtt_ms: 2,
      sample_count: 3,
      rejected_sample_count: 0,
      eligible_as_reference: trustedSet.has("preview-peer-pc") && localStratum > 2,
    },
    {
      user_id: "0000000000000000000000000000000000000000000000000000000000000003",
      device_id: "preview-legacy-pc",
      display_name: "陈思雨",
      device_name: "SITE-LAPTOP",
      device_type: "desktop",
      is_own_device: false,
      is_trusted: trustedSet.has("preview-legacy-pc"),
      supported: false,
      stratum: null,
      source_kind: null,
      offset_ms: null,
      rtt_ms: null,
      sample_count: 0,
      rejected_sample_count: 0,
      eligible_as_reference: false,
    },
  ];
  return {
    checked_at_ms: now,
    local_authority: {
      stratum: localStratum,
      source_kind: manualRef ? "ManualReference" : "LocalCmos",
      manual_reference: manualRef,
      os_source_kind: "LocalCmos",
      is_domain_joined: false,
      last_calibrated_at_ms: null,
    },
    consensus: manualRef
      ? {
          status: "no_higher_trusted_source",
          recommended_offset_ms: null,
          measured_offset_ms: null,
          reference_stratum: null,
          reference_device_ids: [],
          source_count: 0,
          spread_ms: null,
          requires_extra_confirm: false,
          in_cooldown: false,
        }
      : {
          status: "drift_detected",
          recommended_offset_ms: 42_300,
          measured_offset_ms: 42_300,
          reference_stratum: 2,
          reference_device_ids: ["preview-own-phone"],
          source_count: 1,
          spread_ms: 0,
          requires_extra_confirm: false,
          in_cooldown: false,
        },
    peers,
    os_status: {
      os_source_kind: "LocalCmos",
      is_domain_joined: false,
      source_label: "本地 CMOS 时钟",
      raw_summary: "Windows 时间服务未运行，按本地 CMOS 时钟处理",
      checked_at_ms: now,
    },
  };
}

interface ToastNotice {
  id: number;
  message: string;
  tone: "info" | "error";
  transferId?: string;
  action?: {
    label: string;
    onClick: () => void;
  };
}

function getInitialSendMode(): "enter" | "ctrl_enter" {
  try {
    const saved = localStorage.getItem(SEND_MODE_STORAGE_KEY);
    if (saved === "enter" || saved === "ctrl_enter") return saved;
  } catch {
    // Ignore storage restriction
  }
  return "enter";
}

function useCompactLayout(): boolean {
  const [compact, setCompact] = useState<boolean>(() =>
    typeof window !== "undefined"
      ? window.matchMedia(COMPACT_MEDIA_QUERY).matches
      : false,
  );

  useEffect(() => {
    const mq = window.matchMedia(COMPACT_MEDIA_QUERY);
    const onChange = (e: MediaQueryListEvent) => setCompact(e.matches);
    setCompact(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  return compact;
}

function getInitialSidebarWidth(): number {
  try {
    const raw = localStorage.getItem(SIDEBAR_WIDTH_STORAGE_KEY);
    const parsed = Number(raw);
    if (
      Number.isFinite(parsed) &&
      parsed >= MIN_SIDEBAR_WIDTH &&
      parsed <= MAX_SIDEBAR_WIDTH
    ) {
      return Math.round(parsed);
    }
  } catch {
    // Ignore storage restriction
  }
  return DEFAULT_SIDEBAR_WIDTH;
}

function useWindowWidth(): number {
  const [width, setWidth] = useState<number>(() =>
    typeof window !== "undefined" ? window.innerWidth : 1200,
  );
  useEffect(() => {
    const onResize = () => setWidth(window.innerWidth);
    onResize();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return width;
}

function clampSidebarWidth(raw: number, viewportWidth: number): number {
  const maxForViewport = Math.max(
    MIN_SIDEBAR_WIDTH,
    viewportWidth - NAV_RAIL_WIDTH - MIN_DETAIL_WIDTH,
  );
  return Math.round(
    Math.min(Math.max(raw, MIN_SIDEBAR_WIDTH), MAX_SIDEBAR_WIDTH, maxForViewport),
  );
}

function SidebarResizeHandle({
  width,
  onResize,
  onCommit,
  onReset,
}: {
  width: number;
  onResize: (nextWidth: number) => void;
  onCommit: (finalWidth: number) => void;
  onReset: () => void;
}) {
  const [dragging, setDragging] = useState(false);
  const cleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      cleanupRef.current?.();
      cleanupRef.current = null;
    };
  }, []);

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="调整列表栏宽度"
      aria-valuemin={MIN_SIDEBAR_WIDTH}
      aria-valuemax={MAX_SIDEBAR_WIDTH}
      aria-valuenow={width}
      title="拖拽调整宽度，双击恢复默认 280px"
      onDoubleClick={(e) => {
        e.preventDefault();
        onReset();
      }}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const target = e.currentTarget;
        const pointerId = e.pointerId;
        const startX = e.clientX;
        const startWidth = width;
        let latest = startWidth;
        const prevUserSelect = document.body.style.userSelect;
        const prevCursor = document.body.style.cursor;
        document.body.style.userSelect = "none";
        document.body.style.cursor = "col-resize";
        setDragging(true);
        try {
          target.setPointerCapture(pointerId);
        } catch {
          // Ignore environments that do not support pointer capture
        }

        const finish = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          window.removeEventListener("pointercancel", onUp);
          document.body.style.userSelect = prevUserSelect;
          document.body.style.cursor = prevCursor;
          setDragging(false);
          cleanupRef.current = null;
          try {
            if (target.hasPointerCapture(pointerId)) {
              target.releasePointerCapture(pointerId);
            }
          } catch {
            // Ignore
          }
          onCommit(latest);
        };

        const onMove = (ev: PointerEvent) => {
          latest = clampSidebarWidth(
            startWidth + (ev.clientX - startX),
            window.innerWidth,
          );
          onResize(latest);
        };

        const onUp = () => finish();

        cleanupRef.current = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          window.removeEventListener("pointercancel", onUp);
          document.body.style.userSelect = prevUserSelect;
          document.body.style.cursor = prevCursor;
        };

        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
        window.addEventListener("pointercancel", onUp);
      }}
      className="group/resize relative z-30 w-0 shrink-0 select-none"
    >
      <div className="absolute inset-y-0 -left-[4px] w-[8px] cursor-col-resize touch-none" />
      <span
        aria-hidden="true"
        className={`pointer-events-none absolute inset-y-0 -left-[1px] w-[2px] transition-colors duration-100 ${
          dragging
            ? "bg-[var(--lm-brand)]/70"
            : "bg-transparent group-hover/resize:bg-[var(--lm-brand)]/45"
        }`}
      />
    </div>
  );
}

function getInitialTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark" || saved === "system") {
      return saved;
    }
  } catch {
    // Ignore storage restriction
  }
  return "light";
}

/**
 * Local UI preview dataset used ONLY when opening Vite directly in a web browser
 * without the Tauri Rust backend. Never used inside the Tauri desktop app.
 */
function buildBrowserPreviewData(): {
  snapshot: WorkbenchSnapshotDto;
  messages: Record<string, MessageDto[]>;
} {
  const now = Date.now();
  const selfUid = "0000000000000000000000000000000000000000000000000000000000000001";
  const peer1Uid = "0000000000000000000000000000000000000000000000000000000000000002";
  const peer2Uid = "0000000000000000000000000000000000000000000000000000000000000003";

  const snapshot: WorkbenchSnapshotDto = {
    self_profile: {
      user_id: selfUid,
      device_id: "000000000000000000000000000000000000000000000000000000000000000a",
      device_name: "WORKSTATION-01",
      display_name: "林工",
      department: "总工办",
      avatar_hash: null,
      status_text: "办公室在线",
      offline_notice: "",
      presence: "online",
      has_master_user_key: true,
      data_dir: "D:\\LimesData",
    },
    conversations: [
      {
        conv_id: "self",
        conv_type: "self_chat",
        title: "文件传输助手",
        peer_user_id: null,
        group_id: null,
        is_pinned: true,
        is_muted: false,
        unread_count: 0,
        last_msg_id: null,
        last_msg_preview: "跨设备互传文件、图片与备忘",
        last_msg_at: now - 3600_000,
        draft_content: null,
      },
      {
        conv_id: `dm:${peer1Uid}`,
        conv_type: "dm",
        title: "张建国",
        peer_user_id: peer1Uid,
        group_id: null,
        is_pinned: false,
        is_muted: false,
        unread_count: 0,
        last_msg_id: "preview-m3",
        last_msg_preview: "收到，我这边核对完地下室配筋图马上发你。",
        last_msg_at: now - 120_000,
        draft_content: null,
      },
      {
        conv_id: "grp:preview-group-1",
        conv_type: "group",
        title: "施工图会审协同组",
        peer_user_id: null,
        group_id: "preview-group-1",
        is_pinned: false,
        is_muted: false,
        unread_count: 2,
        last_msg_id: "preview-g2",
        last_msg_preview: "[文件] A3地块结构终版图纸.dwg",
        last_msg_at: now - 600_000,
        draft_content: null,
      },
    ],
    peers: [
      {
        user_id: peer1Uid,
        display_name: "张建国",
        remark: "",
        department: "结构设计一组",
        avatar_hash: null,
        status_text: "审查施工图中",
        offline_notice: "",
        is_blocked: false,
        is_self: false,
        is_online: true,
        presence: "online",
        connection_kind: "direct",
        primary_address: "192.168.10.24:47682",
        bridge_summary: null,
        online_devices: [
          {
            device_id: "dev-p1",
            device_name: "CAD-WIN11-04",
            device_type: "desktop",
            presence: "online",
            connection_kind: "direct",
            address: "192.168.10.24:47682",
            bridge_id: null,
            bridge_addr: null,
            bridge_load: null,
            rtt_ms: null,
          },
        ],
        updated_at: now,
      },
      {
        user_id: peer2Uid,
        display_name: "陈思雨",
        remark: "",
        department: "机电暖通组",
        avatar_hash: null,
        status_text: "现场踏勘",
        offline_notice: "下午在工地现场，急事请直接发图纸留言",
        is_blocked: false,
        is_self: false,
        is_online: true,
        presence: "away",
        connection_kind: "relayed",
        primary_address: "192.168.20.8:47682",
        bridge_summary: "192.168.10.2:47682 · 2ms · 负载 4%",
        online_devices: [
          {
            device_id: "dev-p2",
            device_name: "Pixel-Android",
            device_type: "android",
            presence: "away",
            connection_kind: "relayed",
            address: "192.168.10.2:47682",
            bridge_id: "bridge-1",
            bridge_addr: "192.168.10.2:47682",
            bridge_load: 4,
            rtt_ms: 2,
          },
        ],
        updated_at: now,
      },
    ],
    groups: [
      {
        group_id: "preview-group-1",
        conv_id: "grp:preview-group-1",
        name: "施工图会审协同组",
        owner_uid: selfUid,
        member_version: 2,
        announcement: "请各专业于今日 17:30 前将终版 DWG 图纸与核对清单发至本群，大文件请直接拖拽发送。",
        announcement_at: now - 3600_000,
        members: [
          { user_id: selfUid, display_name: "林工", role: "owner", joined_at: now - 86400_000 },
          { user_id: peer1Uid, display_name: "张建国", role: "member", joined_at: now - 86400_000 },
          { user_id: peer2Uid, display_name: "陈思雨", role: "member", joined_at: now - 86400_000 },
        ],
        updated_at: now - 600_000,
      },
    ],
    drafts: [],
    transfers: [
      {
        transfer_id: "preview-tr-1",
        msg_id: "preview-m2",
        conv_id: `dm:${peer1Uid}`,
        direction: "recv",
        peer_did: "dev-p1",
        peer_name: "张建国",
        file_name: "B2地下室配筋校审意见_20261218.pdf",
        rel_path: "",
        total_size: 28_450_120,
        chunk_size: 1_048_576,
        blake3_hash: null,
        local_path: "D:\\LimesData\\RecvFiles\\2026-12\\张建国\\B2地下室配筋校审意见_20261218.pdf",
        local_exists: true,
        transferred: 28_450_120,
        state: "done",
        connection_kind: "direct",
        is_image: false,
        has_remote_copy: true,
        updated_at: now - 180_000,
      },
      {
        transfer_id: "preview-tr-2",
        msg_id: "preview-g2",
        conv_id: "grp:preview-group-1",
        direction: "send",
        peer_did: "dev-p2",
        peer_name: "陈思雨",
        file_name: "A3地块结构终版图纸.dwg",
        rel_path: "施工图会审\\结构专业",
        total_size: 46_200_000,
        chunk_size: 1_048_576,
        blake3_hash: null,
        local_path: "D:\\Projects\\施工图会审\\结构专业\\A3地块结构终版图纸.dwg",
        local_exists: true,
        transferred: 12_400_000,
        state: "canceled",
        connection_kind: "relayed",
        is_image: false,
        has_remote_copy: false,
        updated_at: now - 540_000,
      },
    ],
    network_status: {
      online_peer_count: 2,
      online_device_count: 2,
      is_bridge: true,
      relay_enabled: true,
      relay_bytes_per_sec: 0,
      relay_active_streams: 0,
      relay_max_streams: 64,
      relay_total_bytes: 0,
      relay_bridge_load: 0,
      quic_addr: "0.0.0.0:47682",
      discovery_addr: "0.0.0.0:47681",
      nics: [
        {
          name: "以太网 (内网千兆)",
          ip: "192.168.10.12",
          netmask: "255.255.255.0",
          subnet: "192.168.10.0/24",
          prefix_len: 24,
        },
        {
          name: "WLAN (办公无线)",
          ip: "192.168.20.15",
          netmask: "255.255.255.0",
          subnet: "192.168.20.0/24",
          prefix_len: 24,
        },
      ],
    },
    app_lock: { enabled: false, locked: false },
  };

  const messages: Record<string, MessageDto[]> = {
    [`dm:${peer1Uid}`]: [
      {
        msg_id: "preview-m0",
        conv_id: `dm:${peer1Uid}`,
        sender_uid: peer1Uid,
        sender_did: "dev-p1",
        sender_name: "张建国",
        msg_type: "text",
        content:
          "昨天的归档编号先发你备查：https://intranet.design-institute.local/projects/2026/b2-basement/rebar-review/ref_9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "read",
        created_at: now - 86_400_000,
        read_count: 1,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-m1",
        conv_id: `dm:${peer1Uid}`,
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "text",
        content: "张工，今天下午会审的地下室配筋校审意见整理好了吗？方便的话直接发一下。",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "read",
        created_at: now - 300_000,
        read_count: 1,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-m1b",
        conv_id: `dm:${peer1Uid}`,
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "text",
        content: "顺便把图纸核对清单也带一下，我一起归档。",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "read",
        created_at: now - 260_000,
        read_count: 1,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-m2",
        conv_id: `dm:${peer1Uid}`,
        sender_uid: peer1Uid,
        sender_did: "dev-p1",
        sender_name: "张建国",
        msg_type: "file",
        content: "B2地下室配筋校审意见_20261218.pdf",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 180_000,
        read_count: 1,
        transfers: snapshot.transfers,
        reactions: [
          {
            emoji: "👍",
            count: 2,
            reacted_by_me: true,
            reactor_names: ["我", "张建国"],
            reactor_uids: [selfUid, peer1Uid],
          },
          {
            emoji: "🙏",
            count: 1,
            reacted_by_me: false,
            reactor_names: ["张建国"],
            reactor_uids: [peer1Uid],
          },
        ],
      },
      {
        msg_id: "preview-m3",
        conv_id: `dm:${peer1Uid}`,
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "text",
        content: "收到👍，我这边核对完地下室配筋图马上发你🙏🎉",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: "preview-m2",
        reply_preview: {
          msg_id: "preview-m2",
          sender_uid: peer1Uid,
          sender_name: "张建国",
          msg_type: "file",
          summary: "[文件] B2地下室配筋校审意见_20261218.pdf",
          image_path: null,
          file_name: "B2地下室配筋校审意见_20261218.pdf",
          is_recalled: false,
          is_deleted: false,
        },
        status: "delivered",
        created_at: now - 120_000,
        read_count: 0,
        transfers: [],
        reactions: [],
      },
    ],
    "grp:preview-group-1": [
      {
        msg_id: "preview-g1",
        conv_id: "grp:preview-group-1",
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "system",
        content: "[群公告] 请各专业于今日 17:30 前将终版 DWG 图纸与核对清单发至本群，大文件请直接拖拽发送。",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 3600_000,
        read_count: 2,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-g2",
        conv_id: "grp:preview-group-1",
        sender_uid: peer1Uid,
        sender_did: "dev-p1",
        sender_name: "张建国",
        msg_type: "text",
        content: "结构专业图纸已整理完毕，下午三点前通过内网直传发给大家。",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 600_000,
        read_count: 1,
        transfers: [],
        reactions: [
          {
            emoji: "🎉",
            count: 1,
            reacted_by_me: false,
            reactor_names: ["张建国"],
            reactor_uids: [peer1Uid],
          },
        ],
      },
      {
        msg_id: "preview-g3-ack",
        conv_id: "grp:preview-group-1",
        sender_uid: peer1Uid,
        sender_did: "dev-p1",
        sender_name: "张建国",
        msg_type: "text",
        content: "今天 16:30 在三楼会议室召开地下室配筋校审会，请各专业携带最新版图纸准时参加。",
        extra_json: null,
        sticker: null,
        ack_card: {
          title: "施工图会审通知",
          my_acked: false,
          confirmed_count: 1,
          total_target_count: 2,
          confirmed_members: [
            { user_id: peer2Uid, display_name: "陈思雨", acked_at: now - 300_000 },
          ],
          unconfirmed_members: [
            { user_id: selfUid, display_name: "我", acked_at: null },
          ],
        },
        poll_card: null,
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 420_000,
        read_count: 1,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-g4-poll",
        conv_id: "grp:preview-group-1",
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "text",
        content: "本周五图纸会审时间投票",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: {
          mode: "single",
          title: "本周五图纸会审时间投票",
          description: "请在今天下班前选择方便的时段",
          closed: false,
          can_close: true,
          total_participants: 2,
          options: [
            {
              id: "opt_1",
              label: "周五上午 10:00",
              vote_count: 1,
              voted_by_me: true,
              voter_names: ["我"],
            },
            {
              id: "opt_2",
              label: "周五下午 14:30",
              vote_count: 1,
              voted_by_me: false,
              voter_names: ["张建国"],
            },
            {
              id: "opt_3",
              label: "周五下午 16:00",
              vote_count: 0,
              voted_by_me: false,
              voter_names: [],
            },
          ],
          my_vote_option_ids: ["opt_1"],
          jielong_entries: [],
          my_jielong_text: "",
        },
        raffle_card: null,
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 240_000,
        read_count: 1,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-g5-raffle-signup",
        conv_id: "grp:preview-group-1",
        sender_uid: selfUid,
        sender_did: "dev-self",
        sender_name: "林工",
        msg_type: "text",
        content: "本周值班人员报名抽签",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: {
          mode: "signup",
          title: "本周值班人员报名抽签",
          description: "满 3 人自动开奖，或由发起人手动开奖",
          finalized: false,
          finalized_at: 0,
          is_host: true,
          can_finalize: true,
          sub_mode: "draw",
          draw_count: 1,
          group_count: 0,
          max_participants: 3,
          joined_by_me: false,
          participants: [
            {
              user_id: peer1Uid,
              display_name: "张建国",
              nonce_short: "a83c19f04b21",
              joined_at: now - 120_000,
              is_mine: false,
            },
            {
              user_id: peer2Uid,
              display_name: "陈思雨",
              nonce_short: "7e520d913c8a",
              joined_at: now - 90_000,
              is_mine: false,
            },
          ],
          winners: [],
          ordered_names: [],
          teams: [],
          combined_seed_short: null,
          signup_verified: false,
          reveal_mode: null,
          pool_total: 0,
          remaining_count: 0,
          drawn_by_me: false,
          my_lot_text: null,
          my_slot_index: null,
          seed_commit_short: null,
          revealed_seed_short: null,
          blind_box_verified: false,
          can_reveal_early: false,
          draws: [],
          unclaimed_lots: [],
        },
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 150_000,
        read_count: 2,
        transfers: [],
        reactions: [],
      },
      {
        msg_id: "preview-g6-raffle-blindbox",
        conv_id: "grp:preview-group-1",
        sender_uid: peer1Uid,
        sender_did: "dev-p1",
        sender_name: "张建国",
        msg_type: "text",
        content: "项目巡检区域盲盒签筒",
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: {
          mode: "blind_box",
          title: "项目巡检区域盲盒签筒",
          description: "每人抽一签不放回，抽完自动公开核验凭证",
          finalized: false,
          finalized_at: 0,
          is_host: false,
          can_finalize: false,
          sub_mode: null,
          draw_count: 0,
          group_count: 0,
          max_participants: null,
          joined_by_me: false,
          participants: [],
          winners: [],
          ordered_names: [],
          teams: [],
          combined_seed_short: null,
          signup_verified: false,
          reveal_mode: "immediate",
          pool_total: 3,
          remaining_count: 2,
          drawn_by_me: false,
          my_lot_text: null,
          my_slot_index: null,
          seed_commit_short: "4b9f2c11d8a0",
          revealed_seed_short: null,
          blind_box_verified: false,
          can_reveal_early: false,
          draws: [
            {
              drawer_uid: peer2Uid,
              display_name: "陈思雨",
              slot_index: 0,
              lot_text: "A 区地下室主楼",
              drawn_at: now - 60_000,
              is_mine: false,
            },
          ],
          unclaimed_lots: [],
        },
        reply_to_id: null,
        reply_preview: null,
        status: "delivered",
        created_at: now - 80_000,
        read_count: 2,
        transfers: [],
        reactions: [],
      },
    ],
  };

  return { snapshot, messages };
}

function buildDefaultSettings(dataDir = "D:\\LimesData"): AppSettingsDto {
  const cached = loadCachedAppearance();
  const validSize =
    cached.font_size === "compact" ||
    cached.font_size === "standard" ||
    cached.font_size === "comfortable" ||
    cached.font_size === "large"
      ? cached.font_size
      : "standard";

  return {
    data_dir: dataDir,
    effective_recv_dir: `${dataDir}\\RecvFiles`,
    custom_recv_dir: null,
    desktop_auto_accept_max_mb: 200,
    desktop_auto_accept_all: false,
    disk_free_reserve_mb: 512,
    theme_mode: "light",
    send_mode: "enter",
    auto_start: false,
    silent_start_to_tray: true,
    auto_away_minutes: 10,
    tz_offset_minutes: 480,
    desktop_notify: true,
    notify_style: "popup",
    notify_sound: true,
    hide_preview: false,
    allow_nudge: true,
    nudge_sound: true,
    nudge_shake: true,
    nudge_silence_when_busy: true,
    auto_reply_enabled: false,
    auto_reply_message: "",
    auto_reply_trigger_away: true,
    auto_reply_trigger_busy: true,
    auto_reply_trigger_dnd: true,
    auto_reply_cooldown_secs: 600,
    auto_lock_minutes: 15,
    lock_on_startup: true,
    send_read_receipts: true,
    network_id: "",
    relay_enabled: true,
    shortcut_quick_lock: "Ctrl+Alt+Shift+L",
    shortcut_show_main: "Ctrl+Alt+W",
    shortcut_screenshot: "Ctrl+Alt+A",
    shortcut_hide_screenshot: "Ctrl+Alt+Shift+A",
    accent_color: cached.accent_color || DEFAULT_ACCENT_COLOR,
    font_family: cached.font_family || "system",
    font_size: validSize,
    chat_wallpaper: "none",
    conv_wallpapers: {},
    wallpaper_opacity: 40,
    wallpaper_blur: 0,
    wallpaper_dark_dim: true,
    empty_state_quote: "",
  };
}

export function App() {
  const isCompact = useCompactLayout();
  const windowWidth = useWindowWidth();
  const [compactView, setCompactView] = useState<"list" | "detail">("list");
  const [sidebarWidth, setSidebarWidth] = useState<number>(
    getInitialSidebarWidth,
  );
  const effectiveSidebarWidth = clampSidebarWidth(sidebarWidth, windowWidth);
  const persistSidebarWidth = useCallback((nextWidth: number) => {
    const clamped = Math.round(
      Math.min(Math.max(nextWidth, MIN_SIDEBAR_WIDTH), MAX_SIDEBAR_WIDTH),
    );
    setSidebarWidth(clamped);
    try {
      localStorage.setItem(SIDEBAR_WIDTH_STORAGE_KEY, String(clamped));
    } catch {
      // Ignore storage restriction
    }
  }, []);
  const [themeMode, setThemeMode] = useState<ThemeMode>(getInitialTheme);
  const [isDark, setIsDark] = useState<boolean>(() =>
    resolveIsDark(getInitialTheme()),
  );
  const [sendMode, setSendMode] = useState<"enter" | "ctrl_enter">(
    getInitialSendMode,
  );
  const [appSettings, setAppSettings] = useState<AppSettingsDto>(() =>
    buildDefaultSettings(),
  );
  const appSettingsRef = useRef<AppSettingsDto>(appSettings);
  appSettingsRef.current = appSettings;
  const [promptedTransferIds, setPromptedTransferIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [dismissedTransferIds, setDismissedTransferIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [multiDeviceEventTick, setMultiDeviceEventTick] = useState(0);
  const [openAppLockOnSettings, setOpenAppLockOnSettings] = useState(false);
  const [jumpTargetMsgId, setJumpTargetMsgId] = useState<string | null>(null);
  const [historyWindowConvId, setHistoryWindowConvId] = useState<string | null>(
    null,
  );
  const [hasMoreOlderByConv, setHasMoreOlderByConv] = useState<
    Record<string, boolean>
  >({});
  const [loadingOlderByConv, setLoadingOlderByConv] = useState<
    Record<string, boolean>
  >({});
  const [activeTab, setActiveTab] = useState<NavTab>("messages");
  const [snapshot, setSnapshot] = useState<WorkbenchSnapshotDto | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [messagesByConv, setMessagesByConv] = useState<
    Record<string, MessageDto[]>
  >({});
  const messagesByConvRef = useRef(messagesByConv);
  messagesByConvRef.current = messagesByConv;
  const [draftsByConv, setDraftsByConv] = useState<Record<string, DraftDto>>(
    {},
  );
  const [liveProgress, setLiveProgress] = useState<
    Record<string, LiveTransferProgress>
  >({});
  const [offlineNoticesByUser, setOfflineNoticesByUser] = useState<
    Record<string, string>
  >({});
  const [typingByConv, setTypingByConv] = useState<
    Record<string, TypingUserEntry[]>
  >({});
  const typingTimersRef = useRef<Map<string, number>>(new Map());
  const peersByIdRef = useRef<Map<string, PeerDto>>(new Map());

  const clearTypingEntry = useCallback((convId: string | null, uid: string) => {
    if (convId !== null) {
      const key = `${convId}|${uid}`;
      const timer = typingTimersRef.current.get(key);
      if (timer !== undefined) {
        window.clearTimeout(timer);
        typingTimersRef.current.delete(key);
      }
      setTypingByConv((prev) => {
        const list = prev[convId];
        if (!list) return prev;
        const filtered = list.filter((entry) => entry.uid !== uid);
        if (filtered.length === list.length) return prev;
        if (filtered.length === 0) {
          const copy = { ...prev };
          delete copy[convId];
          return copy;
        }
        return { ...prev, [convId]: filtered };
      });
      return;
    }

    const suffix = `|${uid}`;
    for (const [key, timer] of typingTimersRef.current.entries()) {
      if (key.endsWith(suffix)) {
        window.clearTimeout(timer);
        typingTimersRef.current.delete(key);
      }
    }
    setTypingByConv((prev) => {
      let changed = false;
      const next: Record<string, TypingUserEntry[]> = {};
      for (const [cid, list] of Object.entries(prev)) {
        const filtered = list.filter((entry) => entry.uid !== uid);
        if (filtered.length !== list.length) changed = true;
        if (filtered.length > 0) next[cid] = filtered;
      }
      return changed ? next : prev;
    });
  }, []);

  const recordTypingEntry = useCallback(
    (convId: string, uid: string, name: string) => {
      const key = `${convId}|${uid}`;
      const prevTimer = typingTimersRef.current.get(key);
      if (prevTimer !== undefined) {
        window.clearTimeout(prevTimer);
      }
      const expiresAt = Date.now() + TYPING_EXPIRY_MS;
      setTypingByConv((prev) => {
        const list = prev[convId] ?? [];
        const rest = list.filter((entry) => entry.uid !== uid);
        return {
          ...prev,
          [convId]: [...rest, { uid, name, expiresAt }],
        };
      });
      const timer = window.setTimeout(() => {
        typingTimersRef.current.delete(key);
        setTypingByConv((prev) => {
          const list = prev[convId];
          if (!list) return prev;
          const filtered = list.filter((entry) => entry.uid !== uid);
          if (filtered.length === list.length) return prev;
          if (filtered.length === 0) {
            const copy = { ...prev };
            delete copy[convId];
            return copy;
          }
          return { ...prev, [convId]: filtered };
        });
      }, TYPING_EXPIRY_MS);
      typingTimersRef.current.set(key, timer);
    },
    [],
  );

  useEffect(() => {
    const timers = typingTimersRef.current;
    return () => {
      for (const timer of timers.values()) {
        window.clearTimeout(timer);
      }
      timers.clear();
    };
  }, []);

  const [selectedContactId, setSelectedContactId] = useState<string | null>(
    null,
  );
  const [removeContactTarget, setRemoveContactTarget] =
    useState<PeerDto | null>(null);
  const [manualIpMode, setManualIpMode] = useState(false);

  const [broadcastOpen, setBroadcastOpen] = useState(false);
  const [createGroupOpen, setCreateGroupOpen] = useState(false);
  const [groupManageState, setGroupManageState] = useState<{
    groupId: string;
    tab: "announcement" | "members";
  } | null>(null);
  const [forwardMsg, setForwardMsg] = useState<MessageDto | null>(null);
  const [searchModalState, setSearchModalState] = useState<{
    scope: "current" | "all";
    tab: UnifiedSearchTab;
  } | null>(null);
  const [avatarCropOpen, setAvatarCropOpen] = useState(false);
  const [customStickers, setCustomStickers] = useState<CustomStickerDto[]>([]);
  const [uploadingSticker, setUploadingSticker] = useState(false);
  const [workbenchSection, setWorkbenchSection] =
    useState<WorkbenchSection>("overview");
  const [shareRefreshSignal, setShareRefreshSignal] = useState(0);
  const [workbenchOcrTarget, setWorkbenchOcrTarget] =
    useState<OcrTargetRequest | null>(null);
  const [initialSettingsCategory, setInitialSettingsCategory] =
    useState<SettingsCategory | null>(null);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatusDto | null>(null);
  const [dismissedUpdateVersion, setDismissedUpdateVersion] = useState<
    string | null
  >(null);
  const [clipboardEntries, setClipboardEntries] = useState<ClipboardEntryDto[]>(
    [],
  );
  const [clipboardStatus, setClipboardStatus] =
    useState<ClipboardMonitorStatusDto>({
      paused: false,
      ignore_sensitive: true,
      total_count: 0,
    });
  const [quickPhrases, setQuickPhrases] = useState<QuickPhraseDto[]>([]);
  const [clockManualReference, setClockManualReference] = useState<boolean>(
    getInitialClockManualRef,
  );
  const [clockTrustedDeviceIds, setClockTrustedDeviceIds] = useState<string[]>(
    getInitialClockTrustedDevices,
  );
  const [clockReport, setClockReport] =
    useState<ClockProbeResponseDto | null>(null);
  const [clockProbing, setClockProbing] = useState(false);
  const [clockCalibrating, setClockCalibrating] = useState(false);
  const clockManualRefRef = useRef<boolean>(clockManualReference);
  clockManualRefRef.current = clockManualReference;
  const clockTrustedIdsRef = useRef<string[]>(clockTrustedDeviceIds);
  clockTrustedIdsRef.current = clockTrustedDeviceIds;
  const clockDriftOffsetMs = useMemo(() => {
    if (
      !clockReport ||
      clockReport.consensus.status !== "drift_detected" ||
      clockReport.consensus.recommended_offset_ms === null
    ) {
      return null;
    }
    return Math.abs(clockReport.consensus.recommended_offset_ms) >=
      CLOCK_DRIFT_BADGE_THRESHOLD_MS
      ? clockReport.consensus.recommended_offset_ms
      : null;
  }, [clockReport]);
  const [pendingInsertText, setPendingInsertText] = useState<{
    id: number;
    text: string;
  } | null>(null);
  const insertTextSeqRef = useRef(1);
  const [groupReadModal, setGroupReadModal] = useState<{
    loading: boolean;
    status: GroupReadStatusDto | null;
  } | null>(null);

  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(1);
  const toastTimersRef = useRef<Set<number>>(new Set());
  const discoveryTimerRef = useRef<number | null>(null);
  const activeConvIdRef = useRef<string | null>(null);
  activeConvIdRef.current = activeConvId;
  const historyWindowConvIdRef = useRef<string | null>(null);
  historyWindowConvIdRef.current = historyWindowConvId;
  const snapshotRef = useRef<WorkbenchSnapshotDto | null>(null);
  snapshotRef.current = snapshot;
  const hasSnapshotRef = useRef(false);
  if (snapshot) hasSnapshotRef.current = true;
  const selfUidRef = useRef<string>("");
  selfUidRef.current = snapshot?.self_profile.user_id ?? "";
  const themeModeRef = useRef<ThemeMode>(themeMode);
  themeModeRef.current = themeMode;
  const sendModeRef = useRef<"enter" | "ctrl_enter">(sendMode);
  sendModeRef.current = sendMode;
  const isCompactRef = useRef(isCompact);
  isCompactRef.current = isCompact;
  const activeTabRef = useRef<NavTab>(activeTab);
  activeTabRef.current = activeTab;
  const isLockedRef = useRef(false);
  isLockedRef.current = Boolean(
    snapshot?.app_lock.enabled && snapshot?.app_lock.locked,
  );
  const clipboardFilterRef = useRef<{
    query?: string;
    kind?: "all" | "text" | "image";
  }>({});
  const markedReadIdsRef = useRef<Map<string, Set<string>>>(new Map());
  const draftLocalEditAtRef = useRef<Map<string, number>>(new Map());
  const refreshSnapshotInFlightRef = useRef<Promise<void> | null>(null);
  const refreshSnapshotDirtyRef = useRef(false);
  const refreshSnapshotTimerRef = useRef<number | null>(null);
  const jumpReqSeqRef = useRef(0);
  const groupReadSeqRef = useRef(0);
  const inFlightActionsRef = useRef<Set<string>>(new Set());
  const progressBufferRef = useRef<Map<string, LiveTransferProgress>>(new Map());
  const progressFlushTimerRef = useRef<number | null>(null);
  const updateProgressBufferRef = useRef<{
    downloaded_bytes: number;
    total_bytes: number;
  } | null>(null);
  const updateProgressFlushTimerRef = useRef<number | null>(null);
  const pendingNavTakenRef = useRef(false);

  const runWithGuard = useCallback(
    async <T,>(key: string, task: () => Promise<T>): Promise<T | undefined> => {
      if (inFlightActionsRef.current.has(key)) return undefined;
      inFlightActionsRef.current.add(key);
      try {
        return await task();
      } finally {
        inFlightActionsRef.current.delete(key);
      }
    },
    [],
  );

  useEffect(() => {
    const toastTimers = toastTimersRef.current;
    return () => {
      for (const id of toastTimers) window.clearTimeout(id);
      toastTimers.clear();
      if (discoveryTimerRef.current !== null) {
        window.clearTimeout(discoveryTimerRef.current);
        discoveryTimerRef.current = null;
      }
      if (progressFlushTimerRef.current !== null) {
        window.clearTimeout(progressFlushTimerRef.current);
        progressFlushTimerRef.current = null;
      }
      if (updateProgressFlushTimerRef.current !== null) {
        window.clearTimeout(updateProgressFlushTimerRef.current);
        updateProgressFlushTimerRef.current = null;
      }
      if (refreshSnapshotTimerRef.current !== null) {
        window.clearTimeout(refreshSnapshotTimerRef.current);
        refreshSnapshotTimerRef.current = null;
      }
    };
  }, []);

  const notify = useCallback(
    (
      message: string,
      tone: "info" | "error" = "info",
      action?: { label: string; onClick: () => void },
      transferId?: string,
    ) => {
      const id = toastIdRef.current++;
      setToasts((prev) => [
        ...prev.slice(-2),
        { id, message, tone, transferId, action },
      ]);
      const timerId = window.setTimeout(() => {
        toastTimersRef.current.delete(timerId);
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, action ? 6500 : 3600);
      toastTimersRef.current.add(timerId);
    },
    [],
  );

  const selectConversation = useCallback(
    (convId: string | null, opts?: { switchToMessages?: boolean }) => {
      setHistoryWindowConvId(null);
      setJumpTargetMsgId(null);
      setActiveConvId(convId);
      if (opts?.switchToMessages) {
        setActiveTab("messages");
      }
      setCompactView(convId ? "detail" : "list");
    },
    [],
  );

  const handleOpenFile = useCallback(
    async (path: string) => {
      if (!isTauriRuntime()) {
        notify(`预览模式：打开文件 ${path}`);
        return;
      }
      try {
        await limesApi.openLocalFile(path);
      } catch (err) {
        notify(`打开文件失败：${String(err)}`, "error");
      }
    },
    [notify],
  );

  const handleRevealFile = useCallback(
    async (path: string) => {
      if (!isTauriRuntime()) {
        notify(`预览模式：定位文件 ${path}`);
        return;
      }
      try {
        const res = await limesApi.revealInExplorer(path, false);
        if (res.status === "missing_with_parent" && res.parent_path) {
          const parentDir = res.parent_path;
          notify(res.message ?? "原文件已被移动或删除", "info", {
            label: "打开所在目录",
            onClick: () => {
              void limesApi.openLocalFile(parentDir).catch((e) => {
                notify(`打开所在目录失败：${String(e)}`, "error");
              });
            },
          });
        } else if (res.status === "parent_opened" && res.message) {
          notify(res.message, "info");
        } else if (res.status === "not_found") {
          notify(res.message ?? "原文件及所在目录均已不存在", "error");
        }
      } catch (err) {
        notify(`定位文件失败：${String(err)}`, "error");
      }
    },
    [notify],
  );

  useEffect(() => {
    const sync = () => {
      const dark = applyAppearanceToDocument(themeMode, {
        accent_color: appSettings.accent_color,
        font_family: appSettings.font_family,
        font_size: appSettings.font_size,
      });
      setIsDark(dark);
    };
    sync();
    try {
      localStorage.setItem(THEME_STORAGE_KEY, themeMode);
    } catch {
      // Ignore
    }
    if (themeMode !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, [
    themeMode,
    appSettings.accent_color,
    appSettings.font_family,
    appSettings.font_size,
  ]);

  const loadAppSettings = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const cfg = await limesApi.getAppSettings();
      setAppSettings(cfg);
      if (
        cfg.theme_mode === "light" ||
        cfg.theme_mode === "dark" ||
        cfg.theme_mode === "system"
      ) {
        setThemeMode(cfg.theme_mode);
      }
      if (cfg.send_mode === "enter" || cfg.send_mode === "ctrl_enter") {
        setSendMode(cfg.send_mode);
        try {
          localStorage.setItem(SEND_MODE_STORAGE_KEY, cfg.send_mode);
        } catch {
          // Ignore storage error
        }
      }
    } catch (err) {
      console.warn("Failed to load app settings:", err);
    }
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void limesApi
      .subscribeSettingsUpdated((cfg) => {
        if (!active) return;
        setAppSettings(cfg);
        if (
          cfg.theme_mode === "light" ||
          cfg.theme_mode === "dark" ||
          cfg.theme_mode === "system"
        ) {
          setThemeMode(cfg.theme_mode);
        }
        if (cfg.send_mode === "enter" || cfg.send_mode === "ctrl_enter") {
          setSendMode(cfg.send_mode);
          try {
            localStorage.setItem(SEND_MODE_STORAGE_KEY, cfg.send_mode);
          } catch {
            // Ignore storage error
          }
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to subscribe settings updates:", err);
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleUpdateSettings = useCallback(
    async (patch: UpdateAppSettingsPatch): Promise<boolean> => {
      if (!isTauriRuntime()) {
        setAppSettings((prev) => ({ ...prev, ...patch }));
        return true;
      }
      try {
        const updated = await limesApi.updateAppSettings(patch);
        setAppSettings(updated);
        return true;
      } catch (err) {
        notify(`保存设置失败：${String(err)}`, "error");
        return false;
      }
    },
    [notify],
  );

  const handleSelectTheme = useCallback(
    (mode: ThemeMode) => {
      const prevMode = themeModeRef.current;
      setThemeMode(mode);
      void handleUpdateSettings({ theme_mode: mode }).then((ok) => {
        if (!ok) setThemeMode(prevMode);
      });
    },
    [handleUpdateSettings],
  );

  const cycleTheme = useCallback(() => {
    const prevMode = themeModeRef.current;
    const next: ThemeMode =
      prevMode === "light" ? "dark" : prevMode === "dark" ? "system" : "light";
    setThemeMode(next);
    void handleUpdateSettings({ theme_mode: next }).then((ok) => {
      if (!ok) setThemeMode(prevMode);
    });
  }, [handleUpdateSettings]);

  const handleChangeSendMode = useCallback(
    (mode: "enter" | "ctrl_enter") => {
      const prevMode = sendModeRef.current;
      setSendMode(mode);
      try {
        localStorage.setItem(SEND_MODE_STORAGE_KEY, mode);
      } catch {
        // Ignore storage error
      }
      void handleUpdateSettings({ send_mode: mode }).then((ok) => {
        if (!ok) {
          setSendMode(prevMode);
          try {
            localStorage.setItem(SEND_MODE_STORAGE_KEY, prevMode);
          } catch {
            // Ignore storage error
          }
        }
      });
    },
    [handleUpdateSettings],
  );

  const handleSelectNavTab = useCallback(
    (tab: NavTab) => {
      if (tab === activeTab && isCompact && compactView === "detail") {
        setCompactView("list");
        return;
      }
      setActiveTab(tab);
      if (!isCompact && tab === "messages" && activeConvIdRef.current) {
        setCompactView("detail");
      } else {
        setCompactView("list");
      }
    },
    [activeTab, compactView, isCompact],
  );

  const refreshCustomStickers = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const list = await limesApi.listCustomStickers();
      setCustomStickers(list);
    } catch (err) {
      console.warn("Failed to load custom stickers:", err);
    }
  }, []);

  useEffect(() => {
    void refreshCustomStickers();
  }, [refreshCustomStickers]);

  const refreshClipboardHistory = useCallback(
    async (query?: string, kind?: "all" | "text" | "image") => {
      const hasExplicitFilter = query !== undefined || kind !== undefined;
      if (hasExplicitFilter) {
        clipboardFilterRef.current = {
          query: query ?? clipboardFilterRef.current.query,
          kind: kind ?? clipboardFilterRef.current.kind,
        };
      }
      const effectiveQuery = clipboardFilterRef.current.query;
      const effectiveKind = clipboardFilterRef.current.kind ?? "all";
      if (!isTauriRuntime()) {
        setClipboardEntries((prev) => {
          if (prev.length > 0) return prev;
          const now = Date.now();
          const demo: ClipboardEntryDto[] = [
            {
              entry_id: "preview-clip-1",
              content_kind: "text",
              text_content: "\\\\192.168.10.5\\共享图纸\\2026\\B2地下室配筋终版_v3.dwg",
              cas_hash: null,
              byte_size: 62,
              is_pinned: true,
              created_at: now - 3600_000,
              updated_at: now - 600_000,
            },
            {
              entry_id: "preview-clip-2",
              content_kind: "text",
              text_content: "三楼会议室下午 16:30 施工图会审，请各专业准备校审清单。",
              cas_hash: null,
              byte_size: 84,
              is_pinned: false,
              created_at: now - 1200_000,
              updated_at: now - 300_000,
            },
          ];
          setClipboardStatus((s) => ({ ...s, total_count: demo.length }));
          return demo;
        });
        return;
      }
      try {
        const [rows, status] = await Promise.all([
          limesApi.listClipboardHistory({
            query: effectiveQuery ?? null,
            kind: effectiveKind,
            limit: 100,
          }),
          limesApi.getClipboardMonitorStatus(),
        ]);
        setClipboardEntries(rows);
        setClipboardStatus(status);
      } catch (err) {
        console.warn("Failed to load clipboard history:", err);
      }
    },
    [],
  );

  const refreshQuickPhrases = useCallback(async () => {
    if (!isTauriRuntime()) {
      setQuickPhrases((prev) => {
        if (prev.length > 0) return prev;
        const now = Date.now();
        return [
          {
            phrase_id: "preview-qp-1",
            category: "标准回复",
            title: "收到核对",
            content: "已收到，正在核对图纸，确认后马上回复您。",
            sort_order: 1,
            use_count: 6,
            created_at: now - 86400_000,
            updated_at: now - 3600_000,
          },
          {
            phrase_id: "preview-qp-2",
            category: "工作路径",
            title: "施工图共享归档",
            content: "\\\\192.168.10.5\\项目归档\\2026\\终版施工图",
            sort_order: 2,
            use_count: 11,
            created_at: now - 86400_000,
            updated_at: now - 1800_000,
          },
        ];
      });
      return;
    }
    try {
      const list = await limesApi.listQuickPhrases();
      setQuickPhrases(list);
    } catch (err) {
      console.warn("Failed to load quick phrases:", err);
    }
  }, []);

  useEffect(() => {
    void refreshClipboardHistory();
    void refreshQuickPhrases();
  }, [refreshClipboardHistory, refreshQuickPhrases]);

  const clearScheduledSnapshotRefresh = useCallback(() => {
    if (refreshSnapshotTimerRef.current !== null) {
      window.clearTimeout(refreshSnapshotTimerRef.current);
      refreshSnapshotTimerRef.current = null;
    }
  }, []);

  const refreshSnapshot = useCallback(async () => {
    clearScheduledSnapshotRefresh();
    if (!isTauriRuntime()) {
      const preview = buildBrowserPreviewData();
      setSnapshot((prev) => prev ?? preview.snapshot);
      setMessagesByConv((prev) =>
        Object.keys(prev).length > 0 ? prev : preview.messages,
      );
      return;
    }
    if (refreshSnapshotInFlightRef.current) {
      refreshSnapshotDirtyRef.current = true;
      return refreshSnapshotInFlightRef.current;
    }
    const run = async () => {
      try {
        do {
          refreshSnapshotDirtyRef.current = false;
          const snap = await limesApi.getWorkbenchSnapshot();
          setSnapshot(snap);
          setLoadError(null);
          setDraftsByConv((prev) => {
            const now = Date.now();
            const map: Record<string, DraftDto> = {};
            for (const d of snap.drafts) {
              const localTs = draftLocalEditAtRef.current.get(d.conv_id);
              if (localTs && now - localTs < 1500 && prev[d.conv_id]) {
                map[d.conv_id] = prev[d.conv_id];
              } else {
                map[d.conv_id] = d;
              }
            }
            for (const [cid, localTs] of draftLocalEditAtRef.current.entries()) {
              if (now - localTs < 1500 && prev[cid] && !(cid in map)) {
                map[cid] = prev[cid];
              } else if (now - localTs >= 1500) {
                draftLocalEditAtRef.current.delete(cid);
              }
            }
            return map;
          });
          setActiveConvId((prev) => {
            if (prev && snap.conversations.some((c) => c.conv_id === prev)) {
              return prev;
            }
            return null;
          });
          if (
            activeConvIdRef.current &&
            !snap.conversations.some((c) => c.conv_id === activeConvIdRef.current)
          ) {
            setCompactView("list");
          }
        } while (refreshSnapshotDirtyRef.current);
      } catch (err) {
        if (!hasSnapshotRef.current) {
          setLoadError(String(err));
        } else {
          notify(`刷新数据失败：${String(err)}`, "error");
        }
      } finally {
        refreshSnapshotInFlightRef.current = null;
      }
    };
    const promise = run();
    refreshSnapshotInFlightRef.current = promise;
    return promise;
  }, [clearScheduledSnapshotRefresh, notify]);

  const scheduleSnapshotRefresh = useCallback(() => {
    if (!isTauriRuntime()) {
      void refreshSnapshot();
      return;
    }
    if (refreshSnapshotInFlightRef.current) {
      refreshSnapshotDirtyRef.current = true;
      return;
    }
    if (refreshSnapshotTimerRef.current !== null) return;
    refreshSnapshotTimerRef.current = window.setTimeout(() => {
      refreshSnapshotTimerRef.current = null;
      void refreshSnapshot();
    }, SNAPSHOT_REFRESH_DEBOUNCE_MS);
  }, [refreshSnapshot]);

  const handleUpdateConvWallpaper = useCallback(
    async (convId: string, wallpaperRef: string | null): Promise<boolean> => {
      const nextMap = { ...appSettings.conv_wallpapers };
      if (wallpaperRef === null) {
        delete nextMap[convId];
      } else {
        nextMap[convId] = wallpaperRef;
      }
      return handleUpdateSettings({ conv_wallpapers: nextMap });
    },
    [appSettings.conv_wallpapers, handleUpdateSettings],
  );

  const loadConversationMessages = useCallback(
    async (
      convId: string,
      markRead = true,
      opts?: { allowDuringHistoryWindow?: boolean; specificUnreadIds?: string[] },
    ) => {
      if (!isTauriRuntime()) return;
      if (
        !opts?.allowDuringHistoryWindow &&
        historyWindowConvIdRef.current === convId
      ) {
        return;
      }
      try {
        const pageSize = 100;
        const fresh = await limesApi.listMessages(convId, null, pageSize);
        if (
          !opts?.allowDuringHistoryWindow &&
          historyWindowConvIdRef.current === convId
        ) {
          return;
        }
        setMessagesByConv((prev) => {
          const existing = prev[convId] ?? [];
          if (existing.length === 0 || fresh.length === 0) {
            return { ...prev, [convId]: fresh };
          }
          // Preserve any already-paginated older history before the fresh tail window
          const freshIds = new Set(fresh.map((m) => m.msg_id));
          const oldestFreshTs = fresh[0].created_at;
          const preservedOlder = existing.filter(
            (m) => m.created_at < oldestFreshTs && !freshIds.has(m.msg_id),
          );
          if (preservedOlder.length === 0) {
            return { ...prev, [convId]: fresh };
          }
          return { ...prev, [convId]: [...preservedOlder, ...fresh] };
        });
        setHasMoreOlderByConv((prev) => {
          if (convId in prev) return prev;
          return { ...prev, [convId]: fresh.length >= pageSize };
        });

        if (markRead) {
          const selfUid = selfUidRef.current;
          const conv = snapshotRef.current?.conversations.find(
            (c) => c.conv_id === convId,
          );
          const hasConvUnread = (conv?.unread_count ?? 0) > 0;
          const shouldMark =
            hasConvUnread || Boolean(opts?.specificUnreadIds?.length);
          if (selfUid && shouldMark) {
            let markedSet = markedReadIdsRef.current.get(convId);
            if (!markedSet) {
              markedSet = new Set<string>();
              markedReadIdsRef.current.set(convId, markedSet);
            }
            const candidateIds =
              opts?.specificUnreadIds && opts.specificUnreadIds.length > 0
                ? opts.specificUnreadIds
                : fresh
                    .filter(
                      (m) =>
                        m.sender_uid !== selfUid &&
                        m.status !== "recalled" &&
                        m.msg_type !== "system",
                    )
                    .slice(-50)
                    .map((m) => m.msg_id);
            const toMark = candidateIds.filter((id) => !markedSet!.has(id));
            if (toMark.length > 0) {
              for (const id of toMark) markedSet.add(id);
              void limesApi
                .markConversationRead(convId, toMark)
                .then(() => refreshSnapshot())
                .catch((err) => {
                  for (const id of toMark) markedSet?.delete(id);
                  console.warn("Failed to mark conversation read:", err);
                });
            }
          }
        }
      } catch (err) {
        notify(`加载聊天记录失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot],
  );

  const loadOlderMessages = useCallback(
    async (convId: string) => {
      if (!isTauriRuntime()) return;
      if (loadingOlderByConv[convId]) return;
      const existing = messagesByConv[convId] ?? [];
      if (existing.length === 0) {
        setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: false }));
        return;
      }

      const oldestTs = existing[0].created_at;
      const pageSize = 100;
      setLoadingOlderByConv((prev) => ({ ...prev, [convId]: true }));
      try {
        const older = await limesApi.listMessages(convId, oldestTs, pageSize);
        if (older.length < pageSize) {
          setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: false }));
        }
        if (older.length > 0) {
          setMessagesByConv((prev) => {
            const cur = prev[convId] ?? [];
            const seen = new Set(cur.map((m) => m.msg_id));
            const uniqueOlder = older.filter((m) => !seen.has(m.msg_id));
            if (uniqueOlder.length === 0) return prev;
            const merged = [...uniqueOlder, ...cur].sort((a, b) =>
              a.created_at !== b.created_at
                ? a.created_at - b.created_at
                : a.msg_id.localeCompare(b.msg_id),
            );
            return { ...prev, [convId]: merged };
          });
        }
      } catch (err) {
        notify(`加载更早消息失败：${String(err)}`, "error");
      } finally {
        setLoadingOlderByConv((prev) => ({ ...prev, [convId]: false }));
      }
    },
    [loadingOlderByConv, messagesByConv, notify],
  );

  const refreshUpdateStatus = useCallback(async () => {
    if (!isTauriRuntime()) {
      setUpdateStatus((prev) =>
        prev ?? {
          current_version: "0.1.1",
          target_platform: "windows-x86_64",
          shared_release: null,
          available_update: null,
          available_seeder_count: 0,
          download_phase: "idle",
          downloaded_bytes: 0,
          total_bytes: 0,
          ready_package_path: null,
          last_error: null,
        },
      );
      return;
    }
    try {
      const st = await limesApi.getUpdateStatus();
      setUpdateStatus(st);
    } catch {
      // Ignore transient update status error
    }
  }, []);

  useEffect(() => {
    void refreshSnapshot();
    void loadAppSettings();
    void refreshUpdateStatus();
  }, [refreshSnapshot, loadAppSettings, refreshUpdateStatus]);

  // Handle pending navigation from Nudge popup (including after tray rebuild)
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;

    const navigateToConv = (convId: string) => {
      if (!convId) return;
      selectConversation(convId, { switchToMessages: true });
    };

    if (!pendingNavTakenRef.current) {
      pendingNavTakenRef.current = true;
      void limesApi
        .takePendingNavigation()
        .then((cid) => {
          if (cid) navigateToConv(cid);
        })
        .catch((err) => {
          console.warn("Failed to take pending navigation:", err);
        });

      void limesApi
        .takePendingOcrTarget()
        .then((pendingOcr) => {
          if (pendingOcr) {
            setWorkbenchOcrTarget({
              fileName: pendingOcr.file_name,
              localPath: pendingOcr.local_path,
            });
          }
        })
        .catch((err) => {
          console.warn("Failed to take pending OCR target:", err);
        });
    }

    void limesApi
      .subscribeNavigateConv((cid) => {
        if (!active) return;
        navigateToConv(cid);
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to subscribe navigate-conv:", err);
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [selectConversation]);

  useEffect(() => {
    if (activeConvId && historyWindowConvId !== activeConvId) {
      void loadConversationMessages(activeConvId, true);
    }
  }, [activeConvId, historyWindowConvId, loadConversationMessages]);

  useEffect(() => {
    if (
      activeTab === "messages" &&
      activeConvId === null &&
      compactView === "detail"
    ) {
      setCompactView("list");
    }
  }, [activeTab, activeConvId, compactView]);

  // Keep Rust backend informed about which conversation is actively viewed so foreground
  // desktop notifications do not interrupt the active chat window.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const viewedConv = activeTab === "messages" ? activeConvId : null;
    void limesApi.setActiveConversation(viewedConv).catch(() => {});
    return () => {
      void limesApi.setActiveConversation(null).catch(() => {});
    };
  }, [activeTab, activeConvId]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const timer = window.setInterval(() => {
      void limesApi
        .getNetworkStatus()
        .then((net) => {
          setSnapshot((prev) => {
            if (!prev) return prev;
            const cur = prev.network_status;
            const sameNics =
              cur.nics.length === net.nics.length &&
              cur.nics.every(
                (n, i) =>
                  n.name === net.nics[i]?.name &&
                  n.ip === net.nics[i]?.ip &&
                  n.prefix_len === net.nics[i]?.prefix_len,
              );
            if (
              sameNics &&
              cur.online_peer_count === net.online_peer_count &&
              cur.is_bridge === net.is_bridge &&
              cur.relay_enabled === net.relay_enabled &&
              cur.relay_active_streams === net.relay_active_streams &&
              cur.relay_max_streams === net.relay_max_streams &&
              cur.relay_bytes_per_sec === net.relay_bytes_per_sec &&
              cur.relay_total_bytes === net.relay_total_bytes &&
              cur.quic_addr === net.quic_addr &&
              cur.discovery_addr === net.discovery_addr
            ) {
              return prev;
            }
            return { ...prev, network_status: net };
          });
        })
        .catch(() => {});
    }, 3000);
    return () => window.clearInterval(timer);
  }, []);

  const refreshClockProbe = useCallback(
    async (options?: {
      silent?: boolean;
      trustedOverride?: string[];
      manualOverride?: boolean;
    }) => {
      const silent = options?.silent ?? false;
      const trustedIds = options?.trustedOverride ?? clockTrustedIdsRef.current;
      const manualRef = options?.manualOverride ?? clockManualRefRef.current;
      if (!silent) setClockProbing(true);
      try {
        if (!isTauriRuntime()) {
          setClockReport(buildPreviewClockReport(manualRef, trustedIds));
          return;
        }
        const next = await limesApi.probeLanClocks(trustedIds);
        setClockReport(next);
      } catch (err) {
        if (!silent) {
          notify(`局域网时钟检测失败：${String(err)}`, "error");
        }
      } finally {
        if (!silent) setClockProbing(false);
      }
    },
    [notify],
  );

  // Read-only background LAN clock drift monitor:
  // runs 15s after startup and every 15 minutes thereafter; never triggers UAC.
  useEffect(() => {
    if (!isTauriRuntime()) {
      setClockReport(
        buildPreviewClockReport(
          clockManualRefRef.current,
          clockTrustedIdsRef.current,
        ),
      );
      return;
    }
    if (clockManualRefRef.current) {
      void limesApi.setClockManualReference(true).catch(() => {});
    }
    const initialTimer = window.setTimeout(() => {
      void refreshClockProbe({ silent: true });
    }, CLOCK_INITIAL_DELAY_MS);
    const intervalTimer = window.setInterval(() => {
      void refreshClockProbe({ silent: true });
    }, CLOCK_POLL_INTERVAL_MS);
    return () => {
      window.clearTimeout(initialTimer);
      window.clearInterval(intervalTimer);
    };
  }, [refreshClockProbe]);

  useEffect(() => {
    if (activeTab === "tools" && workbenchSection === "clock" && !clockReport) {
      void refreshClockProbe({ silent: false });
    }
  }, [activeTab, workbenchSection, clockReport, refreshClockProbe]);

  const handleToggleClockManualRef = useCallback(
    async (enabled: boolean) => {
      setClockManualReference(enabled);
      clockManualRefRef.current = enabled;
      try {
        localStorage.setItem(CLOCK_MANUAL_REF_KEY, enabled ? "true" : "false");
      } catch {
        // Ignore storage restriction
      }
      if (!isTauriRuntime()) {
        setClockReport(
          buildPreviewClockReport(enabled, clockTrustedIdsRef.current),
        );
        notify(
          enabled
            ? "已将本机设为内网基准时间源（L1）"
            : "已取消内网基准时间源设置",
        );
        return;
      }
      try {
        await limesApi.setClockManualReference(enabled);
        await refreshClockProbe({ silent: false, manualOverride: enabled });
        notify(
          enabled
            ? "已将本机设为内网基准时间源（L1）"
            : "已取消内网基准时间源设置",
        );
      } catch (err) {
        notify(`更新基准时间源设置失败：${String(err)}`, "error");
      }
    },
    [notify, refreshClockProbe],
  );

  const handleToggleClockTrustDevice = useCallback(
    async (deviceId: string, trusted: boolean) => {
      const prev = clockTrustedIdsRef.current;
      const nextSet = new Set(prev);
      if (trusted) {
        nextSet.add(deviceId);
      } else {
        nextSet.delete(deviceId);
      }
      const next = Array.from(nextSet);
      setClockTrustedDeviceIds(next);
      clockTrustedIdsRef.current = next;
      try {
        localStorage.setItem(CLOCK_TRUSTED_DEVICES_KEY, JSON.stringify(next));
      } catch {
        // Ignore storage restriction
      }
      await refreshClockProbe({ silent: true, trustedOverride: next });
    },
    [refreshClockProbe],
  );

  const handleApplyClockOffset = useCallback(
    async (offsetMs: number, sourceLabel: string) => {
      setClockCalibrating(true);
      try {
        if (!isTauriRuntime()) {
          notify(`预览模式下未实际修改系统时间（参考源：${sourceLabel}）`);
          return;
        }
        const res = await limesApi.applyWindowsClockOffset(offsetMs);
        if (res.ok) {
          notify(`系统时间已校准（参考源：${sourceLabel}），正在复测...`);
          await refreshClockProbe({ silent: false });
        } else if (res.code === "cancelled") {
          notify("已取消管理员授权，系统时间未改动");
        } else {
          notify(res.message || "校准系统时间失败", "error");
        }
      } catch (err) {
        notify(`校准系统时间失败：${String(err)}`, "error");
      } finally {
        setClockCalibrating(false);
      }
    },
    [notify, refreshClockProbe],
  );

  const coreHandlersRef = useRef({
    loadConversationMessages,
    notify,
    refreshClipboardHistory,
    refreshSnapshot,
    scheduleSnapshotRefresh,
    refreshUpdateStatus,
  });
  coreHandlersRef.current = {
    loadConversationMessages,
    notify,
    refreshClipboardHistory,
    refreshSnapshot,
    scheduleSnapshotRefresh,
    refreshUpdateStatus,
  };

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    let retryTimer: number | null = null;

    const clearTransferProgress = (transferId: string) => {
      progressBufferRef.current.delete(transferId);
      setLiveProgress((prev) => {
        if (!(transferId in prev)) return prev;
        const copy = { ...prev };
        delete copy[transferId];
        return copy;
      });
    };

    const scheduleProgressFlush = () => {
      if (progressFlushTimerRef.current !== null) return;
      progressFlushTimerRef.current = window.setTimeout(() => {
        progressFlushTimerRef.current = null;
        if (!active || progressBufferRef.current.size === 0) return;
        const batch = Array.from(progressBufferRef.current.values());
        progressBufferRef.current.clear();
        setLiveProgress((prev) => {
          const next = { ...prev };
          for (const item of batch) {
            const old = next[item.transfer_id];
            let speed = old?.speed_bytes_per_sec ?? 0;
            if (old && item.updated_at > old.updated_at) {
              const dtSec = (item.updated_at - old.updated_at) / 1000;
              const delta = Math.max(
                0,
                item.transferred_bytes - old.transferred_bytes,
              );
              if (dtSec >= 0.15) {
                speed = Math.round(delta / dtSec);
              }
            }
            next[item.transfer_id] = { ...item, speed_bytes_per_sec: speed };
          }
          return next;
        });
      }, 150);
    };

    const scheduleUpdateProgressFlush = () => {
      if (updateProgressFlushTimerRef.current !== null) return;
      updateProgressFlushTimerRef.current = window.setTimeout(() => {
        updateProgressFlushTimerRef.current = null;
        if (!active || !updateProgressBufferRef.current) return;
        const latest = updateProgressBufferRef.current;
        updateProgressBufferRef.current = null;
        setUpdateStatus((prev) =>
          prev
            ? {
                ...prev,
                download_phase: "downloading",
                downloaded_bytes: latest.downloaded_bytes,
                total_bytes: latest.total_bytes,
              }
            : prev,
        );
      }, 150);
    };

    const handleEvent = (ev: UiCoreEvent) => {
      if (!active) return;
      const h = coreHandlersRef.current;

      switch (ev.type) {
        case "file_transfer_progress": {
          progressBufferRef.current.set(ev.transfer_id, {
            transfer_id: ev.transfer_id,
            transferred_bytes: ev.transferred_bytes,
            total_bytes: ev.total_bytes,
            speed_bytes_per_sec: 0,
            updated_at: Date.now(),
          });
          scheduleProgressFlush();
          break;
        }
        case "message_received": {
          clearTypingEntry(ev.message.conv_id, ev.message.sender_uid);
          h.scheduleSnapshotRefresh();
          if (ev.message.conv_id === activeConvIdRef.current) {
            const isIncoming =
              ev.message.sender_uid !== selfUidRef.current &&
              ev.message.status !== "recalled" &&
              ev.message.msg_type !== "system";
            void h.loadConversationMessages(ev.message.conv_id, isIncoming, {
              specificUnreadIds: isIncoming ? [ev.message.msg_id] : undefined,
            });
          }
          break;
        }
        case "typing_received": {
          if (ev.sender_uid === selfUidRef.current) break;
          if (ev.is_typing) {
            const matchedPeer = peersByIdRef.current.get(ev.sender_uid);
            const resolvedName = matchedPeer ? peerLabel(matchedPeer) : "对方";
            recordTypingEntry(ev.conv_id, ev.sender_uid, resolvedName);
          } else {
            clearTypingEntry(ev.conv_id, ev.sender_uid);
          }
          break;
        }
        case "message_status_updated": {
          h.scheduleSnapshotRefresh();
          const curList = messagesByConvRef.current[ev.conv_id];
          const hit = curList?.some((m) => m.msg_id === ev.msg_id) ?? false;
          if (hit) {
            setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (m.msg_id !== ev.msg_id) return m;
                if (m.status === ev.status) return m;
                changed = true;
                return { ...m, status: ev.status };
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (ev.conv_id === activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "message_recalled": {
          h.scheduleSnapshotRefresh();
          if (ev.conv_id === activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "read_receipt_received": {
          h.scheduleSnapshotRefresh();
          const curList = messagesByConvRef.current[ev.conv_id];
          const isGroupConv = ev.conv_id.startsWith("grp:");
          const idSet = new Set(ev.msg_ids);
          const allHit =
            Boolean(curList) &&
            ev.msg_ids.length > 0 &&
            ev.msg_ids.every((id) => curList!.some((m) => m.msg_id === id));
          if (!isGroupConv && allHit) {
            setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (!idSet.has(m.msg_id) || m.sender_uid === ev.reader_uid) {
                  return m;
                }
                const nextStatus =
                  m.status === "recalled" ? m.status : ("read" as const);
                const nextReadCount = Math.max(m.read_count, 1);
                if (
                  m.status === nextStatus &&
                  m.read_count === nextReadCount
                ) {
                  return m;
                }
                changed = true;
                return { ...m, status: nextStatus, read_count: nextReadCount };
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (isGroupConv && ev.reader_uid === selfUidRef.current) {
            // Own read receipts do not alter peers' read counts in group conversations.
            break;
          } else if (ev.conv_id === activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "offline_notice_shown": {
          setOfflineNoticesByUser((prev) => ({
            ...prev,
            [ev.user_id]: ev.notice,
          }));
          break;
        }
        case "file_offer_pending": {
          if (ev.should_prompt) {
            setPromptedTransferIds((prev) => {
              const next = new Set(prev);
              next.add(ev.transfer_id);
              return next;
            });
            setDismissedTransferIds((prev) => {
              if (!prev.has(ev.transfer_id)) return prev;
              const next = new Set(prev);
              next.delete(ev.transfer_id);
              return next;
            });
            const thresholdBytes =
              Math.max(1, appSettingsRef.current.desktop_auto_accept_max_mb) *
              1024 *
              1024;
            const kindLabel =
              ev.total_size > thresholdBytes ? "收到大文件" : "收到文件";
            h.notify(
              `${kindLabel}「${ev.file_name}」，请确认接收或另存为`,
              "info",
              undefined,
              ev.transfer_id,
            );
          }
          h.scheduleSnapshotRefresh();
          if (activeConvIdRef.current) {
            void h.loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "file_offer_dismissed": {
          setPromptedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          setDismissedTransferIds((prev) => {
            if (prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.add(ev.transfer_id);
            return next;
          });
          setToasts((prev) =>
            prev.filter((t) => t.transferId !== ev.transfer_id),
          );
          h.scheduleSnapshotRefresh();
          if (activeConvIdRef.current) {
            void h.loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "multi_device_file_policy_updated": {
          setMultiDeviceEventTick((t) => t + 1);
          h.scheduleSnapshotRefresh();
          break;
        }
        case "file_transfer_completed": {
          clearTransferProgress(ev.transfer_id);
          setPromptedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          setDismissedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          setToasts((prev) =>
            prev.filter((t) => t.transferId !== ev.transfer_id),
          );
          h.notify(
            `${ev.direction === "send" ? "发送完成" : "接收完成"}：${ev.file_name}`,
          );
          h.scheduleSnapshotRefresh();
          if (activeConvIdRef.current) {
            void h.loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "file_transfer_rejected": {
          if (ev.transfer_id) {
            const tid = ev.transfer_id;
            clearTransferProgress(tid);
            setPromptedTransferIds((prev) => {
              if (!prev.has(tid)) return prev;
              const next = new Set(prev);
              next.delete(tid);
              return next;
            });
            setToasts((prev) => prev.filter((t) => t.transferId !== tid));
          }
          h.notify(`文件「${ev.file_name}」已被拒收：${ev.detail}`, "error");
          h.scheduleSnapshotRefresh();
          break;
        }
        case "file_transfer_failed": {
          if (ev.transfer_id) {
            const tid = ev.transfer_id;
            clearTransferProgress(tid);
            setPromptedTransferIds((prev) => {
              if (!prev.has(tid)) return prev;
              const next = new Set(prev);
              next.delete(tid);
              return next;
            });
            setToasts((prev) => prev.filter((t) => t.transferId !== tid));
          }
          h.notify(`文件传输失败：${ev.reason}`, "error");
          h.scheduleSnapshotRefresh();
          break;
        }
        case "nudge_received": {
          if (ev.silenced) {
            h.notify(`收到静默提醒（当前忙碌/勿扰）：${ev.message || "对方提醒您查看消息"}`);
          }
          break;
        }
        case "device_paired": {
          h.notify(`新设备「${ev.device_name}」已成功配对，正在自动同步记录`);
          setMultiDeviceEventTick((t) => t + 1);
          void h.refreshSnapshot();
          break;
        }
        case "device_revoked": {
          h.notify("已移除指定设备授权");
          setMultiDeviceEventTick((t) => t + 1);
          void h.refreshSnapshot();
          break;
        }
        case "system_notice": {
          h.notify(ev.message, ev.tone);
          break;
        }
        case "open_ocr_result": {
          setWorkbenchOcrTarget({
            fileName: ev.file_name,
            localPath: ev.local_path,
          });
          break;
        }
        case "message_reaction_updated": {
          if (activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "card_updated": {
          if (activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "clipboard_history_updated": {
          void h.refreshClipboardHistory();
          break;
        }
        case "self_profile_updated": {
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  self_profile: {
                    ...prev.self_profile,
                    display_name: ev.display_name,
                    department: ev.department,
                    avatar_hash: ev.avatar_hash,
                    status_text: ev.status_text,
                    offline_notice: ev.offline_notice,
                  },
                }
              : prev,
          );
          void h.refreshSnapshot();
          break;
        }
        case "update_available": {
          setDismissedUpdateVersion((prev) =>
            prev === ev.version ? prev : null,
          );
          void h.refreshUpdateStatus();
          break;
        }
        case "update_download_progress": {
          updateProgressBufferRef.current = {
            downloaded_bytes: ev.downloaded_bytes,
            total_bytes: ev.total_bytes,
          };
          scheduleUpdateProgressFlush();
          break;
        }
        case "update_ready_to_install": {
          setDismissedUpdateVersion(null);
          h.notify(`新版本 v${ev.version} 已下载并通过安全校验`, "info", {
            label: "立即重启更新",
            onClick: () => {
              setInitialSettingsCategory("about");
              setActiveTab("settings");
            },
          });
          void h.refreshUpdateStatus();
          break;
        }
        case "update_download_failed": {
          h.notify(`获取新版本 v${ev.version} 失败：${ev.reason}`, "error");
          void h.refreshUpdateStatus();
          break;
        }
        case "update_status_changed": {
          void h.refreshUpdateStatus();
          break;
        }
        case "share_cabinets_changed":
        case "remote_share_cabinets_updated": {
          setShareRefreshSignal((n) => n + 1);
          break;
        }
        case "peer_discovered":
        case "peer_updated":
        case "peer_profile_updated": {
          setOfflineNoticesByUser((prev) => {
            if (!("user_id" in ev) || !(ev.user_id in prev)) return prev;
            const copy = { ...prev };
            delete copy[ev.user_id];
            return copy;
          });
          h.scheduleSnapshotRefresh();
          break;
        }
        case "group_updated":
        case "group_announcement_updated":
        case "sync_completed": {
          h.scheduleSnapshotRefresh();
          if (activeConvIdRef.current) {
            void h.loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "contact_removed": {
          setOfflineNoticesByUser((prev) => {
            if (!(ev.user_id in prev)) return prev;
            const copy = { ...prev };
            delete copy[ev.user_id];
            return copy;
          });
          setSelectedContactId((prev) =>
            prev === ev.user_id ? null : prev,
          );
          if (ev.deleted_chat_history) {
            const dmCid = `dm:${ev.user_id}`;
            setMessagesByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            setDraftsByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            setHasMoreOlderByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            setLoadingOlderByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            markedReadIdsRef.current.delete(dmCid);
            draftLocalEditAtRef.current.delete(dmCid);
            if (historyWindowConvIdRef.current === dmCid) {
              setHistoryWindowConvId(null);
              setJumpTargetMsgId(null);
            }
            if (activeConvIdRef.current === dmCid) {
              setActiveConvId(null);
              setCompactView("list");
            }
          }
          void h.refreshSnapshot();
          break;
        }
        case "peer_offline": {
          clearTypingEntry(null, ev.user_id);
          h.scheduleSnapshotRefresh();
          break;
        }
        case "presence_changed":
        case "network_healed": {
          h.scheduleSnapshotRefresh();
          break;
        }
        case "relay_toggled":
        case "app_lock_changed": {
          void h.refreshSnapshot();
          break;
        }
        default:
          break;
      }
    };

    const subscribe = (attempt = 0) => {
      void limesApi
        .subscribeCoreEvents(handleEvent)
        .then((fn) => {
          if (!active) {
            fn();
            return;
          }
          unlisten = fn;
        })
        .catch((err) => {
          if (!active) return;
          console.error("Failed to subscribe core events:", err);
          if (attempt === 0) {
            coreHandlersRef.current.notify(
              "实时消息通道连接异常，正在自动重连",
              "error",
            );
          }
          if (attempt < 5) {
            retryTimer = window.setTimeout(() => subscribe(attempt + 1), 1500);
          }
        });
    };
    subscribe();

    return () => {
      active = false;
      if (retryTimer !== null) window.clearTimeout(retryTimer);
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const isRecorderTarget = (target: EventTarget | null) =>
      target instanceof Element &&
      Boolean(target.closest('[data-shortcut-recorder="true"]'));

    const onCaptureKeyDown = (e: KeyboardEvent) => {
      // Let the Settings shortcut recorder capture any key combo first.
      if (isRecorderTarget(e.target)) return;

      const ctrlOrMeta = e.ctrlKey || e.metaKey;
      const code = e.code;
      const keyLower = e.key.toLowerCase();

      // Release builds disable DevTools shortcuts (F12, Ctrl+Shift+I/J/C).
      if (import.meta.env.PROD) {
        if (
          code === "F12" ||
          e.key === "F12" ||
          (ctrlOrMeta &&
            e.shiftKey &&
            !e.altKey &&
            (code === "KeyI" ||
              code === "KeyJ" ||
              code === "KeyC" ||
              keyLower === "i" ||
              keyLower === "j" ||
              keyLower === "c"))
        ) {
          e.preventDefault();
          e.stopPropagation();
          return;
        }
      }

      // Suppress WebView2 browser default hotkeys (print, save, reload, view source,
      // downloads, browser find, caret browsing, history back/forward) while keeping
      // text editing (Ctrl+C/V/X/A/Z/Y) and app shortcuts (Ctrl+K/F/O) intact.
      const isFunctionBrowserKey =
        code === "F3" ||
        code === "F5" ||
        code === "F7" ||
        e.key === "F3" ||
        e.key === "F5" ||
        e.key === "F7";
      const isCtrlBrowserKey =
        ctrlOrMeta &&
        !e.altKey &&
        (code === "KeyP" ||
          code === "KeyS" ||
          code === "KeyR" ||
          code === "KeyU" ||
          code === "KeyJ" ||
          code === "KeyG" ||
          keyLower === "p" ||
          keyLower === "s" ||
          keyLower === "r" ||
          keyLower === "u" ||
          keyLower === "j" ||
          keyLower === "g");
      const isAltNavKey =
        e.altKey &&
        !ctrlOrMeta &&
        (code === "ArrowLeft" ||
          code === "ArrowRight" ||
          e.key === "ArrowLeft" ||
          e.key === "ArrowRight");

      if (isFunctionBrowserKey || isCtrlBrowserKey || isAltNavKey) {
        e.preventDefault();
        e.stopPropagation();
      }
    };

    const onContextMenu = (e: MouseEvent) => {
      if (import.meta.env.PROD) {
        e.preventDefault();
      }
    };

    window.addEventListener("keydown", onCaptureKeyDown, { capture: true });
    window.addEventListener("contextmenu", onContextMenu);
    return () => {
      window.removeEventListener("keydown", onCaptureKeyDown, {
        capture: true,
      });
      window.removeEventListener("contextmenu", onContextMenu);
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (isLockedRef.current) return;
      if (
        e.target instanceof Element &&
        e.target.closest('[data-shortcut-recorder="true"]')
      ) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearchModalState({ scope: "all", tab: "all" });
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        setSearchModalState({
          scope:
            activeTabRef.current === "messages" && activeConvIdRef.current
              ? "current"
              : "all",
          tab: "all",
        });
      } else if (e.altKey && e.key === "1") {
        handleSelectNavTab("messages");
      } else if (e.altKey && e.key === "2") {
        handleSelectNavTab("contacts");
      } else if (e.altKey && e.key === "3") {
        handleSelectNavTab("transfers");
      } else if (e.altKey && e.key === "4") {
        handleSelectNavTab("tools");
      } else if (e.altKey && e.key === "5") {
        handleSelectNavTab("settings");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleSelectNavTab]);

  const peersById = useMemo(() => {
    const map = new Map<string, PeerDto>();
    for (const p of snapshot?.peers ?? []) map.set(p.user_id, p);
    return map;
  }, [snapshot?.peers]);
  peersByIdRef.current = peersById;

  const groupsById = useMemo(() => {
    const map = new Map<string, NonNullable<typeof snapshot>["groups"][number]>();
    for (const g of snapshot?.groups ?? []) map.set(g.group_id, g);
    return map;
  }, [snapshot?.groups]);

  const activeConversation = useMemo(
    () =>
      snapshot?.conversations.find((c) => c.conv_id === activeConvId) ?? null,
    [snapshot?.conversations, activeConvId],
  );

  const activePeer = useMemo(() => {
    if (!activeConversation?.peer_user_id) return null;
    return peersById.get(activeConversation.peer_user_id) ?? null;
  }, [activeConversation, peersById]);

  const activeGroup = useMemo(() => {
    if (!activeConversation?.group_id) return null;
    return groupsById.get(activeConversation.group_id) ?? null;
  }, [activeConversation, groupsById]);

  const unreadTotal = useMemo(
    () =>
      (snapshot?.conversations ?? []).reduce(
        (sum, c) => sum + (c.is_muted ? 0 : c.unread_count),
        0,
      ),
    [snapshot?.conversations],
  );

  const activeTransferCount = useMemo(
    () =>
      (snapshot?.transfers ?? []).filter(
        (t) =>
          t.state === "pending_manual" ||
          t.state === "queued" ||
          t.state === "transferring",
      ).length,
    [snapshot?.transfers],
  );

  const handleToggleRelay = async (enabled: boolean) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              network_status: { ...prev.network_status, relay_enabled: enabled },
            }
          : prev,
      );
      notify(enabled ? "已开启跨网段转发" : "已暂停跨网段转发");
      return;
    }
    try {
      const net = await limesApi.setRelayEnabled(enabled);
      setSnapshot((prev) => (prev ? { ...prev, network_status: net } : prev));
      notify(enabled ? "已开启跨网段转发" : "已暂停跨网段转发");
    } catch (err) {
      notify(`切换转发开关失败：${String(err)}`, "error");
    }
  };

  const handleRefreshDiscovery = async () => {
    if (!isTauriRuntime()) {
      notify("已刷新在线同事列表");
      return;
    }
    try {
      await limesApi.triggerDiscoveryBurst();
      notify("正在重新查找在线同事");
      if (discoveryTimerRef.current !== null) {
        window.clearTimeout(discoveryTimerRef.current);
      }
      discoveryTimerRef.current = window.setTimeout(() => {
        discoveryTimerRef.current = null;
        void refreshSnapshot();
      }, 600);
    } catch (err) {
      notify(`刷新网络失败：${String(err)}`, "error");
    }
  };

  const handleChangePresence = async (presence: UiPresence) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? { ...prev, self_profile: { ...prev.self_profile, presence } }
          : prev,
      );
      return;
    }
    try {
      await limesApi.setPresence(presence);
      await refreshSnapshot();
    } catch (err) {
      notify(`切换在线状态失败：${String(err)}`, "error");
    }
  };

  const handleUpdateProfile = async (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }): Promise<boolean> => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: {
                ...prev.self_profile,
                display_name: payload.displayName,
                department: payload.department,
                status_text: payload.statusText,
                offline_notice: payload.offlineNotice,
              },
            }
          : prev,
      );
      notify("个人资料已更新");
      return true;
    }
    try {
      await limesApi.updateProfile(payload);
      await refreshSnapshot();
      notify("个人资料已同步至在线同事");
      return true;
    } catch (err) {
      notify(`更新资料失败：${String(err)}`, "error");
      return false;
    }
  };

  const handleSaveAvatar = async (bytes: number[], previewDataUrl: string) => {
    if (!isTauriRuntime()) {
      const mockHash = `preview-${Date.now()}`;
      primeAvatarCache(mockHash, previewDataUrl);
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: { ...prev.self_profile, avatar_hash: mockHash },
            }
          : prev,
      );
      notify("头像已更新");
      return;
    }
    try {
      await limesApi.updateProfile({ avatarBytes: bytes });
      const snap = await limesApi.getWorkbenchSnapshot();
      if (snap.self_profile.avatar_hash) {
        primeAvatarCache(snap.self_profile.avatar_hash, previewDataUrl);
      }
      setSnapshot(snap);
      notify("个人头像已更新并同步至在线同事");
    } catch (err) {
      notify(`更新头像失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleResetAvatar = async () => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: { ...prev.self_profile, avatar_hash: null },
            }
          : prev,
      );
      notify("已恢复默认头像");
      return;
    }
    try {
      await limesApi.updateProfile({ clearAvatar: true });
      await refreshSnapshot();
      notify("已恢复默认头像并同步至在线同事");
    } catch (err) {
      notify(`恢复默认头像失败：${String(err)}`, "error");
    }
  };

  const handleSendText = async (
    convId: string,
    text: string,
    replyToId: string | null,
  ): Promise<boolean> => {
    if (!isTauriRuntime()) {
      const quotedTarget = replyToId
        ? (messagesByConv[convId] ?? []).find((m) => m.msg_id === replyToId)
        : undefined;
      const msg: MessageDto = {
        msg_id: `preview-${Date.now()}`,
        conv_id: convId,
        sender_uid: snapshot?.self_profile.user_id ?? "self",
        sender_did: "dev-self",
        sender_name: snapshot?.self_profile.display_name ?? "我",
        msg_type: "text",
        content: text,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        reply_to_id: replyToId,
        reply_preview: quotedTarget
          ? {
              msg_id: quotedTarget.msg_id,
              sender_uid: quotedTarget.sender_uid,
              sender_name: quotedTarget.sender_name,
              msg_type: quotedTarget.msg_type,
              summary:
                quotedTarget.status === "recalled"
                  ? "原消息已撤回"
                  : quotedTarget.msg_type === "file"
                    ? `[文件] ${quotedTarget.content}`
                    : quotedTarget.content,
              image_path: null,
              file_name: null,
              is_recalled: quotedTarget.status === "recalled",
              is_deleted: false,
            }
          : null,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [convId]: [...(prev[convId] ?? []), msg],
      }));
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === convId
                  ? { ...c, last_msg_preview: text, last_msg_at: msg.created_at }
                  : c,
              ),
            }
          : prev,
      );
      return true;
    }
    try {
      if (convId === "self") {
        await limesApi.sendSelfNote(text, replyToId);
      } else if (convId.startsWith("dm:")) {
        const uid = convId.slice(3);
        const rep = await limesApi.sendDmMessage(uid, text, replyToId);
        if (rep.offline_notice) {
          setOfflineNoticesByUser((prev) => ({
            ...prev,
            [uid]: rep.offline_notice!,
          }));
        }
      } else if (convId.startsWith("grp:")) {
        const gid = convId.slice(4);
        await limesApi.sendGroupMessage(gid, text, replyToId, [], false);
      }
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
      return true;
    } catch (err) {
      notify(`发送消息失败：${String(err)}`, "error");
      return false;
    }
  };

  const handleSendFiles = async (convId: string, paths: string[]) => {
    await runWithGuard(`send-files:${convId}`, async () => {
      try {
        const count = await limesApi.sendFilesToConversation(convId, paths);
        notify(`已将 ${count} 项加入发送队列`);
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送文件失败：${String(err)}`, "error");
      }
    });
  };

  const handleSendPastedImage = async (
    convId: string,
    fileName: string,
    bytes: number[],
  ) => {
    await runWithGuard(`send-image:${convId}`, async () => {
      try {
        await limesApi.sendPastedImage(convId, fileName, bytes);
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送图片失败：${String(err)}`, "error");
      }
    });
  };

  const handleToggleReaction = async (msgId: string, emoji: string) => {
    const selfUid = snapshot?.self_profile.user_id ?? "self";
    if (!isTauriRuntime()) {
      setMessagesByConv((prev) => {
        const next: Record<string, MessageDto[]> = {};
        for (const [cid, list] of Object.entries(prev)) {
          next[cid] = list.map((m) => {
            if (m.msg_id !== msgId) return m;
            const existing = m.reactions.find((r) => r.emoji === emoji);
            if (existing) {
              if (existing.reacted_by_me) {
                const remainingCount = existing.count - 1;
                return {
                  ...m,
                  reactions:
                    remainingCount <= 0
                      ? m.reactions.filter((r) => r.emoji !== emoji)
                      : m.reactions.map((r) =>
                          r.emoji === emoji
                            ? {
                                ...r,
                                count: remainingCount,
                                reacted_by_me: false,
                                reactor_names: r.reactor_names.filter(
                                  (n) => n !== "我",
                                ),
                                reactor_uids: r.reactor_uids.filter(
                                  (u) => u !== selfUid,
                                ),
                              }
                            : r,
                        ),
                };
              }
              return {
                ...m,
                reactions: m.reactions.map((r) =>
                  r.emoji === emoji
                    ? {
                        ...r,
                        count: r.count + 1,
                        reacted_by_me: true,
                        reactor_names: ["我", ...r.reactor_names],
                        reactor_uids: [selfUid, ...r.reactor_uids],
                      }
                    : r,
                ),
              };
            }
            return {
              ...m,
              reactions: [
                ...m.reactions,
                {
                  emoji,
                  count: 1,
                  reacted_by_me: true,
                  reactor_names: ["我"],
                  reactor_uids: [selfUid],
                },
              ],
            };
          });
        }
        return next;
      });
      return;
    }

    try {
      await limesApi.toggleMessageReaction(msgId, emoji);
      if (activeConvIdRef.current) {
        await loadConversationMessages(activeConvIdRef.current, false);
      }
    } catch (err) {
      notify(`表情评论失败：${String(err)}`, "error");
    }
  };

  const handleUploadSticker = async () => {
    if (!isTauriRuntime()) {
      notify("添加自定义表情需在桌面客户端中运行");
      return;
    }
    if (inFlightActionsRef.current.has("upload-sticker")) return;
    inFlightActionsRef.current.add("upload-sticker");
    setUploadingSticker(true);
    try {
      const picked = await limesApi.pickImageFile("选择本地表情图片（PNG/JPG/WebP/GIF）");
      if (!picked) return;
      await limesApi.uploadCustomSticker({ path: picked });
      await refreshCustomStickers();
      notify("已添加到自定义表情库");
    } catch (err) {
      notify(`添加表情失败：${String(err)}`, "error");
    } finally {
      inFlightActionsRef.current.delete("upload-sticker");
      setUploadingSticker(false);
    }
  };

  const handleDeleteSticker = async (stickerId: string) => {
    if (!isTauriRuntime()) return;
    await runWithGuard(`del-sticker:${stickerId}`, async () => {
      try {
        await limesApi.deleteCustomSticker(stickerId);
        setCustomStickers((prev) => prev.filter((s) => s.sticker_id !== stickerId));
        notify("已删除自定义表情");
      } catch (err) {
        notify(`删除表情失败：${String(err)}`, "error");
      }
    });
  };

  const handleReorderStickers = async (orderedIds: string[]) => {
    setCustomStickers((prev) => {
      const byId = new Map(prev.map((s) => [s.sticker_id, s]));
      return orderedIds
        .map((id, idx) => {
          const item = byId.get(id);
          return item ? { ...item, sort_order: idx + 1 } : null;
        })
        .filter((x): x is CustomStickerDto => x !== null);
    });
    if (!isTauriRuntime()) return;
    try {
      await limesApi.reorderCustomStickers(orderedIds);
    } catch (err) {
      notify(`保存排序失败：${String(err)}`, "error");
      await refreshCustomStickers();
    }
  };

  const handleSendSticker = async (
    convId: string,
    sticker: CustomStickerDto,
    replyToId: string | null,
  ): Promise<boolean> => {
    if (!isTauriRuntime()) {
      notify("发送自定义表情需在桌面客户端中运行");
      return false;
    }
    const res = await runWithGuard(
      `send-sticker:${convId}:${sticker.sticker_id}`,
      async () => {
        try {
          const report = await limesApi.sendCustomSticker(
            convId,
            sticker.sticker_id,
            replyToId,
          );
          if (report.offline_notice && convId.startsWith("dm:")) {
            const uid = convId.slice(3);
            setOfflineNoticesByUser((prev) => ({
              ...prev,
              [uid]: report.offline_notice!,
            }));
          }
          await refreshSnapshot();
          await loadConversationMessages(convId, false);
          return true;
        } catch (err) {
          notify(`发送表情失败：${String(err)}`, "error");
          return false;
        }
      },
    );
    return res ?? false;
  };

  const handleSaveMessageAsSticker = async (payload: {
    casHash?: string | null;
    localPath?: string | null;
    name?: string | null;
  }) => {
    if (!isTauriRuntime()) {
      notify("保存到表情库需在桌面客户端中运行");
      return;
    }
    try {
      await limesApi.saveMessageImageAsSticker(payload);
      await refreshCustomStickers();
      notify("已保存到自定义表情库");
    } catch (err) {
      notify(`保存到表情库失败：${String(err)}`, "error");
    }
  };

  // --- Fix-5: Workbench & Collaborative Card Handlers ---

  const handleInsertTextToActiveChat = useCallback(
    (text: string) => {
      const targetConvId =
        activeConvIdRef.current ?? snapshotRef.current?.conversations[0]?.conv_id;
      if (!targetConvId) {
        notify("请先创建或选择一个会话", "error");
        return;
      }
      if (!activeConvIdRef.current) {
        setActiveConvId(targetConvId);
      }
      setPendingInsertText({
        id: insertTextSeqRef.current++,
        text,
      });
      setActiveTab("messages");
      setCompactView("detail");
    },
    [notify],
  );

  const handleSendAckNotice = async (
    convId: string,
    title: string,
    body: string,
    replyToId: string | null,
  ) => {
    if (!isTauriRuntime() && snapshot) {
      const grp = snapshot.groups.find((g) => g.conv_id === convId);
      const targets = grp
        ? grp.members
            .filter((m) => m.user_id !== snapshot.self_profile.user_id)
            .map((m) => ({
              user_id: m.user_id,
              display_name: m.display_name,
              acked_at: null,
            }))
        : [];
      const localMsg: MessageDto = {
        msg_id: `preview-ack-${Date.now()}`,
        conv_id: convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: body,
        extra_json: null,
        sticker: null,
        ack_card: {
          title,
          my_acked: false,
          confirmed_count: 0,
          total_target_count: targets.length,
          confirmed_members: [],
          unconfirmed_members: targets,
        },
        poll_card: null,
        raffle_card: null,
        reply_to_id: replyToId,
        reply_preview: null,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [convId]: [...(prev[convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      await limesApi.sendAckNotice(convId, title, body, replyToId);
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
    } catch (err) {
      notify(`发送确认通知失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleSendPollCard = async (payload: {
    convId: string;
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
    replyToId: string | null;
  }) => {
    if (!isTauriRuntime() && snapshot) {
      const localMsg: MessageDto = {
        msg_id: `preview-poll-${Date.now()}`,
        conv_id: payload.convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: payload.title,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: {
          mode: payload.mode,
          title: payload.title,
          description: payload.description,
          closed: false,
          can_close: true,
          total_participants: 0,
          options: payload.options.map((label, idx) => ({
            id: `opt_${idx + 1}`,
            label,
            vote_count: 0,
            voted_by_me: false,
            voter_names: [],
          })),
          my_vote_option_ids: [],
          jielong_entries: [],
          my_jielong_text: "",
        },
        raffle_card: null,
        reply_to_id: payload.replyToId,
        reply_preview: null,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [payload.convId]: [...(prev[payload.convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      await limesApi.sendPollCard(payload);
      await refreshSnapshot();
      await loadConversationMessages(payload.convId, false);
    } catch (err) {
      notify(`发布卡片失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleConfirmAck = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.ack_card || m.ack_card.my_acked) return m;
          const remaining = m.ack_card.unconfirmed_members.filter(
            (u) => u.user_id !== selfUid,
          );
          return {
            ...m,
            ack_card: {
              ...m.ack_card,
              my_acked: true,
              confirmed_count: m.ack_card.confirmed_count + 1,
              confirmed_members: [
                ...m.ack_card.confirmed_members,
                { user_id: selfUid, display_name: "我", acked_at: Date.now() },
              ],
              unconfirmed_members: remaining,
            },
          };
        }),
      }));
      notify("已回传确认状态");
      return;
    }
    try {
      await limesApi.confirmAckNotice(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`确认失败：${String(err)}`, "error");
    }
  };

  const handleVotePoll = async (msgId: string, optionIds: string[]) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.poll_card) return m;
          const hadVote = m.poll_card.my_vote_option_ids.length > 0;
          const nextHasVote = optionIds.length > 0;
          const delta = (nextHasVote ? 1 : 0) - (hadVote ? 1 : 0);
          const nextOptions = m.poll_card.options.map((opt) => {
            const wasMine = opt.voted_by_me;
            const isMine = optionIds.includes(opt.id);
            const names = opt.voter_names.filter((n) => n !== "我");
            if (isMine) names.push("我");
            return {
              ...opt,
              voted_by_me: isMine,
              vote_count: opt.vote_count + (isMine ? 1 : 0) - (wasMine ? 1 : 0),
              voter_names: names,
            };
          });
          return {
            ...m,
            poll_card: {
              ...m.poll_card,
              my_vote_option_ids: optionIds,
              options: nextOptions,
              total_participants: Math.max(
                0,
                m.poll_card.total_participants + delta,
              ),
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.votePollCard(msgId, optionIds);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`投票失败：${String(err)}`, "error");
    }
  };

  const handleSubmitJielong = async (msgId: string, text: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.poll_card) return m;
          const others = m.poll_card.jielong_entries.filter(
            (e) => e.user_id !== selfUid,
          );
          const nextEntries = text.trim()
            ? [
                ...others,
                {
                  user_id: selfUid,
                  display_name: "我",
                  text: text.trim(),
                  updated_at: Date.now(),
                  is_mine: true,
                },
              ]
            : others;
          return {
            ...m,
            poll_card: {
              ...m.poll_card,
              jielong_entries: nextEntries,
              my_jielong_text: text.trim(),
              total_participants: nextEntries.length,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.submitJielongEntry(msgId, text);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`接龙提交失败：${String(err)}`, "error");
    }
  };

  const handleClosePoll = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) =>
          m.msg_id === msgId && m.poll_card
            ? {
                ...m,
                poll_card: { ...m.poll_card, closed: true, can_close: false },
              }
            : m,
        ),
      }));
      notify("已截止该卡片");
      return;
    }
    try {
      await limesApi.closePollCard(msgId);
      if (cid) await loadConversationMessages(cid, false);
      notify("已截止");
    } catch (err) {
      notify(`截止失败：${String(err)}`, "error");
    }
  };

  const handleSendRaffleCard = async (
    payload: CreateRaffleSubmitPayload & { replyToId?: string | null },
  ) => {
    if (!isTauriRuntime() && snapshot) {
      const now = Date.now();
      const localMsg: MessageDto = {
        msg_id: `preview-raffle-${now}`,
        conv_id: payload.convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: payload.title,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card:
          payload.kind === "signup"
            ? {
                mode: "signup",
                title: payload.title,
                description: payload.description,
                finalized: false,
                finalized_at: 0,
                is_host: true,
                can_finalize: false,
                sub_mode: payload.subMode,
                draw_count: payload.drawCount,
                group_count: payload.groupCount,
                max_participants: payload.maxParticipants,
                joined_by_me: false,
                participants: [],
                winners: [],
                ordered_names: [],
                teams: [],
                combined_seed_short: null,
                signup_verified: false,
                reveal_mode: null,
                pool_total: 0,
                remaining_count: 0,
                drawn_by_me: false,
                my_lot_text: null,
                my_slot_index: null,
                seed_commit_short: null,
                revealed_seed_short: null,
                blind_box_verified: false,
                can_reveal_early: false,
                draws: [],
                unclaimed_lots: [],
              }
            : {
                mode: "blind_box",
                title: payload.title,
                description: payload.description,
                finalized: false,
                finalized_at: 0,
                is_host: true,
                can_finalize: false,
                sub_mode: null,
                draw_count: 0,
                group_count: 0,
                max_participants: null,
                joined_by_me: false,
                participants: [],
                winners: [],
                ordered_names: [],
                teams: [],
                combined_seed_short: null,
                signup_verified: false,
                reveal_mode: payload.revealMode,
                pool_total: payload.pool.length,
                remaining_count: payload.pool.length,
                drawn_by_me: false,
                my_lot_text: null,
                my_slot_index: null,
                seed_commit_short: "9c4a12e8f031",
                revealed_seed_short: null,
                blind_box_verified: false,
                can_reveal_early: true,
                draws: [],
                unclaimed_lots: [],
              },
        reply_to_id: payload.replyToId ?? null,
        reply_preview: null,
        status: "delivered",
        created_at: now,
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [payload.convId]: [...(prev[payload.convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      if (payload.kind === "signup") {
        await limesApi.sendSignupRaffleCard({
          convId: payload.convId,
          title: payload.title,
          description: payload.description,
          subMode: payload.subMode,
          drawCount: payload.drawCount,
          groupCount: payload.groupCount,
          maxParticipants: payload.maxParticipants,
          replyToId: payload.replyToId ?? null,
        });
      } else {
        await limesApi.sendBlindBoxRaffleCard({
          convId: payload.convId,
          title: payload.title,
          description: payload.description,
          pool: payload.pool,
          revealMode: payload.revealMode,
          replyToId: payload.replyToId ?? null,
        });
      }
      await refreshSnapshot();
      await loadConversationMessages(payload.convId, false);
    } catch (err) {
      notify(`发布抓阄卡片失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleJoinSignupRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card || m.raffle_card.joined_by_me) {
            return m;
          }
          const nextParticipants = [
            ...m.raffle_card.participants,
            {
              user_id: selfUid,
              display_name: "我",
              nonce_short: "f2a418d9c03b",
              joined_at: Date.now(),
              is_mine: true,
            },
          ];
          const reachedMax =
            m.raffle_card.max_participants !== null &&
            nextParticipants.length >= m.raffle_card.max_participants;
          const names = nextParticipants.map((p) => p.display_name);
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              joined_by_me: true,
              participants: nextParticipants,
              can_finalize: !reachedMax && m.raffle_card.is_host,
              finalized: reachedMax,
              finalized_at: reachedMax ? Date.now() : 0,
              winners: reachedMax
                ? names.slice(0, Math.max(1, m.raffle_card.draw_count))
                : [],
              ordered_names: reachedMax ? names : [],
              combined_seed_short: reachedMax ? "e319c7b04a52" : null,
              signup_verified: reachedMax,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.joinSignupRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`参与抽签失败：${String(err)}`, "error");
    }
  };

  const handleFinalizeSignupRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card) return m;
          const names = m.raffle_card.participants.map((p) => p.display_name);
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              finalized: true,
              finalized_at: Date.now(),
              can_finalize: false,
              winners: names.slice(0, Math.max(1, m.raffle_card.draw_count)),
              ordered_names: names,
              combined_seed_short: "e319c7b04a52",
              signup_verified: true,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.finalizeSignupRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`开奖失败：${String(err)}`, "error");
    }
  };

  const handleDrawBlindBoxLot = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card || m.raffle_card.drawn_by_me) {
            return m;
          }
          const slot = m.raffle_card.draws.length;
          const lotText =
            m.raffle_card.reveal_mode === "immediate"
              ? `B 区地库巡检（示例签 #${slot + 1}）`
              : null;
          const nextDraws = [
            ...m.raffle_card.draws,
            {
              drawer_uid: selfUid,
              display_name: "我",
              slot_index: slot,
              lot_text: lotText,
              drawn_at: Date.now(),
              is_mine: true,
            },
          ];
          const remaining = Math.max(0, m.raffle_card.pool_total - nextDraws.length);
          const finished = remaining === 0;
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              drawn_by_me: true,
              my_slot_index: slot,
              my_lot_text: lotText ?? (finished ? `签 #${slot + 1}` : null),
              remaining_count: remaining,
              draws: nextDraws,
              finalized: finished,
              revealed_seed_short: finished ? "61d9a2e4b70c" : null,
              blind_box_verified: finished,
              can_reveal_early: !finished && m.raffle_card.can_reveal_early,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.drawBlindBoxLot(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`抽签失败：${String(err)}`, "error");
    }
  };

  const handleRevealBlindBoxRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) =>
          m.msg_id === msgId && m.raffle_card
            ? {
                ...m,
                raffle_card: {
                  ...m.raffle_card,
                  finalized: true,
                  finalized_at: Date.now(),
                  can_reveal_early: false,
                  revealed_seed_short: "61d9a2e4b70c",
                  blind_box_verified: true,
                },
              }
            : m,
        ),
      }));
      return;
    }
    try {
      await limesApi.revealBlindBoxRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`揭晓失败：${String(err)}`, "error");
    }
  };

  const handleOpenGroupReadStatus = async (groupId: string, msgId: string) => {
    const reqId = ++groupReadSeqRef.current;
    if (!isTauriRuntime()) {
      setGroupReadModal({
        loading: false,
        status: {
          group_id: groupId,
          msg_id: msgId,
          read_members: [
            { user_id: "p1", display_name: "张建国", read_at: Date.now() - 300_000 },
          ],
          unread_members: [
            { user_id: "p2", display_name: "陈思雨", read_at: null },
          ],
          read_count: 1,
          unread_count: 1,
          total_target_count: 2,
        },
      });
      return;
    }
    setGroupReadModal({ loading: true, status: null });
    try {
      const status = await limesApi.getGroupMessageReadStatus(groupId, msgId);
      if (reqId !== groupReadSeqRef.current) return;
      setGroupReadModal({ loading: false, status });
    } catch (err) {
      if (reqId !== groupReadSeqRef.current) return;
      setGroupReadModal(null);
      notify(`获取群已读名单失败：${String(err)}`, "error");
    }
  };

  const handleJumpToConversation = useCallback(
    async (convId: string, targetMsgId?: string | null) => {
      const reqId = ++jumpReqSeqRef.current;
      setActiveTab("messages");
      setActiveConvId(convId);
      setCompactView("detail");

      if (!targetMsgId) {
        setHistoryWindowConvId(null);
        setJumpTargetMsgId(null);
        return;
      }

      if (!isTauriRuntime()) {
        setJumpTargetMsgId(targetMsgId);
        return;
      }

      try {
        const res = await limesApi.listMessagesAround(convId, targetMsgId);
        if (
          reqId !== jumpReqSeqRef.current ||
          activeConvIdRef.current !== convId
        ) {
          return;
        }
        if (res.messages.length > 0) {
          setMessagesByConv((prev) => ({ ...prev, [convId]: res.messages }));
          setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: true }));
          setHistoryWindowConvId(convId);
          setJumpTargetMsgId(res.target_msg_id ?? targetMsgId);
        }
      } catch (err) {
        if (reqId !== jumpReqSeqRef.current) return;
        notify(`定位消息失败：${String(err)}`, "error");
      }
    },
    [notify],
  );

  const handleJumpToDate = useCallback(
    async (convId: string, year: number, month: number, day: number) => {
      const reqId = ++jumpReqSeqRef.current;
      if (!isTauriRuntime()) {
        const list = messagesByConv[convId] ?? [];
        const match = list.find((m) => {
          const dt = new Date(m.created_at);
          return (
            dt.getFullYear() === year &&
            dt.getMonth() + 1 === month &&
            dt.getDate() === day
          );
        });
        if (match) {
          setJumpTargetMsgId(match.msg_id);
        } else {
          notify("当天没有聊天记录");
        }
        return;
      }
      try {
        const res = await limesApi.jumpToDate(convId, year, month, day);
        if (
          reqId !== jumpReqSeqRef.current ||
          activeConvIdRef.current !== convId
        ) {
          return;
        }
        if (!res.target_msg_id || res.messages.length === 0) {
          notify("当天没有聊天记录");
          return;
        }
        setMessagesByConv((prev) => ({ ...prev, [convId]: res.messages }));
        setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: true }));
        setHistoryWindowConvId(convId);
        setJumpTargetMsgId(res.target_msg_id);
        notify(
          `已跳转至 ${year}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")} 首条消息`,
        );
      } catch (err) {
        if (reqId !== jumpReqSeqRef.current) return;
        notify(`按日期跳转失败：${String(err)}`, "error");
      }
    },
    [messagesByConv, notify],
  );

  const handleReturnToLatest = useCallback(
    async (convId: string) => {
      setHistoryWindowConvId(null);
      setJumpTargetMsgId(null);
      await loadConversationMessages(convId, true, {
        allowDuringHistoryWindow: true,
      });
    },
    [loadConversationMessages],
  );

  const handleClickLockRail = useCallback(() => {
    const snap = snapshotRef.current;
    if (!snap) return;
    if (snap.app_lock.enabled) {
      if (isTauriRuntime()) {
        void limesApi
          .lockApp()
          .then(() => refreshSnapshot())
          .catch((err) => notify(`锁屏失败：${String(err)}`, "error"));
      } else {
        setSnapshot((prev) =>
          prev
            ? { ...prev, app_lock: { ...prev.app_lock, locked: true } }
            : prev,
        );
      }
    } else {
      setActiveTab("settings");
      setOpenAppLockOnSettings(true);
    }
  }, [notify, refreshSnapshot]);

  const handleCheckUpdates = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("当前已是最新版本");
      return;
    }
    await runWithGuard("update-check", async () => {
      try {
        const st = await limesApi.checkLanUpdates();
        setUpdateStatus(st);
        if (st.available_update) {
          setDismissedUpdateVersion(null);
          notify(`发现局域网新版本 v${st.available_update.version}`);
        } else {
          notify("未发现更新版本，当前已是最新");
        }
      } catch (err) {
        notify(`检查更新失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  const handleDownloadUpdate = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("获取更新需在桌面客户端中运行");
      return;
    }
    await runWithGuard("update-download", async () => {
      try {
        const st = await limesApi.downloadAvailableUpdate();
        setUpdateStatus(st);
        if (st.download_phase === "ready_to_install") {
          notify("安装包已就绪并通过安全校验，可立即重启更新");
        }
      } catch (err) {
        notify(`获取更新失败：${String(err)}`, "error");
        void refreshUpdateStatus();
      }
    });
  }, [notify, refreshUpdateStatus, runWithGuard]);

  const handleCancelUpdateDownload = useCallback(async () => {
    if (!isTauriRuntime()) return;
    await runWithGuard("update-cancel", async () => {
      try {
        const st = await limesApi.cancelUpdateDownload();
        setUpdateStatus(st);
        notify("已暂停获取更新，下次可继续下载");
      } catch (err) {
        notify(`暂停失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  const handleApplyUpdate = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("重启更新需在桌面客户端中运行");
      return;
    }
    await runWithGuard("update-apply", async () => {
      try {
        await limesApi.applyVerifiedUpdate();
      } catch (err) {
        notify(`启动安装程序失败：${String(err)}`, "error");
        void refreshUpdateStatus();
      }
    });
  }, [notify, refreshUpdateStatus, runWithGuard]);

  const handleImportRelease = useCallback(
    async (packagePath: string, manifestPath: string): Promise<boolean> => {
      if (!isTauriRuntime()) {
        notify("导入安装包需在桌面客户端中运行");
        return false;
      }
      const res = await runWithGuard("update-import", async () => {
        try {
          const st = await limesApi.importSignedRelease(packagePath, manifestPath);
          setUpdateStatus(st);
          notify(
            st.shared_release
              ? `v${st.shared_release.version} 已通过安全校验并开启局域网分享`
              : "已通过安全校验并开启分享",
          );
          return true;
        } catch (err) {
          notify(String(err), "error");
          return false;
        }
      });
      return res ?? false;
    },
    [notify, runWithGuard],
  );

  const handleClearSharedRelease = useCallback(async () => {
    if (!isTauriRuntime()) return;
    await runWithGuard("update-clear-share", async () => {
      try {
        const st = await limesApi.clearSharedRelease();
        setUpdateStatus(st);
        notify("已停止局域网安装包分享");
      } catch (err) {
        notify(`停止分享失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  if (loadError) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--lm-canvas-bg)] p-6 text-center">
        <div
          data-tauri-drag-region
          className="fixed top-0 right-0 left-0 flex h-8 items-center justify-end"
        >
          <WindowControls />
        </div>
        <AlertCircle
          size={28}
          strokeWidth={1.75}
          className="mb-3 text-[#D83931] dark:text-[#FF827D]"
        />
        <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
          无法连接到 Rete 本地服务
        </h1>
        <p className="mt-1 min-w-0 max-w-full [overflow-wrap:anywhere] text-xs text-[var(--lm-text-muted)] sm:max-w-md">
          {loadError}
        </p>
        <button
          type="button"
          onClick={() => void refreshSnapshot()}
          className="mt-4 inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
        >
          重试连接
        </button>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center gap-3 bg-[var(--lm-canvas-bg)] text-xs text-[var(--lm-text-muted)]">
        <div
          data-tauri-drag-region
          className="fixed top-0 right-0 left-0 flex h-8 items-center justify-end"
        >
          <WindowControls />
        </div>
        <BrandLogo size="md" />
        <span>正在启动 Rete...</span>
      </div>
    );
  }

  const managedGroup = groupManageState
    ? groupsById.get(groupManageState.groupId) ?? null
    : null;

  const activeUpdateBanner =
    updateStatus?.available_update &&
    dismissedUpdateVersion !== updateStatus.available_update.version
      ? updateStatus.available_update
      : null;

  return (
    <div className="flex h-screen w-screen flex-row overflow-hidden bg-[var(--lm-canvas-bg)] text-[var(--lm-text-primary)]">
      {/* Full-height L1 navigation rail extending to the very top edge */}
      <NavRail
        activeTab={activeTab}
        onSelectTab={handleSelectNavTab}
        selfProfile={snapshot.self_profile}
        unreadTotal={unreadTotal}
        activeTransferCount={activeTransferCount}
        hasUpdateAvailable={Boolean(updateStatus?.available_update)}
        networkStatus={snapshot.network_status}
        onToggleRelay={handleToggleRelay}
        onRefreshDiscovery={handleRefreshDiscovery}
        themeMode={themeMode}
        onCycleTheme={cycleTheme}
        onChangePresence={handleChangePresence}
        onUpdateProfile={handleUpdateProfile}
        onOpenAvatarCrop={() => setAvatarCropOpen(true)}
        onResetAvatar={handleResetAvatar}
        onClickLockPlaceholder={handleClickLockRail}
      />

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {/* Dedicated 32px frameless top caption bar — keeps OS controls outside app content headers */}
        <div
          data-tauri-drag-region
          className="flex h-8 shrink-0 items-center justify-end bg-[var(--lm-sidebar-bg)]"
        >
          <WindowControls />
        </div>

        <div className="flex min-h-0 flex-1 overflow-hidden">

      {activeTab === "messages" ? (
        <>
          {!isCompact || compactView === "list" ? (
            <ConversationSidebar
              fullWidth={isCompact}
              width={effectiveSidebarWidth}
              conversations={snapshot.conversations}
              peersById={peersById}
              activeConvId={activeConvId}
              typingByConv={typingByConv}
              onSelectConversation={(cid) => {
                selectConversation(
                  !isCompact && cid === activeConvId ? null : cid,
                );
              }}
            onTogglePin={(cid, pinned) => {
              if (!isTauriRuntime()) {
                setSnapshot((prev) =>
                  prev
                    ? {
                        ...prev,
                        conversations: prev.conversations.map((c) =>
                          c.conv_id === cid ? { ...c, is_pinned: pinned } : c,
                        ),
                      }
                    : prev,
                );
                return;
              }
              void limesApi
                .setConversationPinned(cid, pinned)
                .then(() => refreshSnapshot())
                .catch((err) => notify(String(err), "error"));
            }}
            onToggleMute={(cid, muted) => {
              if (!isTauriRuntime()) {
                setSnapshot((prev) =>
                  prev
                    ? {
                        ...prev,
                        conversations: prev.conversations.map((c) =>
                          c.conv_id === cid ? { ...c, is_muted: muted } : c,
                        ),
                      }
                    : prev,
                );
                return;
              }
              void limesApi
                .setConversationMuted(cid, muted)
                .then(() => refreshSnapshot())
                .catch((err) => notify(String(err), "error"));
            }}
            onMarkAsRead={(cid) => {
              if (!isTauriRuntime()) {
                setSnapshot((prev) =>
                  prev
                    ? {
                        ...prev,
                        conversations: prev.conversations.map((c) =>
                          c.conv_id === cid ? { ...c, unread_count: 0 } : c,
                        ),
                      }
                    : prev,
                );
                return;
              }
              void (async () => {
                try {
                  const selfUid = snapshot.self_profile.user_id;
                  const recent = await limesApi.listMessages(cid, null, 50);
                  const unreadIncoming = recent
                    .filter(
                      (m) =>
                        m.sender_uid !== selfUid &&
                        m.status !== "recalled" &&
                        m.msg_type !== "system",
                    )
                    .map((m) => m.msg_id);
                  await limesApi.markConversationRead(cid, unreadIncoming);
                  await refreshSnapshot();
                } catch (err) {
                  notify(`标为已读失败：${String(err)}`, "error");
                }
              })();
            }}
            onDeleteConversation={(cid) => {
              const purgeConvState = () => {
                setMessagesByConv((prev) => {
                  if (!(cid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[cid];
                  return copy;
                });
                setDraftsByConv((prev) => {
                  if (!(cid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[cid];
                  return copy;
                });
                setHasMoreOlderByConv((prev) => {
                  if (!(cid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[cid];
                  return copy;
                });
                setLoadingOlderByConv((prev) => {
                  if (!(cid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[cid];
                  return copy;
                });
                markedReadIdsRef.current.delete(cid);
                draftLocalEditAtRef.current.delete(cid);
                if (historyWindowConvIdRef.current === cid) {
                  setHistoryWindowConvId(null);
                  setJumpTargetMsgId(null);
                }
                if (activeConvIdRef.current === cid) {
                  setActiveConvId(null);
                  setCompactView("list");
                }
              };
              if (!isTauriRuntime()) {
                setSnapshot((prev) =>
                  prev
                    ? {
                        ...prev,
                        conversations: prev.conversations.filter(
                          (c) => c.conv_id !== cid,
                        ),
                      }
                    : prev,
                );
                purgeConvState();
                return;
              }
              void limesApi
                .deleteConversation(cid)
                .then(() => {
                  purgeConvState();
                  return refreshSnapshot();
                })
                .catch((err) => notify(String(err), "error"));
            }}
            onOpenCreateGroup={() => setCreateGroupOpen(true)}
            onOpenBroadcast={() => setBroadcastOpen(true)}
            onOpenGlobalSearch={() =>
              setSearchModalState({ scope: "all", tab: "all" })
            }
            />
          ) : null}

          {!isCompact ? (
            <SidebarResizeHandle
              width={effectiveSidebarWidth}
              onResize={setSidebarWidth}
              onCommit={persistSidebarWidth}
              onReset={() => persistSidebarWidth(DEFAULT_SIDEBAR_WIDTH)}
            />
          ) : null}

          {!isCompact || compactView === "detail" ? (
            <ChatPane
              conversation={activeConversation}
              peer={activePeer}
              peersById={peersById}
              group={activeGroup}
              selfUserId={snapshot.self_profile.user_id}
              selfAvatarHash={snapshot.self_profile.avatar_hash}
              messages={activeConvId ? messagesByConv[activeConvId] ?? [] : []}
              draft={activeConvId ? draftsByConv[activeConvId] : undefined}
              liveProgress={liveProgress}
              offlineNoticeOverride={
                activePeer ? offlineNoticesByUser[activePeer.user_id] ?? null : null
              }
              typingUsers={
                activeConvId
                  ? (typingByConv[activeConvId] ?? EMPTY_TYPING_USERS)
                  : EMPTY_TYPING_USERS
              }
              sendMode={sendMode}
              isDark={isDark}
              fontSize={appSettings.font_size}
              fontFamily={appSettings.font_family}
              globalWallpaper={appSettings.chat_wallpaper}
              convWallpaperOverride={
                activeConvId
                  ? (appSettings.conv_wallpapers[activeConvId] ?? null)
                  : null
              }
              wallpaperOpacity={appSettings.wallpaper_opacity}
              wallpaperBlur={appSettings.wallpaper_blur}
              wallpaperDarkDim={appSettings.wallpaper_dark_dim}
              emptyStateQuote={appSettings.empty_state_quote}
              onUpdateConvWallpaper={handleUpdateConvWallpaper}
              hasMoreOlder={
                activeConvId ? (hasMoreOlderByConv[activeConvId] ?? false) : false
              }
              loadingOlder={
                activeConvId ? (loadingOlderByConv[activeConvId] ?? false) : false
              }
              onLoadOlderMessages={loadOlderMessages}
              showBackButton={isCompact}
              onBack={() => setCompactView("list")}
              onSendText={handleSendText}
              onSendAckNotice={handleSendAckNotice}
              onSendPollCard={handleSendPollCard}
              onConfirmAck={handleConfirmAck}
              onVotePoll={handleVotePoll}
              onSubmitJielong={handleSubmitJielong}
              onClosePoll={handleClosePoll}
              onSendRaffleCard={handleSendRaffleCard}
              onJoinSignupRaffle={handleJoinSignupRaffle}
              onFinalizeSignupRaffle={handleFinalizeSignupRaffle}
              onDrawBlindBoxLot={handleDrawBlindBoxLot}
              onRevealBlindBoxRaffle={handleRevealBlindBoxRaffle}
              quickPhrases={quickPhrases}
              onUseQuickPhrase={(phraseId) => {
                if (!isTauriRuntime()) {
                  setQuickPhrases((prev) =>
                    prev.map((p) =>
                      p.phrase_id === phraseId
                        ? { ...p, use_count: p.use_count + 1 }
                        : p,
                    ),
                  );
                  return;
                }
                void limesApi
                  .useQuickPhrase(phraseId)
                  .then(() => refreshQuickPhrases())
                  .catch(() => {});
              }}
              onOpenManagePhrases={() => {
                setWorkbenchSection("phrases");
                setActiveTab("tools");
              }}
              pendingInsertText={pendingInsertText}
              onConsumePendingInsert={() => setPendingInsertText(null)}
            onSendFiles={handleSendFiles}
            onSendPastedImage={handleSendPastedImage}
            customStickers={customStickers}
            uploadingSticker={uploadingSticker}
            onSendSticker={handleSendSticker}
            onUploadSticker={handleUploadSticker}
            onDeleteSticker={handleDeleteSticker}
            onReorderStickers={handleReorderStickers}
            onSaveMessageAsSticker={handleSaveMessageAsSticker}
            onToggleReaction={handleToggleReaction}
            onRetryMessage={async (msgId) => {
              try {
                await limesApi.retryMessage(msgId);
                notify("已重新尝试发送");
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`重发失败：${String(err)}`, "error");
              }
            }}
            onRecallMessage={async (msgId) => {
              if (!isTauriRuntime() && activeConvId) {
                setMessagesByConv((prev) => ({
                  ...prev,
                  [activeConvId]: (prev[activeConvId] ?? []).map((m) =>
                    m.msg_id === msgId ? { ...m, status: "recalled" } : m,
                  ),
                }));
                return;
              }
              try {
                await limesApi.recallMessage(msgId);
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`撤回失败：${String(err)}`, "error");
              }
            }}
            onDeleteMessage={async (msgId) => {
              if (!isTauriRuntime() && activeConvId) {
                setMessagesByConv((prev) => ({
                  ...prev,
                  [activeConvId]: (prev[activeConvId] ?? []).filter(
                    (m) => m.msg_id !== msgId,
                  ),
                }));
                return;
              }
              try {
                await limesApi.deleteMessage(msgId);
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`删除失败：${String(err)}`, "error");
              }
            }}
            onOpenForward={(msg) => setForwardMsg(msg)}
            onOpenGroupReadStatus={(gid, mid) =>
              void handleOpenGroupReadStatus(gid, mid)
            }
            onOpenGroupManage={(tab) => {
              if (activeGroup) {
                setGroupManageState({ groupId: activeGroup.group_id, tab });
              }
            }}
            onOpenChatSearch={(initialTab = "all") =>
              setSearchModalState({
                scope: activeConvId ? "current" : "all",
                tab: initialTab,
              })
            }
            jumpTargetMsgId={jumpTargetMsgId}
            isHistoryWindow={historyWindowConvId === activeConvId && activeConvId !== null}
            onConsumeJumpTarget={() => setJumpTargetMsgId(null)}
            onJumpToMessageAround={(cid, mid) => handleJumpToConversation(cid, mid)}
            onReturnToLatest={handleReturnToLatest}
            promptedTransferIds={promptedTransferIds}
            dismissedTransferIds={dismissedTransferIds}
            onAcceptTransfer={async (tid, customPath) => {
              try {
                await limesApi.acceptPendingTransfer(tid, customPath);
                notify("已开始下载文件");
                await refreshSnapshot();
              } catch (err) {
                notify(`接收失败：${String(err)}`, "error");
              }
            }}
            onRejectTransfer={async (tid) => {
              try {
                await limesApi.rejectPendingTransfer(tid);
                notify("已拒收文件");
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`拒收失败：${String(err)}`, "error");
              }
            }}
            onCancelTransfer={async (tid) => {
              await runWithGuard(`cancel-transfer:${tid}`, async () => {
                try {
                  await limesApi.cancelTransfer(tid);
                  progressBufferRef.current.delete(tid);
                  setLiveProgress((prev) => {
                    if (!(tid in prev)) return prev;
                    const copy = { ...prev };
                    delete copy[tid];
                    return copy;
                  });
                  notify("已取消传输");
                  await refreshSnapshot();
                } catch (err) {
                  notify(`取消失败：${String(err)}`, "error");
                }
              });
            }}
            onRevealFile={handleRevealFile}
            onOpenFile={handleOpenFile}
            onStartScreenshot={(hideMain) => {
              if (!isTauriRuntime()) {
                notify("屏幕截图需在 Windows 桌面客户端中使用");
                return;
              }
              void limesApi.startScreenshot(hideMain).catch((err) => {
                notify(`启动截图失败：${String(err)}`, "error");
              });
            }}
            onSaveDraftLocal={(convId, content, replyId) => {
              draftLocalEditAtRef.current.set(convId, Date.now());
              setDraftsByConv((prev) => {
                const next = { ...prev };
                if (!content.trim() && !replyId) {
                  delete next[convId];
                } else {
                  next[convId] = {
                    conv_id: convId,
                    content,
                    reply_to_id: replyId,
                    updated_at: Date.now(),
                  };
                }
                return next;
              });
              setSnapshot((prev) => {
                if (!prev) return prev;
                return {
                  ...prev,
                  conversations: prev.conversations.map((c) =>
                    c.conv_id === convId
                      ? {
                          ...c,
                          draft_content: content.trim() ? content : null,
                        }
                      : c,
                  ),
                };
              });
            }}
              onNotify={notify}
            />
          ) : null}
        </>
      ) : activeTab === "contacts" ? (
        <>
          {!isCompact || compactView === "list" ? (
            <ContactsSidebar
              fullWidth={isCompact}
              width={effectiveSidebarWidth}
              peers={snapshot.peers}
              selectedUserId={selectedContactId}
              manualIpSelected={manualIpMode}
              onSelectPeer={(uid) => {
                setManualIpMode(false);
                setSelectedContactId(uid);
                if (isCompact) setCompactView("detail");
              }}
              onSelectManualIp={() => {
                setManualIpMode(true);
                if (isCompact) setCompactView("detail");
              }}
              onOpenBroadcast={() => setBroadcastOpen(true)}
              onStartChat={(uid) => {
                void (async () => {
                  if (!isTauriRuntime()) {
                    selectConversation(`dm:${uid}`, { switchToMessages: true });
                    return;
                  }
                  try {
                    const convId = await limesApi.openDmConversation(uid);
                    await refreshSnapshot();
                    selectConversation(convId, { switchToMessages: true });
                  } catch (err) {
                    notify(`打开会话失败：${String(err)}`, "error");
                  }
                })();
              }}
              onToggleBlocked={(uid, blocked) => {
                void (async () => {
                  if (!isTauriRuntime()) {
                    notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
                    return;
                  }
                  try {
                    await limesApi.setPeerBlocked(uid, blocked);
                    await refreshSnapshot();
                    notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
                  } catch (err) {
                    notify(`操作失败：${String(err)}`, "error");
                  }
                })();
              }}
              onRequestRemoveContact={(peer) => setRemoveContactTarget(peer)}
            />
          ) : null}

          {!isCompact ? (
            <SidebarResizeHandle
              width={effectiveSidebarWidth}
              onResize={setSidebarWidth}
              onCommit={persistSidebarWidth}
              onReset={() => persistSidebarWidth(DEFAULT_SIDEBAR_WIDTH)}
            />
          ) : null}

          {!isCompact || compactView === "detail" ? (
            <ContactDetailPane
              peer={
                selectedContactId ? peersById.get(selectedContactId) ?? null : null
              }
              manualIpMode={manualIpMode}
              showBackButton={isCompact}
              onBack={() => setCompactView("list")}
              onStartChat={async (uid) => {
                if (!isTauriRuntime()) {
                  selectConversation(`dm:${uid}`, { switchToMessages: true });
                  return;
                }
                try {
                  const convId = await limesApi.openDmConversation(uid);
                  await refreshSnapshot();
                  selectConversation(convId, { switchToMessages: true });
                } catch (err) {
                  notify(`打开会话失败：${String(err)}`, "error");
                }
              }}
              onSaveRemark={async (uid, remark) => {
                if (!isTauriRuntime()) {
                  notify("备注名已更新");
                  return;
                }
                try {
                  await limesApi.setPeerRemark(uid, remark);
                  await refreshSnapshot();
                  notify("备注名已更新");
                } catch (err) {
                  notify(`保存备注失败：${String(err)}`, "error");
                }
              }}
              onToggleBlocked={async (uid, blocked) => {
                if (!isTauriRuntime()) {
                  notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
                  return;
                }
                try {
                  await limesApi.setPeerBlocked(uid, blocked);
                  await refreshSnapshot();
                  notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
                } catch (err) {
                  notify(`操作失败：${String(err)}`, "error");
                }
              }}
              onRequestRemoveContact={(peer) => setRemoveContactTarget(peer)}
              onRefreshDiscovery={handleRefreshDiscovery}
              onNotify={notify}
            />
          ) : null}
        </>
      ) : activeTab === "transfers" ? (
        <Suspense fallback={null}>
          <TransferCenterPane
          isCompact={isCompact}
          transfers={snapshot.transfers}
          liveProgress={liveProgress}
          promptedTransferIds={promptedTransferIds}
          dismissedTransferIds={dismissedTransferIds}
          onRefreshTransfers={refreshSnapshot}
          onAcceptTransfer={async (tid, customPath) => {
            try {
              await limesApi.acceptPendingTransfer(tid, customPath);
              notify("已开始下载文件");
              await refreshSnapshot();
            } catch (err) {
              notify(`接收失败：${String(err)}`, "error");
            }
          }}
          onRejectTransfer={async (tid) => {
            try {
              await limesApi.rejectPendingTransfer(tid);
              notify("已拒收文件");
              await refreshSnapshot();
            } catch (err) {
              notify(`拒收失败：${String(err)}`, "error");
            }
          }}
          onCancelTransfer={async (tid) => {
            await runWithGuard(`cancel-transfer:${tid}`, async () => {
              try {
                await limesApi.cancelTransfer(tid);
                progressBufferRef.current.delete(tid);
                setLiveProgress((prev) => {
                  if (!(tid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[tid];
                  return copy;
                });
                notify("已取消传输");
                await refreshSnapshot();
              } catch (err) {
                notify(`取消失败：${String(err)}`, "error");
              }
            });
          }}
          onDeleteTransfer={async (tid) => {
            if (!isTauriRuntime()) {
              setSnapshot((prev) =>
                prev
                  ? {
                      ...prev,
                      transfers: prev.transfers.filter(
                        (tr) => tr.transfer_id !== tid,
                      ),
                    }
                  : prev,
              );
              notify("已删除传输记录");
              return;
            }
            try {
              await limesApi.deleteTransferRecord(tid);
              notify("已删除传输记录");
              await refreshSnapshot();
            } catch (err) {
              notify(`删除记录失败：${String(err)}`, "error");
            }
          }}
          onClearTransfers={async (scope: TransferCleanupScope) => {
            if (!isTauriRuntime()) {
              setSnapshot((prev) => {
                if (!prev) return prev;
                const keep = prev.transfers.filter((tr) => {
                  if (scope === "done") return tr.state !== "done";
                  if (scope === "failed_and_canceled") {
                    return tr.state !== "failed" && tr.state !== "canceled";
                  }
                  return (
                    tr.state !== "done" &&
                    tr.state !== "failed" &&
                    tr.state !== "canceled"
                  );
                });
                return { ...prev, transfers: keep };
              });
              notify("已清理传输记录");
              return;
            }
            try {
              const removed = await limesApi.clearTransferRecords(scope);
              notify(
                removed > 0
                  ? `已清理 ${removed} 条传输记录（本地文件未受影响）`
                  : "没有可清理的已结束记录",
              );
              await refreshSnapshot();
            } catch (err) {
              notify(`清理记录失败：${String(err)}`, "error");
            }
          }}
          onJumpToMessage={(convId, msgId) => {
            void handleJumpToConversation(convId, msgId);
          }}
          onRevealFile={handleRevealFile}
          onOpenFile={handleOpenFile}
        />
        </Suspense>
      ) : activeTab === "tools" ? (
        <Suspense fallback={null}>
          <ToolsPane
          isCompact={isCompact}
          activeSection={workbenchSection}
          onChangeSection={setWorkbenchSection}
          selfName={snapshot.self_profile.display_name}
          peers={snapshot.peers}
          groups={snapshot.groups}
          conversations={snapshot.conversations}
          activeConvTitle={activeConversation?.title ?? null}
          clipboardEntries={clipboardEntries}
          clipboardStatus={clipboardStatus}
          quickPhrases={quickPhrases}
          transfers={snapshot.transfers}
          liveProgress={liveProgress}
          shareRefreshSignal={shareRefreshSignal}
          networkStatus={snapshot.network_status}
          onRefreshTransfers={refreshSnapshot}
          onOpenTransferCenter={() => setActiveTab("transfers")}
          onRevealFile={handleRevealFile}
          onOpenFile={handleOpenFile}
          onRefreshClipboard={refreshClipboardHistory}
          onUpdateClipboardStatus={async (patch) => {
            if (!isTauriRuntime()) {
              setClipboardStatus((prev) => ({
                ...prev,
                paused: patch.paused ?? prev.paused,
                ignore_sensitive:
                  patch.ignoreSensitive ?? prev.ignore_sensitive,
              }));
              return;
            }
            try {
              const updated = await limesApi.setClipboardMonitorConfig(patch);
              setClipboardStatus(updated);
            } catch (err) {
              notify(`更新剪贴板设置失败：${String(err)}`, "error");
            }
          }}
          onCopyClipboardEntry={async (entry) => {
            if (!isTauriRuntime()) {
              try {
                await navigator.clipboard.writeText(entry.text_content);
                notify("已复制到剪贴板");
              } catch (err) {
                notify(`复制失败：${String(err)}`, "error");
              }
              return;
            }
            try {
              await limesApi.copyClipboardEntry(entry.entry_id);
              notify("已复制到系统剪贴板");
            } catch (err) {
              notify(`复制失败：${String(err)}`, "error");
            }
          }}
          onInsertTextToChat={handleInsertTextToActiveChat}
          onSendClipboardImageToChat={async (entryId) => {
            const targetConv = activeConvId ?? snapshot.conversations[0]?.conv_id;
            if (!targetConv) {
              notify("请先选择一个会话", "error");
              return;
            }
            await runWithGuard(`send-clip-img:${entryId}`, async () => {
              try {
                await limesApi.sendClipboardImageToConversation(
                  targetConv,
                  entryId,
                );
                selectConversation(targetConv, { switchToMessages: true });
                await refreshSnapshot();
                await loadConversationMessages(targetConv, false);
                notify("已发送剪贴板图片");
              } catch (err) {
                notify(`发送图片失败：${String(err)}`, "error");
              }
            });
          }}
          onToggleClipboardPin={async (entryId, pinned) => {
            if (!isTauriRuntime()) {
              setClipboardEntries((prev) =>
                prev
                  .map((e) =>
                    e.entry_id === entryId ? { ...e, is_pinned: pinned } : e,
                  )
                  .sort(
                    (a, b) =>
                      Number(b.is_pinned) - Number(a.is_pinned) ||
                      b.updated_at - a.updated_at,
                  ),
              );
              return;
            }
            try {
              await limesApi.setClipboardEntryPinned(entryId, pinned);
              await refreshClipboardHistory();
            } catch (err) {
              notify(`置顶操作失败：${String(err)}`, "error");
            }
          }}
          onDeleteClipboardEntry={async (entryId) => {
            if (!isTauriRuntime()) {
              setClipboardEntries((prev) => {
                const next = prev.filter((e) => e.entry_id !== entryId);
                setClipboardStatus((s) => ({ ...s, total_count: next.length }));
                return next;
              });
              return;
            }
            try {
              await limesApi.deleteClipboardEntry(entryId);
              await refreshClipboardHistory();
            } catch (err) {
              notify(`删除失败：${String(err)}`, "error");
            }
          }}
          onClearClipboardHistory={async (keepPinned) => {
            if (!isTauriRuntime()) {
              setClipboardEntries((prev) => {
                const next = keepPinned ? prev.filter((e) => e.is_pinned) : [];
                setClipboardStatus((s) => ({ ...s, total_count: next.length }));
                return next;
              });
              notify("已清空剪贴板历史");
              return;
            }
            try {
              const removed = await limesApi.clearClipboardHistory(keepPinned);
              await refreshClipboardHistory();
              notify(`已清理 ${removed} 条剪贴板记录`);
            } catch (err) {
              notify(`清空失败：${String(err)}`, "error");
            }
          }}
          onSaveQuickPhrase={async (payload) => {
            if (!isTauriRuntime()) {
              const now = Date.now();
              setQuickPhrases((prev) => {
                if (payload.phraseId) {
                  return prev.map((p) =>
                    p.phrase_id === payload.phraseId
                      ? {
                          ...p,
                          category: payload.category,
                          title: payload.title,
                          content: payload.content,
                          updated_at: now,
                        }
                      : p,
                  );
                }
                return [
                  {
                    phrase_id: `preview-qp-${now}`,
                    category: payload.category,
                    title: payload.title,
                    content: payload.content,
                    sort_order: 0,
                    use_count: 0,
                    created_at: now,
                    updated_at: now,
                  },
                  ...prev,
                ];
              });
              notify("短语已保存");
              return;
            }
            try {
              await limesApi.upsertQuickPhrase(payload);
              await refreshQuickPhrases();
              notify("短语已保存");
            } catch (err) {
              notify(`保存短语失败：${String(err)}`, "error");
            }
          }}
          onDeleteQuickPhrase={async (phraseId) => {
            if (!isTauriRuntime()) {
              setQuickPhrases((prev) =>
                prev.filter((p) => p.phrase_id !== phraseId),
              );
              return;
            }
            try {
              await limesApi.deleteQuickPhrase(phraseId);
              await refreshQuickPhrases();
            } catch (err) {
              notify(`删除短语失败：${String(err)}`, "error");
            }
          }}
          onSeedDefaultPhrases={async () => {
            if (!isTauriRuntime()) {
              const now = Date.now();
              setQuickPhrases([
                {
                  phrase_id: `seed-1-${now}`,
                  category: "标准回复",
                  title: "收到核对",
                  content: "已收到，正在核对资料，确认后马上回复您。",
                  sort_order: 1,
                  use_count: 0,
                  created_at: now,
                  updated_at: now,
                },
                {
                  phrase_id: `seed-2-${now}`,
                  category: "工作路径",
                  title: "共享归档目录",
                  content: "\\\\文件服务器\\项目归档\\2026\\终版资料",
                  sort_order: 2,
                  use_count: 0,
                  created_at: now,
                  updated_at: now,
                },
              ]);
              notify("已导入办公示例模板");
              return;
            }
            try {
              const rows = await limesApi.seedDefaultQuickPhrases();
              setQuickPhrases(rows);
              notify("已导入办公示例模板");
            } catch (err) {
              notify(`导入模板失败：${String(err)}`, "error");
            }
          }}
          onUseQuickPhrase={(phrase) => {
            if (isTauriRuntime()) {
              void limesApi
                .useQuickPhrase(phrase.phrase_id)
                .then(() => refreshQuickPhrases())
                .catch(() => {});
            } else {
              setQuickPhrases((prev) =>
                prev.map((p) =>
                  p.phrase_id === phrase.phrase_id
                    ? { ...p, use_count: p.use_count + 1 }
                    : p,
                ),
              );
            }
            handleInsertTextToActiveChat(phrase.content);
          }}
          onSendRaffleResult={async (convId, text) => {
            await handleSendText(convId, text, null);
          }}
          onCreateGroupRaffle={async (payload) => {
            await handleSendRaffleCard(payload);
            selectConversation(payload.convId, { switchToMessages: true });
          }}
          onOpenBroadcast={() => setBroadcastOpen(true)}
          onOpenManualIp={() => {
            setManualIpMode(true);
            setActiveTab("contacts");
            if (isCompact) setCompactView("detail");
          }}
          onOpenNetworkDiagnostic={() => {
            setInitialSettingsCategory("network");
            setActiveTab("settings");
          }}
          onOpenImageOcr={() => {
            if (!isTauriRuntime()) {
              setWorkbenchOcrTarget({
                fileName: "示例文档截图.png",
                localPath: null,
              });
              return;
            }
            void limesApi
              .pickImageFile("选择需要识别文字的图片")
              .then((picked) => {
                if (!picked) return;
                const fileName =
                  picked.split(/[\\/]/).pop() || "本地图片";
                setWorkbenchOcrTarget({
                  fileName,
                  localPath: picked,
                });
              })
              .catch((err) => {
                notify(`选择图片失败：${String(err)}`, "error");
              });
          }}
          onStartScreenshot={(hideMain) => {
            if (!isTauriRuntime()) {
              notify("屏幕截图需在 Windows 桌面客户端中使用");
              return;
            }
            void limesApi.startScreenshot(hideMain).catch((err) => {
              notify(`启动截图失败：${String(err)}`, "error");
            });
          }}
          onPinLocalImage={() => {
            if (!isTauriRuntime()) {
              notify("桌面贴图需在 Windows 桌面客户端中使用");
              return;
            }
            void limesApi
              .pickImageFile("选择需要置顶贴图的图片")
              .then((picked) => {
                if (!picked) return;
                return limesApi
                  .pinImageToScreen({ path: picked })
                  .then(() => {
                    notify("已将图片贴图到桌面（支持拖拽、滚轮缩放、Ctrl+滚轮调透明度）");
                  });
              })
              .catch((err) => {
                notify(`创建贴图失败：${String(err)}`, "error");
              });
          }}
          onNotify={notify}
          clockReport={clockReport}
          clockDriftOffsetMs={clockDriftOffsetMs}
          clockProbing={clockProbing}
          clockCalibrating={clockCalibrating}
          clockManualReference={clockManualReference}
          clockTrustedDeviceIds={clockTrustedDeviceIds}
          onRefreshClockProbe={() => refreshClockProbe({ silent: false })}
          onToggleClockManualRef={handleToggleClockManualRef}
          onToggleClockTrustDevice={handleToggleClockTrustDevice}
          onApplyClockOffset={handleApplyClockOffset}
        />
        </Suspense>
      ) : (
        <Suspense fallback={null}>
          <SettingsPane
          isCompact={isCompact}
          isDark={isDark}
          selfProfile={snapshot.self_profile}
          appLock={snapshot.app_lock}
          appSettings={appSettings}
          conversations={snapshot.conversations}
          themeMode={themeMode}
          sendMode={sendMode}
          networkStatus={snapshot.network_status}
          updateStatus={updateStatus}
          onCheckUpdates={handleCheckUpdates}
          onDownloadUpdate={handleDownloadUpdate}
          onCancelUpdateDownload={handleCancelUpdateDownload}
          onApplyUpdate={handleApplyUpdate}
          onImportRelease={handleImportRelease}
          onClearSharedRelease={handleClearSharedRelease}
          initialCategory={initialSettingsCategory}
          onConsumeInitialCategory={() => setInitialSettingsCategory(null)}
          initialOpenAppLock={openAppLockOnSettings}
          onConsumeInitialOpenAppLock={() => setOpenAppLockOnSettings(false)}
          onSelectTheme={handleSelectTheme}
          onChangeSendMode={handleChangeSendMode}
          onUpdateSettings={handleUpdateSettings}
          onReloadSettings={loadAppSettings}
          onRefreshSnapshot={refreshSnapshot}
          onUpdateProfile={handleUpdateProfile}
          onOpenAvatarCrop={() => setAvatarCropOpen(true)}
          onResetAvatar={handleResetAvatar}
          onToggleRelay={handleToggleRelay}
          onRefreshDiscovery={handleRefreshDiscovery}
          multiDeviceEventTick={multiDeviceEventTick}
          onNotify={notify}
        />
        </Suspense>
      )}
        </div>

        {activeUpdateBanner ? (
          <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border)] bg-[var(--lm-brand-soft)] px-3 py-1.5 text-xs">
            <div className="flex min-w-0 max-w-full flex-1 items-center gap-2">
              <ArrowUpCircle
                size={14}
                strokeWidth={1.75}
                className="shrink-0 text-[var(--lm-brand-text)]"
              />
              <span className="min-w-0 max-w-full [overflow-wrap:anywhere] font-medium text-[var(--lm-text-primary)]">
                {updateStatus?.download_phase === "ready_to_install"
                  ? `新版本 v${activeUpdateBanner.version} 已通过安全校验，可立即更新`
                  : updateStatus?.download_phase === "downloading"
                    ? `正在获取新版本 v${activeUpdateBanner.version}（${
                        updateStatus.total_bytes > 0
                          ? Math.min(
                              100,
                              Math.round(
                                (updateStatus.downloaded_bytes /
                                  updateStatus.total_bytes) *
                                  100,
                              ),
                            )
                          : 0
                      }%）`
                    : `发现新版本 v${activeUpdateBanner.version}`}
              </span>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
              {updateStatus?.download_phase === "ready_to_install" ? (
                <button
                  type="button"
                  onClick={() => void handleApplyUpdate()}
                  className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
                >
                  立即重启更新
                </button>
              ) : updateStatus?.download_phase === "downloading" ||
                updateStatus?.download_phase === "verifying" ? (
                <button
                  type="button"
                  onClick={() => {
                    setInitialSettingsCategory("about");
                    setActiveTab("settings");
                  }}
                  className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-surface-elevated)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-surface)]"
                >
                  查看进度
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => {
                      setInitialSettingsCategory("about");
                      setActiveTab("settings");
                    }}
                    className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-surface)]"
                  >
                    查看详情
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleDownloadUpdate()}
                    className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
                  >
                    获取更新
                  </button>
                </>
              )}
              <button
                type="button"
                onClick={() =>
                  setDismissedUpdateVersion(activeUpdateBanner.version)
                }
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                aria-label="暂时忽略更新提示"
              >
                <X size={13} strokeWidth={1.75} />
              </button>
            </div>
          </div>
        ) : null}
      </div>

      {broadcastOpen ? (
        <BroadcastModal
          peers={snapshot.peers}
          onClose={() => setBroadcastOpen(false)}
          onSent={refreshSnapshot}
          onNotify={notify}
        />
      ) : null}

      {createGroupOpen ? (
        <CreateGroupModal
          peers={snapshot.peers}
          onClose={() => setCreateGroupOpen(false)}
          onCreated={async (grp) => {
            await refreshSnapshot();
            selectConversation(grp.conv_id, { switchToMessages: true });
            notify(`已创建群聊「${grp.name}」`);
          }}
          onNotify={notify}
        />
      ) : null}

      {groupManageState && managedGroup ? (
        <GroupManageModal
          group={managedGroup}
          selfUserId={snapshot.self_profile.user_id}
          peers={snapshot.peers}
          initialTab={groupManageState.tab}
          onClose={() => setGroupManageState(null)}
          onUpdated={async () => {
            await refreshSnapshot();
            if (activeConvId) {
              await loadConversationMessages(activeConvId, false);
            }
          }}
          onNotify={notify}
        />
      ) : null}

      {forwardMsg ? (
        <ForwardModal
          conversations={snapshot.conversations}
          msgId={forwardMsg.msg_id}
          previewText={forwardMsg.content}
          onClose={() => setForwardMsg(null)}
          onForwarded={(count) => {
            notify(`已转发给 ${count} 个会话`);
            void refreshSnapshot();
          }}
          onNotify={notify}
        />
      ) : null}

      {groupReadModal ? (
        <GroupReadStatusModal
          status={groupReadModal.status}
          loading={groupReadModal.loading}
          onClose={() => setGroupReadModal(null)}
        />
      ) : null}

      {searchModalState ? (
        <Suspense fallback={null}>
          <UnifiedSearchModal
            conversations={snapshot.conversations}
            peers={snapshot.peers}
            selfProfile={snapshot.self_profile}
            groups={snapshot.groups}
            messagesByConv={messagesByConv}
            activeConvId={activeConvId}
            initialScope={searchModalState.scope}
            initialTab={searchModalState.tab}
            onJumpToConversation={(cid, mid) => {
              void handleJumpToConversation(cid, mid);
            }}
            onJumpToDate={handleJumpToDate}
            onOpenFile={handleOpenFile}
            onRevealFile={handleRevealFile}
            onNotify={notify}
            onClose={() => setSearchModalState(null)}
          />
        </Suspense>
      ) : null}

      {removeContactTarget ? (
        <RemoveContactModal
          peer={removeContactTarget}
          onConfirm={async (uid, deleteChatHistory) => {
            const dmCid = `dm:${uid}`;
            const clearLocalContactState = () => {
              setSelectedContactId((prev) => (prev === uid ? null : prev));
              if (isCompact) setCompactView("list");
              setOfflineNoticesByUser((prev) => {
                if (!(uid in prev)) return prev;
                const copy = { ...prev };
                delete copy[uid];
                return copy;
              });
              if (deleteChatHistory) {
                setMessagesByConv((prev) => {
                  if (!(dmCid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[dmCid];
                  return copy;
                });
                setDraftsByConv((prev) => {
                  if (!(dmCid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[dmCid];
                  return copy;
                });
                setHasMoreOlderByConv((prev) => {
                  if (!(dmCid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[dmCid];
                  return copy;
                });
                setLoadingOlderByConv((prev) => {
                  if (!(dmCid in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[dmCid];
                  return copy;
                });
                markedReadIdsRef.current.delete(dmCid);
                draftLocalEditAtRef.current.delete(dmCid);
                if (historyWindowConvIdRef.current === dmCid) {
                  setHistoryWindowConvId(null);
                  setJumpTargetMsgId(null);
                }
                if (activeConvIdRef.current === dmCid) {
                  setActiveConvId(null);
                }
              }
            };

            if (!isTauriRuntime()) {
              setSnapshot((prev) =>
                prev
                  ? {
                      ...prev,
                      peers: prev.peers.filter((p) => p.user_id !== uid),
                      conversations: deleteChatHistory
                        ? prev.conversations.filter((c) => c.conv_id !== dmCid)
                        : prev.conversations,
                    }
                  : prev,
              );
              clearLocalContactState();
              notify(
                deleteChatHistory
                  ? "已移除联系人并删除聊天记录"
                  : "已移除联系人",
              );
              return;
            }

            try {
              await limesApi.removeContact(uid, deleteChatHistory);
              clearLocalContactState();
              await refreshSnapshot();
              notify(
                deleteChatHistory
                  ? "已移除联系人并删除聊天记录"
                  : "已移除联系人",
              );
            } catch (err) {
              notify(`移除联系人失败：${String(err)}`, "error");
              throw err;
            }
          }}
          onClose={() => setRemoveContactTarget(null)}
        />
      ) : null}

      {avatarCropOpen ? (
        <AvatarCropModal
          displayName={snapshot.self_profile.display_name}
          onConfirm={handleSaveAvatar}
          onClose={() => setAvatarCropOpen(false)}
          onNotify={notify}
        />
      ) : null}

      <OcrResultModal
        target={workbenchOcrTarget}
        onClose={() => setWorkbenchOcrTarget(null)}
        onInsertToChat={handleInsertTextToActiveChat}
        onNotify={notify}
      />

      {snapshot.app_lock.enabled && snapshot.app_lock.locked ? (
        <AppLockScreen
          displayName={snapshot.self_profile.display_name}
          deviceName={snapshot.self_profile.device_name}
          onUnlocked={async () => {
            await refreshSnapshot();
          }}
          onNotify={notify}
        />
      ) : null}

      {toasts.length > 0 ? (
        <div className="pointer-events-none fixed right-4 bottom-4 left-4 z-50 flex max-w-[calc(100vw-2rem)] flex-col items-end gap-2 sm:left-auto">
          {toasts.map((t) => (
            <div
              key={t.id}
              className={`pointer-events-auto flex w-full min-w-0 max-w-full items-center gap-2 rounded-lg border px-3.5 py-2.5 text-xs font-medium shadow-lg sm:w-auto sm:max-w-sm ${
                t.tone === "error"
                  ? "border-[#F9C6C4] bg-[var(--lm-surface-elevated)] text-[#D83931] dark:border-[#5C2B2C] dark:text-[#FF827D]"
                  : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)]"
              }`}
            >
              {t.tone === "error" ? (
                <AlertCircle size={15} strokeWidth={1.75} className="shrink-0" />
              ) : (
                <CheckCircle2
                  size={15}
                  strokeWidth={1.75}
                  className="shrink-0 text-[var(--lm-brand-text)]"
                />
              )}
              <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{t.message}</span>
              {t.action ? (
                <button
                  type="button"
                  onClick={() => {
                    t.action?.onClick();
                    setToasts((prev) => prev.filter((item) => item.id !== t.id));
                  }}
                  className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
                >
                  {t.action.label}
                </button>
              ) : null}
              <button
                type="button"
                onClick={() =>
                  setToasts((prev) => prev.filter((item) => item.id !== t.id))
                }
                className="shrink-0 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                aria-label="关闭通知"
              >
                <X size={13} strokeWidth={1.75} />
              </button>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

export default App;
