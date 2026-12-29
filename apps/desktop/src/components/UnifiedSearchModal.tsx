import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import {
  Calendar,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  Eye,
  File,
  FileArchive,
  FileSpreadsheet,
  FileText,
  FolderSearch,
  Image as ImageIcon,
  LocateFixed,
  MessageSquare,
  Search,
  Users,
  X,
} from "lucide-react";
import { formatBytes, formatShortTime, peerLabel } from "../lib/format";
import { getCachedThumbnail } from "../lib/imageThumbCache";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  ConversationDto,
  GlobalSearchResultDto,
  GroupDto,
  MediaSenderOptionDto,
  MediaWallItemDto,
  MessageDto,
  PeerDto,
  SelfProfileDto,
} from "../types/limes";
import { ImageLightbox, type LightboxImageItem } from "./ImageLightbox";
import { Avatar } from "./ui/Avatar";
import { ContextMenu, type ContextMenuGroup } from "./ui/ContextMenu";
import { LazyThumbImage } from "./ui/LazyThumbImage";

export type UnifiedSearchTab =
  | "all"
  | "images"
  | "files"
  | "date"
  | "peers"
  | "groups";

type FileCategoryFilter = "all" | "doc" | "sheet" | "archive" | "other";

interface DateRangeState {
  startYmd: string; // YYYY-MM-DD
  endYmd: string; // YYYY-MM-DD inclusive
  startMs: number;
  endMsExclusive: number;
}

interface UnifiedSearchModalProps {
  conversations: ConversationDto[];
  peers: PeerDto[];
  selfProfile: SelfProfileDto;
  groups: GroupDto[];
  messagesByConv: Record<string, MessageDto[]>;
  activeConvId: string | null;
  initialScope?: "current" | "all";
  initialTab?: UnifiedSearchTab;
  onJumpToConversation: (convId: string, targetMsgId?: string | null) => void;
  onJumpToDate: (
    convId: string,
    year: number,
    month: number,
    day: number,
  ) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
  onClose: () => void;
}

const WEEKDAYS = ["一", "二", "三", "四", "五", "六", "日"];
const DAY_MS = 86_400_000;

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function toYmd(year: number, month: number, day: number): string {
  return `${year}-${pad2(month)}-${pad2(day)}`;
}

function localDayStartMs(year: number, month: number, day: number): number {
  return new Date(year, month - 1, day, 0, 0, 0, 0).getTime();
}

function buildMonthCells(year: number, month: number): Array<number | null> {
  const firstDow = new Date(year, month - 1, 1).getDay();
  const offset = firstDow === 0 ? 6 : firstDow - 1;
  const daysInMonth = new Date(year, month, 0).getDate();
  const cells: Array<number | null> = [];
  for (let i = 0; i < offset; i += 1) cells.push(null);
  for (let d = 1; d <= daysInMonth; d += 1) cells.push(d);
  while (cells.length % 7 !== 0) cells.push(null);
  return cells;
}

function monthGroupKey(tsMs: number): string {
  const d = new Date(tsMs);
  return `${d.getFullYear()}年${pad2(d.getMonth() + 1)}月`;
}

function classifyFileCategory(fileName: string): FileCategoryFilter {
  const lower = fileName.toLowerCase();
  if (
    /\.(pdf|doc|docx|wps|txt|md|rtf|ppt|pptx|odt|pages|dwg|dxf)$/.test(lower)
  ) {
    return "doc";
  }
  if (/\.(xls|xlsx|csv|et|ods|numbers)$/.test(lower)) {
    return "sheet";
  }
  if (/\.(zip|rar|7z|tar|gz|tgz|bz2|xz)$/.test(lower)) {
    return "archive";
  }
  return "other";
}

function fileCategoryIcon(category: FileCategoryFilter) {
  switch (category) {
    case "doc":
      return FileText;
    case "sheet":
      return FileSpreadsheet;
    case "archive":
      return FileArchive;
    default:
      return File;
  }
}

function fileCategoryBadgeClass(category: FileCategoryFilter): string {
  switch (category) {
    case "doc":
      return "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]";
    case "sheet":
      return "bg-[#E6F7F0] text-[#047857] dark:bg-[#17362A] dark:text-[#3DD69C]";
    case "archive":
      return "bg-[#FFF3E5] text-[#B45309] dark:bg-[#3F2E1A] dark:text-[#FFB156]";
    default:
      return "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]";
  }
}

function highlightText(text: string, query: string) {
  const q = query.trim();
  if (!q) return text;
  const idx = text.toLowerCase().indexOf(q.toLowerCase());
  if (idx < 0) return text;
  const start = Math.max(0, idx - 24);
  const prefix = start > 0 ? "..." : "";
  const slice = text.slice(start, idx + q.length + 60);
  const relIdx = idx - start;
  return (
    <>
      {prefix}
      {slice.slice(0, relIdx)}
      <mark className="rounded bg-[var(--lm-brand-soft)] px-0.5 font-medium text-[var(--lm-brand-text)]">
        {slice.slice(relIdx, relIdx + q.length)}
      </mark>
      {slice.slice(relIdx + q.length)}
    </>
  );
}

/**
 * WeChat-inspired Unified Chat Search + Photo Wall + File Wall + Inline Calendar Modal.
 * Replaces the previously fragmented GlobalSearchModal and ChatDrawer.
 */
export function UnifiedSearchModal({
  conversations,
  peers,
  selfProfile,
  groups,
  messagesByConv,
  activeConvId,
  initialScope,
  initialTab = "all",
  onJumpToConversation,
  onJumpToDate,
  onOpenFile,
  onRevealFile,
  onNotify,
  onClose,
}: UnifiedSearchModalProps) {
  const activeConv = useMemo(
    () => conversations.find((c) => c.conv_id === activeConvId) ?? null,
    [conversations, activeConvId],
  );

  const [scope, setScope] = useState<"current" | "all">(() =>
    initialScope === "current" && activeConvId ? "current" : "all",
  );
  const [tab, setTab] = useState<UnifiedSearchTab>(initialTab);
  const [query, setQuery] = useState("");
  const [dateRange, setDateRange] = useState<DateRangeState | null>(null);

  // Global / text search state
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchResult, setSearchResult] = useState<GlobalSearchResultDto | null>(
    null,
  );

  // Media wall (images & files) state
  const [mediaItems, setMediaItems] = useState<MediaWallItemDto[]>([]);
  const [mediaSenders, setMediaSenders] = useState<MediaSenderOptionDto[]>([]);
  const [mediaHasMore, setMediaHasMore] = useState(false);
  const [mediaLoading, setMediaLoading] = useState(false);
  const [mediaLoadingMore, setMediaLoadingMore] = useState(false);
  const [fileCategory, setFileCategory] = useState<FileCategoryFilter>("all");
  const [selectedSenderUid, setSelectedSenderUid] = useState<string>("");

  // Photo lightbox & right-click menu
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [photoMenu, setPhotoMenu] = useState<{
    item: MediaWallItemDto;
    x: number;
    y: number;
  } | null>(null);

  // Inline calendar state
  const now = useMemo(() => new Date(), []);
  const [calYear, setCalYear] = useState(now.getFullYear());
  const [calMonth, setCalMonth] = useState(now.getMonth() + 1);
  const [activeDays, setActiveDays] = useState<Set<number>>(new Set());
  const [calLoading, setCalLoading] = useState(false);
  const [calMode, setCalMode] = useState<"jump" | "range">("jump");
  const [rangeAnchor, setRangeAnchor] = useState<{
    year: number;
    month: number;
    day: number;
  } | null>(null);
  const [selectedDay, setSelectedDay] = useState<{
    year: number;
    month: number;
    day: number;
  } | null>(null);
  const [dayMessages, setDayMessages] = useState<
    GlobalSearchResultDto["messages"]
  >([]);
  const [dayMessagesLoading, setDayMessagesLoading] = useState(false);
  const [jumpingDay, setJumpingDay] = useState(false);

  const inputRef = useRef<HTMLInputElement>(null);
  const searchSeqRef = useRef(0);
  const mediaSeqRef = useRef(0);
  const calSeqRef = useRef(0);
  const daySeqRef = useRef(0);

  const scopeConvId = scope === "current" ? activeConvId : null;

  useEffect(() => {
    setScope(initialScope === "current" && activeConvId ? "current" : "all");
    setTab(initialTab);
  }, [initialScope, initialTab, activeConvId]);

  const avatarHashByUserId = useMemo(() => {
    const map = new Map<string, string | null>();
    map.set(selfProfile.user_id, selfProfile.avatar_hash);
    for (const p of peers) {
      map.set(p.user_id, p.avatar_hash);
    }
    return map;
  }, [peers, selfProfile]);

  const peersById = useMemo(() => {
    const map = new Map<string, PeerDto>();
    for (const p of peers) map.set(p.user_id, p);
    return map;
  }, [peers]);

  // Switch off global-only tabs when entering single-conversation scope
  const handleChangeScope = (nextScope: "current" | "all") => {
    setScope(nextScope);
    setSelectedSenderUid("");
    setSelectedDay(null);
    setDayMessages([]);
    if (nextScope === "current" && (tab === "peers" || tab === "groups")) {
      setTab("all");
    }
  };

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || photoMenu !== null) return;
      if (lightboxIndex !== null) {
        setLightboxIndex(null);
      } else {
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [lightboxIndex, photoMenu, onClose]);

  // Helper: Browser preview fallback for media items
  const buildPreviewMedia = useCallback(
    (
      kind: "images" | "files",
      kw: string,
      senderFilter: string,
      range: DateRangeState | null,
    ): { items: MediaWallItemDto[]; senders: MediaSenderOptionDto[] } => {
      const lower = kw.trim().toLowerCase();
      const senderMap = new Map<string, string>();
      const out: MediaWallItemDto[] = [];
      for (const [cid, list] of Object.entries(messagesByConv)) {
        if (scopeConvId && cid !== scopeConvId) continue;
        const convTitle =
          conversations.find((c) => c.conv_id === cid)?.title ?? cid;
        for (const m of list) {
          if (m.status === "recalled") continue;
          for (const ft of m.transfers) {
            senderMap.set(m.sender_uid, m.sender_name);
            const isImg = ft.is_image || m.msg_type === "image";
            if (kind === "images" && !isImg) continue;
            if (kind === "files" && isImg) continue;
            if (senderFilter && m.sender_uid !== senderFilter) continue;
            if (range && (m.created_at < range.startMs || m.created_at >= range.endMsExclusive)) {
              continue;
            }
            if (
              lower &&
              !ft.file_name.toLowerCase().includes(lower) &&
              !ft.rel_path.toLowerCase().includes(lower)
            ) {
              continue;
            }
            out.push({
              transfer_id: ft.transfer_id,
              msg_id: ft.msg_id,
              conv_id: cid,
              conv_title: convTitle,
              direction: ft.direction,
              sender_uid: m.sender_uid,
              sender_name: m.sender_name,
              file_name: ft.file_name,
              rel_path: ft.rel_path,
              total_size: ft.total_size,
              local_path: ft.local_path,
              state: ft.state,
              is_image: isImg,
              created_at: m.created_at,
            });
          }
        }
      }
      out.sort((a, b) => b.created_at - a.created_at);
      const senders = Array.from(senderMap.entries()).map(
        ([user_id, display_name]) => ({ user_id, display_name }),
      );
      return { items: out, senders };
    },
    [conversations, messagesByConv, scopeConvId],
  );

  // 1) Fetch unified search results when on `all` | `peers` | `groups`
  useEffect(() => {
    if (tab !== "all" && tab !== "peers" && tab !== "groups") return;
    const trimmed = query.trim();
    if (!trimmed && !dateRange) {
      setSearchResult(null);
      setSearchLoading(false);
      return;
    }

    const timer = window.setTimeout(() => {
      if (!isTauriRuntime()) {
        const q = trimmed.toLowerCase();
        const matchedPeers =
          scopeConvId || !q
            ? []
            : peers
                .filter(
                  (p) =>
                    !p.is_self &&
                    !p.is_blocked &&
                    (peerLabel(p).toLowerCase().includes(q) ||
                      p.department.toLowerCase().includes(q)),
                )
                .map((p) => ({
                  user_id: p.user_id,
                  conv_id: `dm:${p.user_id}`,
                  display_name: p.display_name,
                  remark: p.remark,
                  department: p.department,
                  avatar_hash: p.avatar_hash,
                  is_online: p.is_online,
                  presence: p.presence,
                }));
        const matchedGroups =
          scopeConvId || !q
            ? []
            : groups
                .filter(
                  (g) =>
                    g.name.toLowerCase().includes(q) ||
                    g.description.toLowerCase().includes(q) ||
                    g.announcement.toLowerCase().includes(q),
                )
                .map((g) => ({
                  group_id: g.group_id,
                  conv_id: g.conv_id,
                  title: g.name,
                  description: g.description,
                  avatar_hash: g.avatar_hash,
                  announcement: g.announcement,
                }));
        const matchedMessages = Object.entries(messagesByConv)
          .filter(([cid]) => !scopeConvId || cid === scopeConvId)
          .flatMap(([cid, list]) =>
            list
              .filter((m) => {
                if (m.status === "recalled") return false;
                if (
                  dateRange &&
                  (m.created_at < dateRange.startMs ||
                    m.created_at >= dateRange.endMsExclusive)
                ) {
                  return false;
                }
                return !q || m.content.toLowerCase().includes(q);
              })
              .map((m) => ({
                msg_id: m.msg_id,
                conv_id: cid,
                conv_title:
                  conversations.find((c) => c.conv_id === cid)?.title ?? cid,
                sender_uid: m.sender_uid,
                sender_name: m.sender_name,
                msg_type: m.msg_type,
                content: m.content,
                created_at: m.created_at,
              })),
          );
        const matchedFiles = Object.entries(messagesByConv)
          .filter(([cid]) => !scopeConvId || cid === scopeConvId)
          .flatMap(([cid, list]) =>
            list.flatMap((m) =>
              m.transfers
                .filter((ft) => {
                  if (
                    dateRange &&
                    (m.created_at < dateRange.startMs ||
                      m.created_at >= dateRange.endMsExclusive)
                  ) {
                    return false;
                  }
                  return !q || ft.file_name.toLowerCase().includes(q);
                })
                .map((ft) => ({
                  transfer_id: ft.transfer_id,
                  msg_id: ft.msg_id,
                  conv_id: cid,
                  conv_title:
                    conversations.find((c) => c.conv_id === cid)?.title ?? cid,
                  sender_uid: m.sender_uid,
                  sender_name: m.sender_name,
                  direction: ft.direction,
                  state: ft.state,
                  file_name: ft.file_name,
                  rel_path: ft.rel_path,
                  total_size: ft.total_size,
                  local_path: ft.local_path,
                  is_image: ft.is_image,
                  created_at: m.created_at,
                })),
            ),
          );
        setSearchResult({
          query: trimmed,
          peers: matchedPeers,
          groups: matchedGroups,
          messages: matchedMessages,
          files: matchedFiles,
        });
        return;
      }

      const seq = ++searchSeqRef.current;
      setSearchLoading(true);
      void limesApi
        .globalSearch(trimmed, scopeConvId, 60, {
          startTsMs: dateRange?.startMs ?? null,
          endTsMsExclusive: dateRange?.endMsExclusive ?? null,
        })
        .then((res) => {
          if (seq !== searchSeqRef.current) return;
          setSearchResult(res);
        })
        .catch((err) => {
          if (seq !== searchSeqRef.current) return;
          setSearchResult(null);
          onNotify(`搜索失败：${String(err)}`, "error");
        })
        .finally(() => {
          if (seq === searchSeqRef.current) setSearchLoading(false);
        });
    }, 150);

    return () => {
      searchSeqRef.current += 1;
      window.clearTimeout(timer);
    };
  }, [
    tab,
    query,
    scopeConvId,
    dateRange,
    peers,
    groups,
    messagesByConv,
    conversations,
    onNotify,
  ]);

  // 2) Fetch media wall (images or files) — works immediately even with empty query!
  useEffect(() => {
    if (tab !== "images" && tab !== "files") return;
    const kind = tab;
    const senderFilter = kind === "files" ? selectedSenderUid : "";
    let active = true;

    const timer = window.setTimeout(() => {
      if (!isTauriRuntime()) {
        const res = buildPreviewMedia(kind, query, senderFilter, dateRange);
        setMediaItems(res.items);
        setMediaSenders(res.senders);
        setMediaHasMore(false);
        return;
      }

      const seq = ++mediaSeqRef.current;
      setMediaLoading(true);
      void limesApi
        .queryMediaWall({
          convId: scopeConvId,
          mediaKind: kind,
          query: query.trim() || null,
          senderUid: senderFilter || null,
          startTsMs: dateRange?.startMs ?? null,
          endTsMsExclusive: dateRange?.endMsExclusive ?? null,
          limit: 60,
          offset: 0,
        })
        .then((res) => {
          if (!active || seq !== mediaSeqRef.current) return;
          setMediaItems(res.items);
          setMediaSenders(res.senders);
          setMediaHasMore(res.has_more);
        })
        .catch((err) => {
          if (!active || seq !== mediaSeqRef.current) return;
          setMediaItems([]);
          setMediaHasMore(false);
          onNotify(`加载媒体列表失败：${String(err)}`, "error");
        })
        .finally(() => {
          if (active && seq === mediaSeqRef.current) setMediaLoading(false);
        });
    }, 120);

    return () => {
      active = false;
      mediaSeqRef.current += 1;
      window.clearTimeout(timer);
    };
  }, [
    tab,
    scopeConvId,
    query,
    selectedSenderUid,
    dateRange,
    buildPreviewMedia,
    onNotify,
  ]);

  const handleLoadMoreMedia = async () => {
    if (tab !== "images" && tab !== "files") return;
    if (!isTauriRuntime() || mediaLoadingMore || !mediaHasMore) return;
    const seq = mediaSeqRef.current;
    setMediaLoadingMore(true);
    try {
      const res = await limesApi.queryMediaWall({
        convId: scopeConvId,
        mediaKind: tab,
        query: query.trim() || null,
        senderUid: tab === "files" ? selectedSenderUid || null : null,
        startTsMs: dateRange?.startMs ?? null,
        endTsMsExclusive: dateRange?.endMsExclusive ?? null,
        limit: 60,
        offset: mediaItems.length,
      });
      if (seq !== mediaSeqRef.current) return;
      setMediaItems((prev) => {
        const seen = new Set(prev.map((i) => i.transfer_id));
        const next = res.items.filter((i) => !seen.has(i.transfer_id));
        return [...prev, ...next];
      });
      setMediaHasMore(res.has_more);
    } catch (err) {
      if (seq === mediaSeqRef.current) {
        onNotify(`加载更多失败：${String(err)}`, "error");
      }
    } finally {
      setMediaLoadingMore(false);
    }
  };

  // 3) Fetch active calendar dates when on `date` tab
  useEffect(() => {
    if (tab !== "date") return;
    if (!isTauriRuntime()) {
      const days = new Set<number>();
      for (const [cid, list] of Object.entries(messagesByConv)) {
        if (scopeConvId && cid !== scopeConvId) continue;
        for (const m of list) {
          const dt = new Date(m.created_at);
          if (dt.getFullYear() === calYear && dt.getMonth() + 1 === calMonth) {
            days.add(dt.getDate());
          }
        }
      }
      setActiveDays(days);
      return;
    }

    let active = true;
    const seq = ++calSeqRef.current;
    setCalLoading(true);
    void limesApi
      .listActiveDatesInMonth(scopeConvId, calYear, calMonth)
      .then((days) => {
        if (active && seq === calSeqRef.current) setActiveDays(new Set(days));
      })
      .catch((err) => {
        if (active && seq === calSeqRef.current) {
          setActiveDays(new Set());
          onNotify(`加载日历活跃日期失败：${String(err)}`, "error");
        }
      })
      .finally(() => {
        if (active && seq === calSeqRef.current) setCalLoading(false);
      });
    return () => {
      active = false;
      calSeqRef.current += 1;
    };
  }, [tab, scopeConvId, calYear, calMonth, messagesByConv, onNotify]);

  // 4) Load preview messages for the selected calendar day (in Date tab)
  useEffect(() => {
    if (tab !== "date" || !selectedDay) return;
    const startMs = localDayStartMs(
      selectedDay.year,
      selectedDay.month,
      selectedDay.day,
    );
    const endMs = startMs + DAY_MS;

    if (!isTauriRuntime()) {
      const hits = Object.entries(messagesByConv)
        .filter(([cid]) => !scopeConvId || cid === scopeConvId)
        .flatMap(([cid, list]) =>
          list
            .filter(
              (m) =>
                m.status !== "recalled" &&
                m.created_at >= startMs &&
                m.created_at < endMs &&
                (!query.trim() ||
                  m.content.toLowerCase().includes(query.trim().toLowerCase())),
            )
            .map((m) => ({
              msg_id: m.msg_id,
              conv_id: cid,
              conv_title:
                conversations.find((c) => c.conv_id === cid)?.title ?? cid,
              sender_uid: m.sender_uid,
              sender_name: m.sender_name,
              msg_type: m.msg_type,
              content: m.content,
              created_at: m.created_at,
            })),
        );
      setDayMessages(hits);
      return;
    }

    let active = true;
    const seq = ++daySeqRef.current;
    setDayMessagesLoading(true);
    void limesApi
      .globalSearch(query.trim(), scopeConvId, 60, {
        startTsMs: startMs,
        endTsMsExclusive: endMs,
      })
      .then((res) => {
        if (active && seq === daySeqRef.current) setDayMessages(res.messages);
      })
      .catch((err) => {
        if (active && seq === daySeqRef.current) {
          setDayMessages([]);
          onNotify(`加载当天消息失败：${String(err)}`, "error");
        }
      })
      .finally(() => {
        if (active && seq === daySeqRef.current) setDayMessagesLoading(false);
      });
    return () => {
      active = false;
      daySeqRef.current += 1;
    };
  }, [tab, selectedDay, scopeConvId, query, messagesByConv, conversations, onNotify]);

  // Derived grouped photos by month
  const groupedPhotos = useMemo(() => {
    if (tab !== "images") return [];
    const groupsMap = new Map<string, MediaWallItemDto[]>();
    for (const item of mediaItems) {
      const key = monthGroupKey(item.created_at);
      const list = groupsMap.get(key) ?? [];
      list.push(item);
      groupsMap.set(key, list);
    }
    return Array.from(groupsMap.entries()).map(([monthLabel, items]) => ({
      monthLabel,
      items,
    }));
  }, [tab, mediaItems]);

  const lightboxItems = useMemo<LightboxImageItem[]>(() => {
    if (tab !== "images") return [];
    return mediaItems
      .filter((i) => i.local_path && (i.state === "done" || i.direction === "send"))
      .map((i) => ({
        id: i.transfer_id,
        fileName: i.file_name,
        localPath: i.local_path,
        src: getCachedThumbnail(i.local_path, 320) ?? undefined,
      }));
  }, [tab, mediaItems]);

  const filteredFiles = useMemo(() => {
    if (tab !== "files") return [];
    if (fileCategory === "all") return mediaItems;
    return mediaItems.filter(
      (i) => classifyFileCategory(i.file_name) === fileCategory,
    );
  }, [tab, mediaItems, fileCategory]);

  const photoContextGroups = useMemo<ContextMenuGroup[]>(() => {
    if (!photoMenu) return [];
    const { item } = photoMenu;
    const primary: ContextMenuGroup["items"] = [
      {
        id: "view",
        label: "查看大图",
        icon: Eye,
        onSelect: () => {
          const idx = lightboxItems.findIndex((i) => i.id === item.transfer_id);
          if (idx >= 0) {
            setLightboxIndex(idx);
          } else if (item.local_path) {
            void onOpenFile(item.local_path);
          }
        },
      },
      {
        id: "locate-msg",
        label: "定位到原消息",
        icon: LocateFixed,
        onSelect: () => {
          onJumpToConversation(item.conv_id, item.msg_id);
          onClose();
        },
      },
    ];
    if (item.local_path && item.state === "done") {
      primary.push({
        id: "reveal",
        label: "在文件夹中显示",
        icon: FolderSearch,
        onSelect: () => void onRevealFile(item.local_path),
      });
    }
    return [{ id: "photo-actions", items: primary }];
  }, [photoMenu, lightboxItems, onOpenFile, onJumpToConversation, onClose, onRevealFile]);

  const monthCells = useMemo(
    () => buildMonthCells(calYear, calMonth),
    [calYear, calMonth],
  );

  const goPrevMonth = () => {
    if (calMonth === 1) {
      setCalYear((y) => y - 1);
      setCalMonth(12);
    } else {
      setCalMonth((m) => m - 1);
    }
  };

  const goNextMonth = () => {
    if (calMonth === 12) {
      setCalYear((y) => y + 1);
      setCalMonth(1);
    } else {
      setCalMonth((m) => m + 1);
    }
  };

  const applyQuickRange = (daysBack: number | "this_month") => {
    const today = new Date();
    const endYear = today.getFullYear();
    const endMonth = today.getMonth() + 1;
    const endDay = today.getDate();
    const endMsExclusive = localDayStartMs(endYear, endMonth, endDay) + DAY_MS;

    let startDate: Date;
    if (daysBack === "this_month") {
      startDate = new Date(endYear, endMonth - 1, 1);
    } else {
      startDate = new Date(endMsExclusive - daysBack * DAY_MS);
    }
    const startYear = startDate.getFullYear();
    const startMonth = startDate.getMonth() + 1;
    const startDay = startDate.getDate();

    setDateRange({
      startYmd: toYmd(startYear, startMonth, startDay),
      endYmd: toYmd(endYear, endMonth, endDay),
      startMs: localDayStartMs(startYear, startMonth, startDay),
      endMsExclusive,
    });
    setRangeAnchor(null);
    setTab("all");
  };

  const handleClickCalendarDay = (day: number) => {
    if (calMode === "range") {
      if (!rangeAnchor) {
        setRangeAnchor({ year: calYear, month: calMonth, day });
        const startMs = localDayStartMs(calYear, calMonth, day);
        setDateRange({
          startYmd: toYmd(calYear, calMonth, day),
          endYmd: toYmd(calYear, calMonth, day),
          startMs,
          endMsExclusive: startMs + DAY_MS,
        });
      } else {
        const aMs = localDayStartMs(
          rangeAnchor.year,
          rangeAnchor.month,
          rangeAnchor.day,
        );
        const bMs = localDayStartMs(calYear, calMonth, day);
        const [startMs, endMs] = aMs <= bMs ? [aMs, bMs] : [bMs, aMs];
        const sDt = new Date(startMs);
        const eDt = new Date(endMs);
        setDateRange({
          startYmd: toYmd(sDt.getFullYear(), sDt.getMonth() + 1, sDt.getDate()),
          endYmd: toYmd(eDt.getFullYear(), eDt.getMonth() + 1, eDt.getDate()),
          startMs,
          endMsExclusive: endMs + DAY_MS,
        });
        setRangeAnchor(null);
      }
      return;
    }

    setSelectedDay({ year: calYear, month: calMonth, day });
  };

  const handleDirectJumpDay = async (year: number, month: number, day: number) => {
    if (!scopeConvId || jumpingDay) return;
    setJumpingDay(true);
    try {
      await onJumpToDate(scopeConvId, year, month, day);
      onClose();
    } catch (err) {
      onNotify(`跳转失败：${String(err)}`, "error");
    } finally {
      setJumpingDay(false);
    }
  };

  const handlePhotoContextMenu = (
    e: ReactMouseEvent<HTMLDivElement>,
    item: MediaWallItemDto,
  ) => {
    e.preventDefault();
    e.stopPropagation();
    setPhotoMenu({ item, x: e.clientX, y: e.clientY });
  };

  const availableTabs = useMemo<
    Array<{ id: UnifiedSearchTab; label: string; icon: typeof Search }>
  >(() => {
    const base: Array<{
      id: UnifiedSearchTab;
      label: string;
      icon: typeof Search;
    }> = [
      { id: "all", label: "全部", icon: MessageSquare },
      { id: "files", label: "文件", icon: FileText },
      { id: "images", label: "图片", icon: ImageIcon },
      { id: "date", label: "日期", icon: Calendar },
    ];
    if (scope === "all") {
      base.push(
        { id: "peers", label: "联系人", icon: Users },
        { id: "groups", label: "群聊", icon: Users },
      );
    }
    return base;
  }, [scope]);

  const headerTitle =
    scope === "current" && activeConv
      ? activeConv.conv_type === "dm"
        ? `与 ${activeConv.title} 的聊天记录`
        : `${activeConv.title} 的聊天记录`
      : "查找聊天记录与文件";

  const placeholderText =
    tab === "images"
      ? "按图片文件名筛选..."
      : tab === "files"
        ? "按文件名或路径筛选..."
        : tab === "date"
          ? "可选：输入关键词与所选日期联合检索..."
          : scope === "current"
            ? `搜索「${activeConv?.title ?? "当前会话"}」中的消息、文件或图片...`
            : "搜索联系人、群聊、聊天记录或文件...";

  const quickConvs = useMemo(() => conversations.slice(0, 8), [conversations]);
  const allNonBlockedPeers = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );

  const isToday = (day: number) =>
    calYear === now.getFullYear() &&
    calMonth === now.getMonth() + 1 &&
    day === now.getDate();

  const isDayInRange = (day: number) => {
    if (!dateRange) return false;
    const ms = localDayStartMs(calYear, calMonth, day);
    return ms >= dateRange.startMs && ms < dateRange.endMsExclusive;
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/45 p-3 pt-8 sm:p-4 sm:pt-12"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={headerTitle}
        className="flex h-[80vh] max-h-[680px] w-full max-w-3xl flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top Modal Title & Scope Toggle */}
        <div className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] px-4">
          <div className="flex min-w-0 items-center gap-2">
            <h2 className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
              {headerTitle}
            </h2>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {activeConv ? (
              <div className="inline-flex items-center gap-0.5 rounded-lg bg-[var(--lm-surface)] p-0.5 text-[11px]">
                <button
                  type="button"
                  onClick={() => handleChangeScope("current")}
                  className={`max-w-32 truncate rounded-md px-2.5 py-1 font-medium transition ${
                    scope === "current"
                      ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                      : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  当前会话
                </button>
                <button
                  type="button"
                  onClick={() => handleChangeScope("all")}
                  className={`rounded-md px-2.5 py-1 font-medium transition ${
                    scope === "all"
                      ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                      : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  全部会话
                </button>
              </div>
            ) : null}

            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="关闭搜索窗口"
            >
              <X size={15} strokeWidth={1.75} />
            </button>
          </div>
        </div>

        {/* Search Input Bar + Active Date Range Chip */}
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-bg)] px-4 py-2.5">
          <Search
            size={15}
            strokeWidth={1.75}
            className="shrink-0 text-[var(--lm-text-muted)]"
          />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={placeholderText}
            className="min-w-[140px] flex-1 bg-transparent text-[13px] text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
          />
          {dateRange ? (
            <span className="inline-flex shrink-0 items-center gap-1 rounded-md bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[11px] font-medium text-[var(--lm-brand-text)] tabular-nums">
              <Calendar size={11} strokeWidth={1.75} />
              {dateRange.startYmd === dateRange.endYmd
                ? dateRange.startYmd
                : `${dateRange.startYmd} ~ ${dateRange.endYmd}`}
              <button
                type="button"
                onClick={() => {
                  setDateRange(null);
                  setRangeAnchor(null);
                }}
                className="ml-0.5 rounded hover:bg-black/10 dark:hover:bg-white/10"
                aria-label="清除日期筛选"
              >
                <X size={11} strokeWidth={2} />
              </button>
            </span>
          ) : null}
          {query ? (
            <button
              type="button"
              onClick={() => setQuery("")}
              className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="清空搜索词"
            >
              <X size={13} strokeWidth={1.75} />
            </button>
          ) : null}
        </div>

        {/* Always-Visible Category Filter Tabs (no keyword required!) */}
        <div className="flex shrink-0 flex-wrap items-center gap-1 border-b border-[var(--lm-border)] px-3 py-2 sm:px-4">
          {availableTabs.map((item) => {
            const Icon = item.icon;
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition ${
                  active
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <Icon size={13} strokeWidth={1.75} />
                {item.label}
              </button>
            );
          })}
        </div>

        {/* Main Content Body */}
        <div className="min-h-0 flex-1 overflow-y-auto p-4">
          {/* ---------------- IMAGES WALL ---------------- */}
          {tab === "images" ? (
            mediaLoading ? (
              <div className="py-16 text-center text-xs text-[var(--lm-text-muted)]">
                正在加载图片...
              </div>
            ) : groupedPhotos.length === 0 ? (
              <div className="flex flex-col items-center justify-center gap-2 py-16 text-center">
                <ImageIcon
                  size={28}
                  strokeWidth={1.5}
                  className="text-[var(--lm-text-muted)] opacity-60"
                />
                <div className="text-xs text-[var(--lm-text-muted)]">
                  {query.trim() || dateRange
                    ? "没有符合当前筛选条件的图片"
                    : scope === "current"
                      ? "当前会话暂无图片记录"
                      : "暂无图片记录"}
                </div>
              </div>
            ) : (
              <div className="space-y-5">
                {groupedPhotos.map((group) => (
                  <section key={group.monthLabel}>
                    <div className="mb-2 flex items-center justify-between text-xs font-medium text-[var(--lm-text-secondary)]">
                      <span className="tabular-nums">{group.monthLabel}</span>
                      <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                        {group.items.length} 张
                      </span>
                    </div>
                    <div className="grid grid-cols-3 gap-2 sm:grid-cols-4 md:grid-cols-5">
                      {group.items.map((item) => (
                        <div
                          key={item.transfer_id}
                          onContextMenu={(e) => handlePhotoContextMenu(e, item)}
                          className="group relative aspect-square overflow-hidden rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)]"
                        >
                          <button
                            type="button"
                            onClick={() => {
                              const lbIdx = lightboxItems.findIndex(
                                (it) => it.id === item.transfer_id,
                              );
                              if (lbIdx >= 0) {
                                setLightboxIndex(lbIdx);
                              } else {
                                onJumpToConversation(item.conv_id, item.msg_id);
                                onClose();
                              }
                            }}
                            title={`${item.file_name} · ${item.sender_name}`}
                            className="block h-full w-full focus:outline-none"
                          >
                            <LazyThumbImage
                              localPath={
                                item.state === "done" || item.direction === "send"
                                  ? item.local_path
                                  : null
                              }
                              alt={item.file_name}
                              maxDim={320}
                              className="h-full w-full"
                              imgClassName="h-full w-full object-cover transition duration-200 group-hover:scale-105"
                            />
                          </button>

                          {/* Bottom hover caption + locate button */}
                          <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center justify-between gap-1 bg-gradient-to-t from-black/70 via-black/35 to-transparent px-1.5 pt-4 pb-1 opacity-0 transition group-hover:opacity-100">
                            <span className="truncate text-[10px] text-white/90">
                              {item.file_name}
                            </span>
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                onJumpToConversation(item.conv_id, item.msg_id);
                                onClose();
                              }}
                              title="定位到原消息"
                              aria-label="定位到原消息"
                              className="pointer-events-auto inline-flex h-5 w-5 shrink-0 items-center justify-center rounded bg-black/55 text-white hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
                            >
                              <LocateFixed size={11} strokeWidth={1.75} />
                            </button>
                          </div>
                        </div>
                      ))}
                    </div>
                  </section>
                ))}

                {mediaHasMore ? (
                  <div className="flex justify-center pt-1">
                    <button
                      type="button"
                      disabled={mediaLoadingMore}
                      onClick={() => void handleLoadMoreMedia()}
                      className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-4 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                    >
                      {mediaLoadingMore ? "加载中..." : "加载更多图片"}
                    </button>
                  </div>
                ) : null}
              </div>
            )
          ) : /* ---------------- FILES WALL ---------------- */
          tab === "files" ? (
            <div className="space-y-3">
              {/* File type pills & sender dropdown */}
              <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                <div className="flex flex-wrap items-center gap-1">
                  {(
                    [
                      { id: "all", label: "全部类型" },
                      { id: "doc", label: "文档" },
                      { id: "sheet", label: "表格" },
                      { id: "archive", label: "压缩包" },
                      { id: "other", label: "其他" },
                    ] as const
                  ).map((cat) => (
                    <button
                      key={cat.id}
                      type="button"
                      onClick={() => setFileCategory(cat.id)}
                      className={`inline-flex h-7 items-center rounded-md px-2.5 text-[11px] font-medium transition ${
                        fileCategory === cat.id
                          ? "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                          : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      }`}
                    >
                      {cat.label}
                    </button>
                  ))}
                </div>

                {mediaSenders.length > 0 || selectedSenderUid ? (
                  <select
                    value={selectedSenderUid}
                    onChange={(e) => setSelectedSenderUid(e.target.value)}
                    aria-label="按发送者筛选"
                    className="h-7 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2 text-[11px] text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                  >
                    <option value="">全部发送者</option>
                    {selectedSenderUid &&
                    !mediaSenders.some((s) => s.user_id === selectedSenderUid) ? (
                      <option value={selectedSenderUid}>已选发送者</option>
                    ) : null}
                    {mediaSenders.map((s) => (
                      <option key={s.user_id} value={s.user_id}>
                        {s.display_name}
                      </option>
                    ))}
                  </select>
                ) : null}
              </div>

              {mediaLoading ? (
                <div className="py-14 text-center text-xs text-[var(--lm-text-muted)]">
                  正在加载文件...
                </div>
              ) : filteredFiles.length === 0 ? (
                <div className="flex flex-col items-center justify-center gap-2 py-14 text-center">
                  <FileText
                    size={28}
                    strokeWidth={1.5}
                    className="text-[var(--lm-text-muted)] opacity-60"
                  />
                  <div className="text-xs text-[var(--lm-text-muted)]">
                    {query.trim() ||
                    selectedSenderUid ||
                    fileCategory !== "all" ||
                    dateRange
                      ? "没有符合当前筛选条件的文件"
                      : scope === "current"
                        ? "当前会话暂无文件记录"
                        : "暂无文件记录"}
                  </div>
                </div>
              ) : (
                <div className="space-y-2">
                  {filteredFiles.map((item) => {
                    const cat = classifyFileCategory(item.file_name);
                    const Icon = fileCategoryIcon(cat);
                    const canOpenLocal = Boolean(
                      item.local_path &&
                        (item.state === "done" || item.direction === "send"),
                    );
                    return (
                      <div
                        key={item.transfer_id}
                        className="flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-3 py-2.5 transition hover:border-[var(--lm-brand)]/40"
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2.5">
                          <span
                            className={`inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${fileCategoryBadgeClass(cat)}`}
                          >
                            <Icon size={17} strokeWidth={1.75} />
                          </span>
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                              {highlightText(item.file_name, query)}
                            </div>
                            <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                              <span>{formatBytes(item.total_size)}</span>
                              <span>·</span>
                              <span className="truncate">{item.sender_name}</span>
                              {scope === "all" ? (
                                <>
                                  <span>·</span>
                                  <span className="truncate">
                                    {item.conv_title}
                                  </span>
                                </>
                              ) : null}
                              <span>·</span>
                              <span>{formatShortTime(item.created_at)}</span>
                            </div>
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1">
                          {canOpenLocal ? (
                            <>
                              <button
                                type="button"
                                onClick={() => void onOpenFile(item.local_path)}
                                className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                              >
                                <ExternalLink size={12} strokeWidth={1.75} />
                                打开
                              </button>
                              <button
                                type="button"
                                onClick={() => void onRevealFile(item.local_path)}
                                className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                              >
                                <FolderSearch size={12} strokeWidth={1.75} />
                                定位文件夹
                              </button>
                            </>
                          ) : null}
                          <button
                            type="button"
                            onClick={() => {
                              onJumpToConversation(item.conv_id, item.msg_id);
                              onClose();
                            }}
                            className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand-soft)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
                          >
                            <LocateFixed size={12} strokeWidth={1.75} />
                            跳转消息
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {!mediaLoading && mediaHasMore ? (
                <div className="flex justify-center pt-1">
                  <button
                    type="button"
                    disabled={mediaLoadingMore}
                    onClick={() => void handleLoadMoreMedia()}
                    className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-4 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                  >
                    {mediaLoadingMore ? "加载中..." : "加载更多文件"}
                  </button>
                </div>
              ) : null}
            </div>
          ) : /* ---------------- INLINE CALENDAR & DATE RANGE ---------------- */
          tab === "date" ? (
            <div className="grid grid-cols-1 gap-4 md:grid-cols-[290px_1fr]">
              {/* Left: Compact Month Calendar + Quick Presets */}
              <div className="space-y-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="inline-flex rounded-md bg-[var(--lm-surface)] p-0.5 text-[11px]">
                    <button
                      type="button"
                      onClick={() => {
                        setCalMode("jump");
                        setRangeAnchor(null);
                      }}
                      className={`rounded px-2 py-0.5 font-medium transition ${
                        calMode === "jump"
                          ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                          : "text-[var(--lm-text-secondary)]"
                      }`}
                    >
                      按单日查看
                    </button>
                    <button
                      type="button"
                      onClick={() => setCalMode("range")}
                      className={`rounded px-2 py-0.5 font-medium transition ${
                        calMode === "range"
                          ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                          : "text-[var(--lm-text-secondary)]"
                      }`}
                    >
                      按日期区间
                    </button>
                  </div>
                </div>

                <div className="flex items-center justify-between">
                  <button
                    type="button"
                    onClick={goPrevMonth}
                    className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    aria-label="上个月"
                  >
                    <ChevronLeft size={15} strokeWidth={1.75} />
                  </button>
                  <div className="text-xs font-semibold text-[var(--lm-text-primary)] tabular-nums">
                    {calYear} 年 {pad2(calMonth)} 月
                  </div>
                  <button
                    type="button"
                    onClick={goNextMonth}
                    className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    aria-label="下个月"
                  >
                    <ChevronRight size={15} strokeWidth={1.75} />
                  </button>
                </div>

                <div className="grid grid-cols-7 gap-1 text-center text-[11px] font-medium text-[var(--lm-text-muted)]">
                  {WEEKDAYS.map((w) => (
                    <div key={w} className="py-0.5">
                      {w}
                    </div>
                  ))}
                </div>

                <div className="grid grid-cols-7 gap-1">
                  {monthCells.map((day, idx) => {
                    if (day === null) {
                      return <div key={`empty-${idx}`} className="h-8" />;
                    }
                    const hasMsg = activeDays.has(day);
                    const today = isToday(day);
                    const inRange = calMode === "range" && isDayInRange(day);
                    const isPicked =
                      calMode === "jump" &&
                      selectedDay?.year === calYear &&
                      selectedDay?.month === calMonth &&
                      selectedDay?.day === day;
                    const disabled = calMode === "jump" && !hasMsg;
                    return (
                      <button
                        key={day}
                        type="button"
                        disabled={disabled}
                        onClick={() => handleClickCalendarDay(day)}
                        className={`relative flex h-8 flex-col items-center justify-center rounded-md text-xs tabular-nums transition ${
                          isPicked || inRange
                            ? "bg-[var(--lm-brand)] font-semibold text-[var(--lm-brand-fg)]"
                            : hasMsg
                              ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)] hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
                              : calMode === "range"
                                ? "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)]"
                                : "text-[var(--lm-text-muted)] opacity-45"
                        } ${today && !isPicked && !inRange ? "ring-1 ring-[var(--lm-brand)]" : ""}`}
                      >
                        <span>{day}</span>
                        {hasMsg ? (
                          <span className="h-1 w-1 rounded-full bg-current" />
                        ) : null}
                      </button>
                    );
                  })}
                </div>

                {/* Quick Range Presets */}
                <div className="space-y-1.5 border-t border-[var(--lm-border-subtle)] pt-2.5">
                  <div className="text-[11px] text-[var(--lm-text-muted)]">
                    {calLoading
                      ? "正在加载当月活跃日期..."
                      : calMode === "range"
                        ? rangeAnchor
                          ? "请点击结束日期完成区间选择"
                          : "点选起止日期，可与上方关键词联合检索"
                        : `本月共 ${activeDays.size} 天有聊天记录`}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    <button
                      type="button"
                      onClick={() => applyQuickRange(7)}
                      className="rounded-md bg-[var(--lm-surface)] px-2 py-1 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      近 7 天
                    </button>
                    <button
                      type="button"
                      onClick={() => applyQuickRange(30)}
                      className="rounded-md bg-[var(--lm-surface)] px-2 py-1 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      近 30 天
                    </button>
                    <button
                      type="button"
                      onClick={() => applyQuickRange("this_month")}
                      className="rounded-md bg-[var(--lm-surface)] px-2 py-1 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      本月记录
                    </button>
                  </div>
                </div>
              </div>

              {/* Right: Selected Day Messages & Direct Context Jump */}
              <div className="flex min-w-0 flex-col rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3.5">
                {calMode === "range" ? (
                  <div className="flex flex-1 flex-col items-center justify-center gap-3 py-8 text-center">
                    <Calendar
                      size={26}
                      strokeWidth={1.5}
                      className="text-[var(--lm-brand-text)]"
                    />
                    {dateRange ? (
                      <>
                        <div className="text-xs font-medium text-[var(--lm-text-primary)] tabular-nums">
                          已选范围：{dateRange.startYmd} 至 {dateRange.endYmd}
                        </div>
                        <div className="text-[11px] text-[var(--lm-text-muted)]">
                          可在上方输入关键词，或切换至「全部 / 文件 / 图片」查看该时间段内的记录
                        </div>
                        <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
                          <button
                            type="button"
                            onClick={() => setTab("all")}
                            className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
                          >
                            查看聊天记录
                          </button>
                          <button
                            type="button"
                            onClick={() => setTab("files")}
                            className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)]"
                          >
                            查看文件
                          </button>
                          <button
                            type="button"
                            onClick={() => setTab("images")}
                            className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)]"
                          >
                            查看图片
                          </button>
                        </div>
                      </>
                    ) : (
                      <div className="max-w-xs text-xs text-[var(--lm-text-muted)]">
                        在左侧日历中依次点击开始与结束日期，或选择快捷时间段，即可按日期范围检索消息、文件与图片。
                      </div>
                    )}
                  </div>
                ) : !selectedDay ? (
                  <div className="flex flex-1 flex-col items-center justify-center gap-2 py-10 text-center">
                    <Calendar
                      size={26}
                      strokeWidth={1.5}
                      className="text-[var(--lm-text-muted)] opacity-65"
                    />
                    <div className="text-xs text-[var(--lm-text-muted)]">
                      点击左侧高亮日期查看当天聊天记录并定位消息
                    </div>
                  </div>
                ) : (
                  <div className="flex min-h-0 flex-1 flex-col">
                    <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] pb-2">
                      <span className="text-xs font-semibold text-[var(--lm-text-primary)] tabular-nums">
                        {toYmd(selectedDay.year, selectedDay.month, selectedDay.day)}
                      </span>
                      {scopeConvId ? (
                        <button
                          type="button"
                          disabled={jumpingDay}
                          onClick={() =>
                            void handleDirectJumpDay(
                              selectedDay.year,
                              selectedDay.month,
                              selectedDay.day,
                            )
                          }
                          className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                        >
                          <LocateFixed size={12} strokeWidth={1.75} />
                          {jumpingDay ? "跳转中..." : "跳转至当天消息"}
                        </button>
                      ) : null}
                    </div>

                    {dayMessagesLoading ? (
                      <div className="py-10 text-center text-xs text-[var(--lm-text-muted)]">
                        正在加载当日消息...
                      </div>
                    ) : dayMessages.length === 0 ? (
                      <div className="py-10 text-center text-xs text-[var(--lm-text-muted)]">
                        当日没有匹配的聊天记录
                      </div>
                    ) : (
                      <div className="max-h-72 space-y-1 overflow-y-auto pr-1">
                        {dayMessages.map((m) => (
                          <button
                            key={m.msg_id}
                            type="button"
                            onClick={() => {
                              onJumpToConversation(m.conv_id, m.msg_id);
                              onClose();
                            }}
                            className="flex w-full items-start gap-2 rounded-lg px-2 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                          >
                            <Avatar
                              name={m.sender_name}
                              avatarHash={
                                avatarHashByUserId.get(m.sender_uid) ?? null
                              }
                              size="sm"
                            />
                            <div className="min-w-0 flex-1">
                              <div className="flex items-center justify-between gap-2 text-[11px]">
                                <span className="truncate font-medium text-[var(--lm-text-primary)]">
                                  {scope === "all"
                                    ? `${m.conv_title} · ${m.sender_name}`
                                    : m.sender_name}
                                </span>
                                <span className="shrink-0 text-[var(--lm-text-muted)] tabular-nums">
                                  {formatShortTime(m.created_at)}
                                </span>
                              </div>
                              <div className="mt-0.5 line-clamp-2 text-xs [overflow-wrap:anywhere] text-[var(--lm-text-secondary)]">
                                {highlightText(m.content, query)}
                              </div>
                            </div>
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
          ) : /* ---------------- PEERS TAB (GLOBAL) ---------------- */
          tab === "peers" && !query.trim() ? (
            <div className="space-y-1">
              <div className="mb-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                全部联系人 ({allNonBlockedPeers.length})
              </div>
              {allNonBlockedPeers.length === 0 ? (
                <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
                  暂无局域网联系人
                </div>
              ) : (
                allNonBlockedPeers.map((p) => (
                  <button
                    key={p.user_id}
                    type="button"
                    onClick={() => {
                      onJumpToConversation(`dm:${p.user_id}`, null);
                      onClose();
                    }}
                    className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                  >
                    <Avatar
                      name={peerLabel(p)}
                      avatarHash={p.avatar_hash}
                      size="sm"
                      online={p.is_online}
                      presence={p.presence}
                      showPresenceDot
                    />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                        {peerLabel(p)}
                      </div>
                      {p.department ? (
                        <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                          {p.department}
                        </div>
                      ) : null}
                    </div>
                  </button>
                ))
              )}
            </div>
          ) : /* ---------------- GROUPS TAB (GLOBAL) ---------------- */
          tab === "groups" && !query.trim() ? (
            <div className="space-y-1">
              <div className="mb-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                全部群聊 ({groups.length})
              </div>
              {groups.length === 0 ? (
                <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
                  暂无群聊记录
                </div>
              ) : (
                groups.map((g) => (
                  <button
                    key={g.group_id}
                    type="button"
                    onClick={() => {
                      onJumpToConversation(g.conv_id, null);
                      onClose();
                    }}
                    className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                  >
                    <Avatar
                      name={g.name}
                      avatarHash={g.avatar_hash}
                      size="sm"
                      variant="group"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                        {g.name}
                      </div>
                      <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                        {g.members.length} 名成员
                        {g.description
                          ? ` · ${g.description}`
                          : g.announcement
                            ? ` · ${g.announcement}`
                            : ""}
                      </div>
                    </div>
                  </button>
                ))
              )}
            </div>
          ) : /* ---------------- ALL / KEYWORD SEARCH ---------------- */
          !query.trim() && !dateRange ? (
            scope === "current" ? (
              <div className="space-y-4">
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                  <button
                    type="button"
                    onClick={() => setTab("files")}
                    className="flex items-center gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3.5 text-left transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-surface)]"
                  >
                    <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                      <FileText size={17} strokeWidth={1.75} />
                    </span>
                    <div className="min-w-0">
                      <div className="text-xs font-semibold text-[var(--lm-text-primary)]">
                        按文件浏览
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                        文档、表格、压缩包
                      </div>
                    </div>
                  </button>

                  <button
                    type="button"
                    onClick={() => setTab("images")}
                    className="flex items-center gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3.5 text-left transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-surface)]"
                  >
                    <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[#E6F7F0] text-[#047857] dark:bg-[#17362A] dark:text-[#3DD69C]">
                      <ImageIcon size={17} strokeWidth={1.75} />
                    </span>
                    <div className="min-w-0">
                      <div className="text-xs font-semibold text-[var(--lm-text-primary)]">
                        按图片浏览
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                        按月份分组缩略图墙
                      </div>
                    </div>
                  </button>

                  <button
                    type="button"
                    onClick={() => setTab("date")}
                    className="flex items-center gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3.5 text-left transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-surface)]"
                  >
                    <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[#FFF3E5] text-[#B45309] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
                      <Calendar size={17} strokeWidth={1.75} />
                    </span>
                    <div className="min-w-0">
                      <div className="text-xs font-semibold text-[var(--lm-text-primary)]">
                        按日期查找
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                        日历直达或区间筛选
                      </div>
                    </div>
                  </button>
                </div>

                <div className="py-6 text-center text-xs text-[var(--lm-text-muted)]">
                  输入关键词即可搜索当前会话中的文字记录、文件名与图片名
                </div>
              </div>
            ) : (
              <div className="space-y-4">
                <div>
                  <div className="mb-2 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    最近会话快速直达
                  </div>
                  <div className="space-y-0.5">
                    {quickConvs.map((c) => {
                      const peer = c.peer_user_id
                        ? peersById.get(c.peer_user_id)
                        : null;
                      return (
                        <button
                          key={c.conv_id}
                          type="button"
                          onClick={() => {
                            onJumpToConversation(c.conv_id, null);
                            onClose();
                          }}
                          className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                        >
                          <Avatar
                            name={c.title}
                            avatarHash={peer?.avatar_hash ?? null}
                            size="sm"
                            variant={
                              c.conv_type === "self_chat"
                                ? "self"
                                : c.conv_type === "group"
                                  ? "group"
                                  : "user"
                            }
                          />
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                              {c.title}
                            </div>
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              {c.last_msg_preview || "点击进入会话"}
                            </div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>
            )
          ) : searchLoading ? (
            <div className="py-14 text-center text-xs text-[var(--lm-text-muted)]">
              正在搜索...
            </div>
          ) : !searchResult ||
            ((tab === "peers" && searchResult.peers.length === 0) ||
              (tab === "groups" && searchResult.groups.length === 0) ||
              (tab === "all" &&
                searchResult.peers.length === 0 &&
                searchResult.groups.length === 0 &&
                searchResult.messages.length === 0 &&
                searchResult.files.length === 0)) ? (
            <div className="py-14 text-center text-xs text-[var(--lm-text-muted)]">
              未找到匹配的结果，可尝试更换关键词或放宽日期范围
            </div>
          ) : (
            <div className="space-y-4">
              {/* Peers */}
              {(tab === "all" || tab === "peers") &&
              searchResult.peers.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <Users size={12} strokeWidth={1.75} />
                    联系人 ({searchResult.peers.length})
                  </div>
                  <div className="space-y-0.5">
                    {searchResult.peers.map((p) => (
                      <button
                        key={p.user_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(p.conv_id, null);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar
                          name={p.remark || p.display_name}
                          avatarHash={p.avatar_hash}
                          size="sm"
                          online={p.is_online}
                          presence={p.presence}
                          showPresenceDot
                        />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(p.remark || p.display_name, query)}
                            {p.remark ? (
                              <span className="ml-1.5 font-normal text-[var(--lm-text-muted)]">
                                ({highlightText(p.display_name, query)})
                              </span>
                            ) : null}
                          </div>
                          {p.department ? (
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              {highlightText(p.department, query)}
                            </div>
                          ) : null}
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Groups */}
              {(tab === "all" || tab === "groups") &&
              searchResult.groups.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <Users size={12} strokeWidth={1.75} />
                    群聊 ({searchResult.groups.length})
                  </div>
                  <div className="space-y-0.5">
                    {searchResult.groups.map((g) => (
                      <button
                        key={g.group_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(g.conv_id, null);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar
                          name={g.title}
                          avatarHash={g.avatar_hash}
                          size="sm"
                          variant="group"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(g.title, query)}
                          </div>
                          {g.description ? (
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              {highlightText(g.description, query)}
                            </div>
                          ) : g.announcement ? (
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              群公告：{highlightText(g.announcement, query)}
                            </div>
                          ) : null}
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Messages */}
              {tab === "all" && searchResult.messages.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <MessageSquare size={12} strokeWidth={1.75} />
                    聊天记录 ({searchResult.messages.length})
                  </div>
                  <div className="space-y-0.5">
                    {searchResult.messages.map((m) => (
                      <button
                        key={m.msg_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(m.conv_id, m.msg_id);
                          onClose();
                        }}
                        className="flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar
                          name={m.sender_name}
                          avatarHash={
                            avatarHashByUserId.get(m.sender_uid) ?? null
                          }
                          size="sm"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center justify-between gap-2 text-[11px]">
                            <span className="truncate font-medium text-[var(--lm-text-primary)]">
                              {scope === "all" ? m.conv_title : m.sender_name}
                              {scope === "all" ? (
                                <span className="ml-1.5 font-normal text-[var(--lm-text-muted)]">
                                  · {m.sender_name}
                                </span>
                              ) : null}
                            </span>
                            <span className="shrink-0 text-[var(--lm-text-muted)] tabular-nums">
                              {formatShortTime(m.created_at)}
                            </span>
                          </div>
                          <div className="mt-0.5 line-clamp-2 text-xs text-[var(--lm-text-secondary)]">
                            {highlightText(m.content, query)}
                          </div>
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Files & Images */}
              {tab === "all" && searchResult.files.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <FileText size={12} strokeWidth={1.75} />
                    文件与图片 ({searchResult.files.length})
                  </div>
                  <div className="space-y-0.5">
                    {searchResult.files.map((f) => (
                      <button
                        key={f.transfer_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(f.conv_id, f.msg_id);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                          {f.is_image ? (
                            <ImageIcon size={15} strokeWidth={1.75} />
                          ) : (
                            <FileText size={15} strokeWidth={1.75} />
                          )}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(f.file_name, query)}
                          </div>
                          <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                            {scope === "all" ? (
                              <>
                                <span className="truncate">{f.conv_title}</span>
                                <span>·</span>
                              </>
                            ) : null}
                            <span className="truncate">{f.sender_name}</span>
                            <span>·</span>
                            <span>{formatBytes(f.total_size)}</span>
                            <span>·</span>
                            <span>{formatShortTime(f.created_at)}</span>
                          </div>
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex h-9 shrink-0 items-center justify-between border-t border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 text-[11px] text-[var(--lm-text-muted)]">
          <span className="truncate">
            支持按关键词、文件类型、发送者与日期组合查找
          </span>
          <span className="hidden shrink-0 font-mono sm:inline">
            Ctrl+K / Ctrl+F
          </span>
        </div>
      </div>

      {/* Photo Wall Right-Click Menu */}
      <ContextMenu
        open={photoMenu !== null}
        x={photoMenu?.x ?? 0}
        y={photoMenu?.y ?? 0}
        groups={photoContextGroups}
        onClose={() => setPhotoMenu(null)}
      />

      {/* Full-Res On-Demand Image Lightbox */}
      {lightboxIndex !== null && lightboxItems.length > 0 ? (
        <ImageLightbox
          items={lightboxItems}
          initialIndex={lightboxIndex}
          onClose={() => setLightboxIndex(null)}
          onRevealFile={onRevealFile}
          onNotify={onNotify}
        />
      ) : null}
    </div>
  );
}
