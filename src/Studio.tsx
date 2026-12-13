import { MoreHorizontal, Archive } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import React, { useState, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowRight,
  ArrowUpRight,
  ChevronLeft,
  ChevronRight,
  FolderOpen,
  RefreshCw,
  Check,
  HardDrive,
  ArchiveRestore,
  X,
  Plus,
  ScanLine,
  FileStack,
  FileSearch,
  AppWindow,
  FolderLock,
  Pause,
  Play,
  ArrowLeftRight,
  Search,
  Copy,
  Database,
  MessageSquare,
  Wind,
} from "lucide-react";

export const api = <T = unknown,>(op: string, args: object = {}) =>
  invoke<T>("atlas", { op, args });
type Disk = {
  id: string;
  label: string;
  total: number;
  free: number;
  system: boolean;
};
type Summary = {
  serial?: number;
  disk: string;
  at: number;
  used: number;
  bytes: number;
  count: number;
  skipped: number;
  root: number;
};
type Status = {
  auto?: boolean;
  service?: boolean;
  serviceRunning?: boolean;
  paused?: boolean;
  waiting?: boolean;
  running?: boolean;
  enabled?: boolean;
  disks: Summary[];
  errors: string[];
  battery: boolean;
};
type Settings = {
  theme: string;
  color: string;
  chat: string[];
  manual: string[];
};
type FolderRow = {
  identity?: string;
  reason?: string;
  id: number;
  parent: number;
  path: string;
  size: number;
  used: number;
  count: number;
  own: number;
  ownSize: number;
  app: string;
};
type Tree = {
  order?: string;
  current: FolderRow;
  crumbs: FolderRow[];
  items: FolderRow[];
  count: number;
  leaves: { name: string; size: number; used: number }[];
};
type Category = {
  name: string;
  size: number;
  used: number;
  count: number;
  path?: string;
  source?: string;
};
type Log = {
  series: { day: number; bytes: number; at: number }[];
  days: number;
  rows: { name: string; kind: string; delta: number }[];
};
const key = "qf.studio4";
const names = (s: string) => s.split("\\").filter(Boolean).pop() || s;
const fmt = (n: number) => {
  let b = Math.abs(n),
    i = 0;
  while (b >= 1024 && i < 5) {
    b /= 1024;
    i++;
  }
  return (
    Number(b.toFixed(i ? 2 : 0)) + " " + ["B", "KB", "MB", "GB", "TB", "PB"][i]
  );
};
const time = (n: number) =>
  new Date(n * 1000).toLocaleString("zh-CN", {
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
const num = (n: number) => n.toLocaleString("en-US");
type Notify = (s: string) => void;
type Task = (label: string, run: () => Promise<void>) => Promise<void>;
const colors = [
  "#275aca",
  "#008b82",
  "#7160c7",
  "#337dba",
  "#b46833",
  "#3d6da4",
  "#8670ae",
  "#277f90",
];
const treeCache = new Map<string, Tree>();
const views = new Map<
  string,
  {
    folder: number;
    identity?: string;
    page: number;
    logical: boolean;
    selected?: FolderRow;
    scroll: number;
  }
>();
function useQuery<T>(op: string, args: object, rev: number, enabled = true) {
  const [v, set] = useState<T | undefined>(() =>
    op === "tree" ? (treeCache.get(JSON.stringify(args)) as T) : undefined,
  );
  const [error, fail] = useState("");
  const prior = useRef("");
  const k = JSON.stringify(args);
  useEffect(() => {
    let active = true;
    fail("");
    if (!enabled || (op !== "tree" && prior.current !== op + k)) set(undefined);
    if (op === "tree" && treeCache.has(k)) set(treeCache.get(k) as T);
    prior.current = op + k;
    if (enabled)
      api<T>(op, args)
        .then((x) => {
          if (active) {
            if (op === "tree") {
              treeCache.set(k, x as Tree);
              if (treeCache.size > 24)
                treeCache.delete(treeCache.keys().next().value!);
            }
            set(x);
          }
        })
        .catch((e) => {
          if (active) {
            if (op !== "tree") set(undefined);
            fail(String(e));
          }
        });
    return () => {
      active = false;
    };
  }, [op, k, rev, enabled]);
  return [v, error] as const;
}
function Tabs({
  values,
  index,
  set,
}: {
  values: string[];
  index: number;
  set: (v: number) => void;
}) {
  return (
    <div className="pills switches">
      {values.map((v, i) => (
        <button
          key={v}
          className={index === i ? "current" : ""}
          aria-pressed={index === i}
          title={
            v === "占用空间"
              ? "文件实际使用的磁盘空间"
              : v === "文件大小"
                ? "文件本身的大小，可能与磁盘占用不同"
                : undefined
          }
          onClick={() => set(i)}
        >
          {v}
        </button>
      ))}
    </div>
  );
}
function Empty({ text }: { text: string }) {
  return (
    <div className="empty studioEmpty">
      <Wind />
      <span>{text}</span>
    </div>
  );
}
export function useStudio(protect: string[], say: Notify, warn: Notify) {
  const [pref, update] = useState<Settings>(() => ({
    theme: "系统",
    color: "清风蓝",
    chat: [],
    manual: [],
    ...JSON.parse(localStorage.getItem(key) || "{}"),
  }));
  const [status, change] = useState<Status>({
    disks: [],
    errors: [],
    battery: false,
  });
  const [disk, select] = useState(""),
    [rev, bump] = useState(0),
    [busy, mark] = useState(""),
    [fileTab, mode] = useState(0),
    [area, section] = useState(0),
    [seed, seedPath] = useState("");
  const [askClear, ask] = useState(false);
  const [recent, setRecent] = useState<{ disk: string; days: number }>();
  const [live, changed] = useState(0);
  const filePrefs = useRef<{
    term: string;
    disk: string;
    app: string;
    kind: string;
    days: number;
    order: string;
    min: number;
    messenger: string;
    page: number;
    tab: number;
  }>();
  const current = useRef(false);
  const settings = (p: Settings) => {
    localStorage.setItem(key, JSON.stringify(p));
    update(p);
  };
  const refresh = async () => {
    const r = await api<Status>("status");
    change(r);
    if (r.errors.length) warn(r.errors.join(" "));
    return r;
  };
  const sync = async (disks: string[], mode: string) => {
    if (!disks.length || current.current) return;
    current.current = true;
    if (mode !== "tick") mark(mode);
    try {
      const r = await api<
        { checked: number; full: boolean; watching: boolean }[]
      >("index", {
        disks,
        mode,
        protect,
        chat: pref.chat,
        manual: pref.manual,
      });
      if (r.length) {
        treeCache.clear();
        await refresh();
        if (mode === "tick") changed((n) => n + 1);
        if (mode !== "tick") {
          bump((n) => n + 1);
          say("空间数据已更新");
          if (r.some((x) => !x.watching))
            warn("部分磁盘无法跟踪变化，请手动刷新。");
        }
      }
    } catch (e) {
      await refresh().catch(() => {});
      warn(String(e));
    } finally {
      mark("");
      current.current = false;
    }
  };
  useEffect(() => {
    const m = matchMedia("(prefers-color-scheme: dark)");
    const render = () => {
      document.body.dataset.theme =
        pref.theme === "深色" || (pref.theme === "系统" && m.matches)
          ? "dark"
          : "light";
      document.body.dataset.accent = pref.color;
    };
    render();
    m.addEventListener("change", render);
    return () => m.removeEventListener("change", render);
  }, [pref.theme, pref.color]);
  const policy = JSON.stringify([protect, pref.chat, pref.manual]);
  useEffect(() => {
    let active = true;
    const initialize = async () => {
      await api("config", { protect, chat: pref.chat, manual: pref.manual });
      if (active) await refresh();
    };
    treeCache.clear();
    initialize().catch((e) => warn(String(e)));
    return () => {
      active = false;
    };
  }, [policy]);
  const sources = status.disks.map((x) => x.disk);
  const [panel, showPanel] = useState(false);
  const control = async (mode: string, confirm = false) => {
    try {
      await api("background", { mode, confirm });
      await refresh();
    } catch (e) {
      warn(String(e));
    }
  };
  useEffect(() => {
    const events = listen<string>("space-update", ({ payload }) => {
      void refresh().catch((e) => warn(String(e)));
      if (payload === "data") {
        treeCache.clear();
        changed((n) => n + 1);
      }
    }).catch(() => undefined);
    return () => {
      void events.then((f) => f?.());
    };
  }, []);
  const forget = async () => {
    try {
      await api("forget", { confirm: true });
      treeCache.clear();
      views.clear();
      filePrefs.current = undefined;
      ask(false);
      await refresh();
      select("");
      bump((n) => n + 1);
      say("已清除本地空间数据和空间历史，原文件不受影响");
    } catch (e) {
      warn(String(e));
    }
  };
  return {
    pref,
    settings,
    status,
    busy,
    sources,
    panel,
    showPanel,
    control,
    filePrefs,
    disk,
    select,
    rev,
    refresh,
    sync,
    say,
    warn,
    fileTab,
    mode,
    area,
    section,
    seed,
    seedPath,
    recent,
    setRecent,
    live,
    askClear,
    ask,
    forget,
  };
}
type Lib = ReturnType<typeof useStudio>;
export function IndexProgress() {
  const [v, update] = useState({ text: "正在准备", paused: false });
  useEffect(() => {
    let active = true;
    const id = setInterval(
      () =>
        api<typeof v>("progress")
          .then((x) => {
            if (active) update(x);
          })
          .catch(() => {}),
      420,
    );
    return () => {
      active = false;
      clearInterval(id);
    };
  }, []);
  return (
    <div className="analyzing" role="status">
      <RefreshCw />
      <span>{v.paused ? "统计已暂停" : v.text || "正在准备空间统计"}</span>
      <div className="spacer" />
      <button onClick={() => api("pause", { confirm: !v.paused })}>
        {v.paused ? <Play /> : <Pause />}
        {v.paused ? "继续" : "暂停"}
      </button>
      <button onClick={() => api("stop")}>停止</button>
    </div>
  );
}
function Build({ lib: l, disks }: { lib: Lib; disks: Disk[] }) {
  const [ids, set] = useState<string[]>();
  useEffect(() => set(undefined), [l.sources.join()]);
  const selected =
    ids ?? disks.map((d) => d.id).filter((d) => !l.sources.includes(d));
  return (
    <section className="panel buildBar">
      <Database />
      <div>
        <strong>统计磁盘空间</strong>
        <small>
          {l.status.enabled === false
            ? "自动统计已关闭，可以手动分析。"
            : "插电且空闲时自动分析，也可以现在开始。"}
        </small>
      </div>
      <div className="spacer" />
      {disks.map((d) => (
        <button
          key={d.id}
          className={selected.includes(d.id) ? "selectedDisk" : ""}
          onClick={() =>
            set(
              selected.includes(d.id)
                ? selected.filter((i) => i !== d.id)
                : [...selected, d.id],
            )
          }
        >
          {selected.includes(d.id) && <Check />}
          {d.id}
        </button>
      ))}
      <button
        disabled={!!l.busy || !selected.length}
        className="primary"
        onClick={() => l.sync(selected, "build")}
      >
        立即分析空间
      </button>
    </section>
  );
}
export function Overview({
  lib: l,
  disks,
  go,
  vault,
}: {
  lib: Lib;
  disks: Disk[];
  go: (i: number) => void;
  vault: number;
}) {
  const free = disks.reduce((n, d) => n + d.free, 0),
    total = disks.reduce((n, d) => n + d.total, 0);
  const chosen = disks.find((d) => d.id === l.disk) ?? disks[0];
  const [history] = useQuery<Log>(
    "history",
    { disk: chosen?.id, days: 7 },
    l.rev + l.live,
    l.sources.includes(chosen?.id),
  );
  const links = [
    {
      title: "快速清理",
      desc: "检查日常与应用缓存",
      icon: ScanLine,
      click: () => go(0),
    },
    {
      title: "查找大文件",
      desc: "视频、镜像与安装包",
      icon: FileSearch,
      click: () => {
        l.mode(0);
        go(1);
      },
    },
    {
      title: "重复文件",
      desc: "按内容比对个人文件",
      icon: Copy,
      click: () => {
        l.mode(1);
        go(1);
      },
    },
    {
      title: "聊天附件",
      desc: "微信和 QQ 单独管理",
      icon: MessageSquare,
      click: () => {
        l.mode(2);
        go(1);
      },
    },
  ];
  return (
    <div className="scroll dashboard">
      <section className="hero greeting">
        <div className="cap">
          本机可用空间<span>{disks.length} 个磁盘</span>
        </div>
        <div className="number">
          {fmt(free).split(" ")[0]} <span>{fmt(free).split(" ")[1]}</span>
        </div>
        <small>
          已使用 {fmt(total - free)}，共 {fmt(total)}
        </small>
        <div className="heroLinks">
          <button onClick={() => go(0)}>检查可清理文件</button>
          <button
            onClick={() => {
              l.section(0);
              go(5);
            }}
          >
            查看空间分布 <ArrowRight />
          </button>
        </div>
      </section>
      <div className="quickLinks">
        {links.map(({ title, desc, icon: I, click }, i) => (
          <button onClick={click} key={title}>
            <i style={{ color: colors[i], background: colors[i] + "14" }}>
              <I />
            </i>
            <span>
              {title}
              <small>{desc}</small>
            </span>
            <ArrowUpRight />
          </button>
        ))}
      </div>
      <div className="homeGrid">
        <section className="panel homeDisks">
          <div className="tools">
            <h3>磁盘空间</h3>
            <div className="spacer" />
            <button
              className="quiet"
              onClick={() => {
                l.section(0);
                go(5);
              }}
            >
              空间地图 <ArrowRight />
            </button>
          </div>
          {disks.map((d) => {
            const x = l.status.disks.find((v) => v.disk === d.id),
              low = d.free < d.total * 0.1 || d.free < 5 * 1024 ** 3;
            return (
              <button
                className="homeDrive"
                key={d.id}
                onClick={() => {
                  l.select(d.id);
                  l.section(0);
                  go(5);
                }}
              >
                <HardDrive />
                <div>
                  <div className="tools">
                    <strong>
                      {d.label || "本地磁盘"} ({d.id})
                    </strong>
                    <div className="spacer" />
                    <small className={low ? "scarce" : ""}>
                      {low ? "空间紧张　" : ""}
                      {fmt(d.free)} 可用
                    </small>
                  </div>
                  <div className="gauge">
                    <i
                      style={{
                        width: 100 - (100 * d.free) / d.total + "%",
                        background: low
                          ? "#db8441"
                          : d.system
                            ? undefined
                            : "#1ba798",
                      }}
                    />
                  </div>
                  <small>
                    {x
                      ? num(x.count) + " 个文件　" + time(x.at) + " 更新"
                      : "等待分析"}
                  </small>
                </div>
                <ChevronRight />
              </button>
            );
          })}
        </section>
        <section className="panel miniTrend">
          <div className="tools">
            <h3>近期增长</h3>
            <div className="spacer" />
            <button
              className="quiet"
              onClick={() => {
                l.section(3);
                go(5);
              }}
            >
              {chosen?.id} <ChevronRight />
            </button>
          </div>
          {!history?.rows.some((x) => x.delta > 0) ? (
            <p>有两天的记录后，这里会显示增长最快的目录和软件。</p>
          ) : (
            history.rows
              .filter((r) => r.delta > 0)
              .slice(0, 3)
              .map((r) => (
                <div className="tools delta" title={r.name} key={r.name}>
                  <span>{names(r.name)}</span>
                  <b>+{fmt(r.delta)}</b>
                </div>
              ))
          )}
          <button className="quiet" onClick={() => go(2)}>
            <ArchiveRestore />
            恢复区 {fmt(vault)} <ArrowRight />
          </button>
        </section>
      </div>
      {l.sources.length < disks.length && <Build lib={l} disks={disks} />}
    </div>
  );
}
type Cell = { x: number; y: number; w: number; h: number; item: FolderRow };
export function squarify(
  rows: FolderRow[],
  width: number,
  height: number,
  logical: boolean,
) {
  const value = (r: FolderRow) => (logical ? r.size : r.used);
  const remaining = rows
    .filter((x) => value(x) > 0)
    .sort((a, b) => value(b) - value(a));
  const scale =
    (width * height) / (remaining.reduce((n, x) => n + value(x), 0) || 1);
  let x = 0,
    y = 0,
    w = width,
    h = height;
  const result: Cell[] = [];
  while (remaining.length && w > 0.001 && h > 0.001) {
    const short = Math.min(w, h),
      line: FolderRow[] = [];
    let area = 0,
      worst = Infinity;
    while (remaining.length) {
      const next = remaining[0],
        a = value(next) * scale,
        b = line.length ? value(line[0]) * scale : a;
      const combined = area + a,
        ratio = Math.max(
          (short ** 2 * b) / combined ** 2,
          combined ** 2 / (short ** 2 * a),
        );
      if (line.length && ratio > worst) break;
      worst = ratio;
      area = combined;
      line.push(remaining.shift()!);
    }
    const vertical = w >= h,
      span = area / short;
    let offset = 0;
    for (const item of line) {
      const side = (value(item) * scale) / span;
      result.push({
        x: x + (vertical ? 0 : offset),
        y: y + (vertical ? offset : 0),
        w: vertical ? span : side,
        h: vertical ? side : span,
        item,
      });
      offset += side;
    }
    if (vertical) {
      x += span;
      w -= span;
    } else {
      y += span;
      h -= span;
    }
  }
  return result;
}
function MapView({
  rows,
  logical,
  open,
  selected,
  select,
  menu,
}: {
  selected?: number;
  select: (r: FolderRow) => void;
  menu: (e: React.MouseEvent, r: FolderRow) => void;
  rows: FolderRow[];
  logical: boolean;
  open: (x: FolderRow) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [size, set] = useState([0, 0]);
  useEffect(() => {
    const ro = new ResizeObserver(([a]) =>
      set([a.contentRect.width, a.contentRect.height]),
    );
    ro.observe(ref.current!);
    return () => ro.disconnect();
  }, []);
  const tiles = squarify(rows, size[0], size[1], logical);
  return (
    <div className="mapView" ref={ref}>
      {tiles.map(({ x, y, w, h, item }) => {
        const name = names(item.path),
          v = fmt(logical ? item.size : item.used);
        return (
          <button
            className="tile"
            key={item.id}
            aria-pressed={item.id === selected}
            title={
              item.path +
              "　" +
              v +
              "　" +
              (
                (100 * (logical ? item.size : item.used)) /
                (rows.reduce((n, r) => n + (logical ? r.size : r.used), 0) || 1)
              ).toFixed(1) +
              "%"
            }
            aria-label={name + " " + v}
            style={{
              left: x + 1,
              top: y + 1,
              width: Math.max(0, w - 2),
              height: Math.max(0, h - 2),
              backgroundColor:
                item.id < 0
                  ? item.id === -1
                    ? "#526589"
                    : "#7786a4"
                  : colors[rows.indexOf(item) % colors.length],
            }}
            onClick={() => select(item)}
            onDoubleClick={() => open(item)}
            onContextMenu={(e) => menu(e, item)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                open(item);
              }
            }}
          >
            {w > 58 && h > 22 && <span>{name}</span>}
            {w > 59 && h > 46 && <b>{v}</b>}
          </button>
        );
      })}
      {!tiles.length && <Empty text="这个位置没有可显示的占用" />}
    </div>
  );
}
function Pager({
  page,
  total,
  size,
  set,
}: {
  page: number;
  total: number;
  size: number;
  set: (n: number) => void;
}) {
  const pages = Math.max(1, Math.ceil(total / size));
  return (
    <div className="pages">
      <button
        aria-label="上一页"
        disabled={!page}
        onClick={() => set(page - 1)}
      >
        <ChevronLeft />
      </button>
      {page + 1} / {pages}
      <button
        aria-label="下一页"
        disabled={page + 1 >= pages}
        onClick={() => set(page + 1)}
      >
        <ChevronRight />
      </button>
    </div>
  );
}

type ShellProps = {
  lib: Lib;
  disks: Disk[];
  go: (id: number) => void;
  protect: (path: string) => void;
};
function TreePanel({
  lib: l,
  go,
  protect,
  disk,
}: ShellProps & { disk: string }) {
  const saved = views.get(disk);
  const [selected, choose] = useState<FolderRow | undefined>(saved?.selected);
  const [menu, at] = useState<{ x: number; y: number }>();
  const [plan, preview] = useState<{
    token: string;
    path: string;
    count: number;
    dirs: number;
    bytes: number;
  }>();
  const [working, work] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const [identity, identify] = useState(saved?.identity);
  const [folder, enter] = useState(saved?.folder ?? 0),
    [page, paginate] = useState(saved?.page ?? 0),
    [logical, order] = useState(saved?.logical ?? false),
    [focus, details] = useState<FolderRow>();
  const [data, error] = useQuery<Tree>(
    "tree",
    {
      disk,
      folder,
      identity,
      serial: l.status.disks.find((r) => r.disk === disk)?.serial,
      page,
      order: logical ? "logical" : "used",
    },
    l.rev + l.live,
  );
  useEffect(() => {
    if (!data) return;
    const ref = listRef.current;
    const record = {
      folder,
      identity,
      page,
      logical,
      selected,
      scroll: views.get(disk)?.folder === folder ? views.get(disk)!.scroll : 0,
    };
    views.set(disk, record);
    if (ref) ref.scrollTop = record.scroll;
    const save = () => {
      if (ref) record.scroll = ref.scrollTop;
    };
    ref?.addEventListener("scroll", save);
    return () => ref?.removeEventListener("scroll", save);
  }, [disk, folder, identity, page, logical, selected, data]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (menu) at(undefined);
        else if (plan) preview(undefined);
        else if (!focus) choose(undefined);
      }
      if (e.altKey && e.key === "ArrowLeft" && data?.current.parent && !plan) {
        e.preventDefault();
        jump(data.current.parent);
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  const jump = (id: number) => {
    choose(undefined);
    at(undefined);
    details(undefined);
    identify(
      data?.items.concat(data.crumbs).find((r) => r.id === id)?.identity,
    );
    enter(id);
    paginate(0);
  };
  if (!data)
    return (
      <>
        <Empty text={error || "正在打开目录"} />
        {error && folder !== 0 && (
          <button onClick={() => jump(0)}>返回磁盘根目录</button>
        )}
      </>
    );
  const { current, items, crumbs, leaves } = data;
  const displayLogical = data.order ? data.order === "logical" : logical;
  const amount = (x: FolderRow) => (displayLogical ? x.size : x.used);
  const direct = displayLogical ? current.ownSize : current.own;
  const shown = items.slice(0, 38);
  const remainder = Math.max(
    0,
    amount(current) - direct - shown.reduce((n, x) => n + amount(x), 0),
  );
  const rows = [
    ...shown,
    { ...current, id: -1, path: "本层文件", size: direct, used: direct },
    { ...current, id: -2, path: "其他目录", size: remainder, used: remainder },
  ];
  const browse = (p: string, mode = 0) => {
    l.mode(mode);
    l.seedPath(p.endsWith("\\") ? p : p + "\\");
    go(1);
  };
  const open = (r: FolderRow) => {
    if (r.id === -1) details(current);
    else if (r.id === -2) details(r);
    else jump(r.id);
  };
  const pick = (r: FolderRow) => {
    at(undefined);
    if (r.id < 0) open(r);
    else choose(r);
  };
  const context = (e: React.MouseEvent, r: FolderRow) => {
    e.preventDefault();
    pick(r);
    if (r.id < 0) return;
    const rect = e.currentTarget.getBoundingClientRect();
    at({
      x: Math.max(6, Math.min(innerWidth - 244, e.clientX || rect.left)),
      y: Math.max(6, Math.min(innerHeight - 324, e.clientY || rect.top)),
    });
  };
  const target =
    selected &&
    items.find(
      (r) =>
        r.path === selected.path &&
        r.id === selected.id &&
        r.identity === selected.identity,
    );
  const reason = target?.reason || "";
  const reveal = () =>
    target &&
    api("reveal", { path: target.path }).catch((e) => l.say(String(e)));
  const hold = async (token = "") => {
    if (!target || working) return;
    work(true);
    at(undefined);
    try {
      const r = await api<NonNullable<typeof plan>>(
        token ? "folderHold" : "folderPreview",
        {
          disk,
          path: target.path,
          folder: target.id,
          identity: target.identity,
          token,
          confirm: !!token,
        },
      );
      if (!token) preview(r);
      else {
        preview(undefined);
        choose(undefined);
        treeCache.clear();
        l.say("已移入恢复区，可随时还原");
        window.dispatchEvent(
          new CustomEvent("vault-change", { detail: plan?.bytes }),
        );
        await l.sync([disk], "tick");
      }
    } catch (e) {
      preview(undefined);
      l.warn(String(e));
    } finally {
      work(false);
    }
  };
  return (
    <section className="panel atlasTree">
      {error && (
        <button onClick={() => jump(0)}>无法更新，请返回磁盘首页</button>
      )}
      <div className="tools crumbs">
        <button
          className="icon"
          disabled={!current.parent}
          onClick={() => jump(current.parent)}
        >
          <ChevronLeft />
        </button>
        <div>
          {crumbs.map((c) => (
            <button
              key={c.id}
              className="quiet"
              title={c.path}
              onClick={() => jump(c.id)}
            >
              {names(c.path)}
            </button>
          ))}
        </div>
        <Tabs
          values={["占用空间", "文件大小"]}
          index={+logical}
          set={(i) => {
            order(!!i);
            paginate(0);
          }}
        />
      </div>
      <div className="splitMap">
        <MapView
          selected={target?.id}
          select={pick}
          menu={context}
          rows={rows}
          logical={displayLogical}
          open={open}
        />
        <div ref={listRef} className="scroll folderList">
          <button className="folderRow" onClick={() => details(current)}>
            <FileStack />
            <span>本层文件</span>
            <b>{fmt(direct)}</b>
          </button>
          {items.map((r, i) => (
            <div
              key={r.id}
              className={
                "folderRow" + (target?.id === r.id ? " selectedRow" : "")
              }
              onContextMenu={(e) => context(e, r)}
            >
              <button
                className="quiet"
                title={r.path}
                onClick={() => pick(r)}
                onDoubleClick={() => open(r)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    open(r);
                  }
                }}
              >
                <i style={{ background: colors[i % colors.length] }} />
                <span>{names(r.path)}</span>
                <b>{fmt(amount(r))}</b>
              </button>
              <button
                className="icon"
                title="更多操作"
                onClick={(e) => context(e, r)}
              >
                <MoreHorizontal />
              </button>
            </div>
          ))}
        </div>
      </div>
      {target ? (
        <div className="tools mapBottom selectionBar">
          <div title={target.path}>
            <strong>
              {names(target.path)}　{fmt(amount(target))}
            </strong>
            <small>{reason || target.path}</small>
          </div>
          <button onClick={reveal}>
            <FolderOpen />
            打开
          </button>
          <button onClick={() => browse(target.path)}>找大文件</button>
          <button
            className="primary"
            title={reason || "移入恢复区，之后可还原"}
            disabled={working || !!reason}
            onClick={() => hold()}
          >
            <Archive />
            {working ? "正在核对" : "移入恢复区"}
          </button>
          <button
            className="icon"
            title="更多操作"
            onClick={(e) => context(e, target)}
          >
            <MoreHorizontal />
          </button>
          <button
            className="icon"
            title="取消选择"
            onClick={() => choose(undefined)}
          >
            <X />
          </button>
        </div>
      ) : (
        <div className="tools mapBottom">
          <strong>{fmt(amount(current))} </strong>
          <small>
            {num(current.count)} 个文件　{num(data.count)} 个子目录
          </small>
          <div className="spacer" />
          <button className="quiet" onClick={() => details(current)}>
            目录详情
          </button>
          <Pager page={page} size={100} total={data.count} set={paginate} />
        </div>
      )}
      {menu && target && (
        <div
          className="menuScreen"
          onClick={() => at(undefined)}
          onContextMenu={(e) => {
            e.preventDefault();
            at(undefined);
          }}
        >
          <div
            role="menu"
            className="actionMenu"
            style={{ left: menu.x, top: menu.y }}
          >
            <strong>
              {names(target.path)}　{fmt(amount(target))}
            </strong>
            <button autoFocus onClick={() => open(target)}>
              <ChevronRight />
              进入文件夹
            </button>
            <button onClick={reveal}>
              <FolderOpen />
              在资源管理器中打开
            </button>
            <button onClick={() => browse(target.path)}>
              <FileSearch />
              查看里面的大文件
            </button>
            <button onClick={() => browse(target.path, 1)}>
              <FileStack />
              查找重复文件
            </button>
            <button
              onClick={() =>
                navigator.clipboard
                  .writeText(target.path)
                  .then(() => l.say("已复制完整路径"))
                  .catch(() => l.say("复制失败"))
              }
            >
              <Copy />
              复制完整路径
            </button>
            <button onClick={() => protect(target.path)}>
              <FolderLock />
              添加到保护列表
            </button>
            <button
              title={reason || "移入恢复区，之后可还原"}
              disabled={working || !!reason}
              onClick={() => hold()}
            >
              <Archive />
              {reason || "移入恢复区"}
            </button>
          </div>
        </div>
      )}
      {plan && (
        <Drawer
          title="将整个文件夹移入恢复区？"
          close={() => preview(undefined)}
        >
          <p className="breakPath">{plan.path}</p>
          <h2>{fmt(plan.bytes)}</h2>
          <p>
            {num(plan.count)} 个文件，{num(plan.dirs)} 个子文件夹
          </p>
          <p>可在恢复区还原。永久删除后才会释放磁盘空间。</p>
          <div className="tools">
            <button disabled={working} onClick={() => preview(undefined)}>
              取消
            </button>
            <button
              disabled={!target || target.path !== plan.path || working}
              className="primary"
              onClick={() => hold(plan.token)}
            >
              确认移入
            </button>
          </div>
        </Drawer>
      )}
      {focus?.id === -2 && (
        <Drawer title="其他文件夹" close={() => details(undefined)}>
          {items.slice(38).map((x) => (
            <button
              className="folderRow"
              key={x.id}
              onClick={() => {
                details(undefined);
                pick(x);
              }}
            >
              <span>{names(x.path)}</span>
              {fmt(amount(x))}
            </button>
          ))}
          {data.count > items.length && <p>更多文件夹可通过列表翻页查看。</p>}
        </Drawer>
      )}
      {focus && focus.id !== -2 && (
        <Drawer title={names(focus.path)} close={() => details(undefined)}>
          <p className="breakPath">{focus.path}</p>
          <h2>{fmt(focus.used)}</h2>
          <p>
            占用空间　文件大小 {fmt(focus.size)}　{num(focus.count)} 个文件
          </p>
          <div className="tools wrap">
            <button
              onClick={() =>
                api("reveal", { path: focus.path }).catch((e) =>
                  l.say(String(e)),
                )
              }
            >
              <FolderOpen />
              打开
            </button>
            <button onClick={() => browse(focus.path)}>找大文件</button>
            <button
              disabled={!focus.parent}
              onClick={() => {
                protect(focus.path);
                details(undefined);
              }}
            >
              <FolderLock />
              保护目录
            </button>
          </div>
          {focus.id === current.id && (
            <>
              <p>本层占用最大的文件</p>
              {leaves.map((x) => (
                <div className="delta tools" key={x.name}>
                  <span title={x.name}>{x.name}</span>
                  <b>{fmt(logical ? x.size : x.used)}</b>
                </div>
              ))}
            </>
          )}
        </Drawer>
      )}
    </section>
  );
}
type Popup = {
  x: number;
  y: number;
  name: string;
  actions: [string, () => void][];
};
export function usePopup() {
  const [popup, update] = useState<Popup>();
  const close = () => update(undefined);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, []);
  return {
    open: (e: React.MouseEvent, name: string, actions: Popup["actions"]) => {
      e.preventDefault();
      update({
        x: Math.max(6, Math.min(innerWidth - 245, e.clientX)),
        y: Math.max(
          6,
          Math.min(innerHeight - actions.length * 36 - 64, e.clientY),
        ),
        name,
        actions,
      });
    },
    node: popup && (
      <div className="menuScreen" onClick={close} onContextMenu={close}>
        <div
          className="actionMenu"
          role="menu"
          style={{ left: popup.x, top: popup.y }}
        >
          <strong>{popup.name}</strong>
          {popup.actions.map(([name, run], i) => (
            <button autoFocus={i === 0} key={name} onClick={run}>
              {name}
            </button>
          ))}
        </div>
      </div>
    ),
  };
}
function Drawer({
  title,
  close,
  children,
}: {
  title: string;
  close: () => void;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current!;
    d.showModal();
    return () => d.close();
  }, []);
  return (
    <dialog
      className="drawer"
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
    >
      <div className="tools">
        <h3>{title}</h3>
        <div className="spacer" />
        <button aria-label="关闭" className="icon" onClick={close}>
          <X />
        </button>
      </div>
      {children}
    </dialog>
  );
}
function Bars({ data }: { data: Category[] }) {
  const max = Math.max(...data.map((x) => x.used), 1);
  return (
    <>
      {data.map((r, i) => (
        <div className="category" key={r.name}>
          <div className="tools">
            <strong>{r.name}</strong>
            <div className="spacer" />
            <b>{fmt(r.used)}</b>
          </div>
          <div className="gauge">
            <i
              style={{
                width: (100 * r.used) / max + "%",
                background: colors[i % colors.length],
              }}
            />
          </div>
        </div>
      ))}
    </>
  );
}
function Apps({ lib: l, disk, go }: ShellProps & { disk: string }) {
  const popup = usePopup();
  const [term, search] = useState(""),
    [detail, show] = useState<Category>();
  const [data, error] = useQuery<Category[]>(
    l.area === 1 ? "apps" : "categories",
    { disk },
    l.rev + l.live,
  );
  const [parts] = useQuery<Category[]>(
    "apps",
    { disk, app: detail?.name },
    l.rev + l.live,
    !!detail,
  );
  if (!data) return <Empty text={error || "正在汇总文件类型"} />;
  const visible = data.filter((r) =>
    r.name.toLowerCase().includes(term.toLowerCase()),
  );
  return (
    <section className="results">
      <div className="filters">
        <h3>{l.area === 1 ? "软件占用" : "文件分类"}</h3>
        <small>{visible.length} 项</small>
        <div className="spacer" />
        <label className="search">
          <Search />
          <input
            placeholder="搜索"
            value={term}
            onChange={(e) => search(e.target.value)}
          />
        </label>
      </div>
      <div className="scroll rows">
        {l.area === 2 ? (
          <Bars data={visible} />
        ) : (
          visible.map((r, i) => (
            <button
              key={r.name}
              className="row appRow"
              onContextMenu={(e) =>
                popup.open(e, r.name, [
                  ["查看软件占用", () => show(r)],
                  [
                    "打开文件夹",
                    () =>
                      api("reveal", { path: r.path }).catch((e) =>
                        l.say(String(e)),
                      ),
                  ],
                  [
                    "复制完整路径",
                    () =>
                      navigator.clipboard
                        .writeText(r.path || "")
                        .catch(() => l.say("复制失败")),
                  ],
                ])
              }
              onClick={() => show(r)}
            >
              <i className="glyph" style={{ color: colors[i % colors.length] }}>
                <AppWindow />
              </i>
              <div className="rowtext">
                <strong>{r.name}</strong>
                <small>{r.path}</small>
              </div>
              <small>{r.source || "目录识别"}</small>
              <b>{fmt(r.used)}</b>
              <ChevronRight />
            </button>
          ))
        )}
        {!visible.length && <Empty text="没有匹配的结果" />}
      </div>
      {popup.node}
      {detail && (
        <Drawer title={detail.name} close={() => show(undefined)}>
          <p className="breakPath">{detail.path}</p>
          <h2>{fmt(detail.used)}</h2>
          <p>根据目录估算，包含应用数据。仅清理已验证的缓存位置。</p>
          {parts && <Bars data={parts} />}
          <div className="tools wrap">
            <button
              onClick={() =>
                api("reveal", { path: detail.path }).catch((e) =>
                  l.say(String(e)),
                )
              }
            >
              打开位置
            </button>
            <button
              className="primary"
              onClick={() => {
                l.seedPath(detail.name);
                go(0);
              }}
            >
              查找清理项
            </button>
          </div>
        </Drawer>
      )}
    </section>
  );
}
function Trend({
  disk,
  rev,
  recent,
}: {
  disk: string;
  rev: number;
  recent: (days: number) => void;
}) {
  const [i, set] = useState(1);
  const days = [1, 7, 30][i];
  const [v, error] = useQuery<Log>("history", { disk, days }, rev);
  const series = (v?.series ?? []).filter(
    (x) =>
      x.day >=
      Math.floor(
        (Date.now() - new Date().getTimezoneOffset() * 60000) / 86400000,
      ) -
        days,
  );
  const max = Math.max(1, ...series.map((x) => x.bytes));
  return (
    <section className="results">
      <div className="filters">
        <Tabs values={["一天", "七天", "三十天"]} index={i} set={set} />
        <div className="spacer" />
        <button className="quiet" onClick={() => recent(days)}>
          最近修改的大文件
          <ArrowRight />
        </button>
      </div>
      <div className="scroll rows">
        {series.length > 0 && (
          <div className="trendBars">
            {series.map((x) => (
              <div
                key={x.day}
                title={time(x.at) + "　" + fmt(x.bytes)}
                style={{ height: (x.bytes / max) * 100 + "%" }}
              >
                <span>{new Date(x.at * 1000).getDate()}日</span>
              </div>
            ))}
          </div>
        )}
        {!v?.rows.length ? (
          <Empty
            text={error || "需要至少两天的空间记录，或这段时间没有明显变化。"}
          />
        ) : (
          <>
            <p>
              相隔 {v.days} 天的两次记录　上下级目录存在包含关系，请勿相加。
            </p>
            {v.rows.map((r) => (
              <div className="delta tools" key={r.kind + r.name}>
                <small>{r.kind}</small>
                <span title={r.name}>{r.name}</span>
                <b style={{ color: r.delta > 0 ? "#cb7130" : "#0a9878" }}>
                  {r.delta > 0 ? "+" : "−"}
                  {fmt(r.delta)}
                </b>
              </div>
            ))}
          </>
        )}
      </div>
    </section>
  );
}
export function Space(props: ShellProps) {
  const { lib: l, disks } = props;
  const disk = l.disk || l.sources[0] || disks[0]?.id || "";
  const summary = l.status.disks.find((x) => x.disk === disk);
  return (
    <>
      <div className="tools atlasBar">
        <Tabs
          values={disks.map((d) => d.id)}
          index={disks.findIndex((d) => d.id === disk)}
          set={(i) => l.select(disks[i].id)}
        />
        <Tabs
          values={["空间地图", "软件", "类型", "变化"]}
          index={l.area}
          set={l.section}
        />
        <div className="spacer" />
        <button
          className="quiet"
          disabled={!!l.busy}
          onClick={() => l.sync([disk], summary ? "resume" : "build")}
        >
          <RefreshCw />
          {summary ? "刷新" : "分析空间"}
        </button>
      </div>
      {!summary ? (
        <>
          <Build lib={l} disks={disks} />
          <Empty text="分析完成后，这里会显示各个文件夹的占用。" />
        </>
      ) : (
        <>
          {l.area === 0 ? (
            <TreePanel {...props} key={disk + summary.serial} disk={disk} />
          ) : l.area === 3 ? (
            <Trend
              disk={disk}
              rev={l.rev + l.live}
              recent={(days) => {
                l.setRecent({ disk, days });
                l.mode(0);
                props.go(1);
              }}
            />
          ) : (
            <Apps {...props} key={disk + l.area} disk={disk} />
          )}
          <small className="scopeNote">
            {l.area === 0 ? "单击选择，双击进入，右键查看更多操作。 " : ""}
            {time(summary.at)} 更新　已跳过 {num(summary.skipped)} 项　未统计{" "}
            {fmt(
              Math.max(
                0,
                (disks.find((d) => d.id === disk)?.total ?? 0) -
                  (disks.find((d) => d.id === disk)?.free ?? 0) -
                  summary.used,
              ),
            )}
            ，含系统保留、无权限和受保护的文件。
          </small>
        </>
      )}
    </>
  );
}
export function SettingsPanel({ lib: l, disks }: { lib: Lib; disks: Disk[] }) {
  const p = l.pref;
  const [removing, setRemoving] = useState(false);
  const [changing, setChanging] = useState(false);
  const changeService = async (enable: boolean) => {
    setRemoving(false);
    setChanging(true);
    try {
      await l.control("service", enable);
    } finally {
      setChanging(false);
    }
  };
  return (
    <>
      <section className="panel pad">
        <h3>后台更新</h3>
        <p>
          {l.status.auto ? "登录后自动在托盘运行。" : "登录自启已关闭。"}
          关闭窗口会释放界面，插电且空闲时才进行大范围统计。
        </p>
        <div className="tools wrap">
          <button onClick={() => l.control("auto", !l.status.auto)}>
            {l.status.auto ? "关闭登录自启" : "开启登录自启"}
          </button>
          <button onClick={() => l.control("enabled", !l.status.enabled)}>
            {l.status.enabled ? "停止自动统计" : "开启自动统计"}
          </button>
          <button disabled={changing} onClick={() => l.status.service ? setRemoving(true) : void changeService(true)}>
            {changing ? "正在更改…" : l.status.service ? "卸载辅助服务" : "启用快速同步"}
          </button>
        </div>
        <p>
          {l.status.service
            ? l.status.serviceRunning
              ? "快速同步正在运行。退出清风后，共用服务仍会运行。"
              : "辅助服务已安装但没有运行。清风会在空闲时核对变化。"
            : "快速同步会安装随系统启动的只读服务，所有账户共用，需要管理员授权。不开启也能使用清风。"}
        </p>
        <p>卸载清风前，请先还原需要保留的暂存文件，关闭登录自启，卸载辅助服务，再右键托盘图标退出。升级时只需退出清风。</p>
        {removing && (
          <Drawer title="卸载快速同步服务？" close={() => setRemoving(false)}>
            <p>这会关闭这台电脑上所有账户的快速同步。文件、恢复区和空间记录都会保留。其他账户仍在使用时，请先和他们确认。</p>
            <div className="tools wrap">
              <button autoFocus onClick={() => setRemoving(false)}>取消</button>
              <button className="danger" onClick={() => void changeService(false)}>确认卸载服务</button>
            </div>
          </Drawer>
        )}
      </section>
      <section className="panel pad">
        <h3>外观</h3>
        <div className="tools wrap preference">
          <Tabs
            values={["跟随系统", "浅色", "深色"]}
            index={["系统", "浅色", "深色"].indexOf(p.theme)}
            set={(i) =>
              l.settings({ ...p, theme: ["系统", "浅色", "深色"][i] })
            }
          />
          {["清风蓝", "薄荷绿", "暮光紫"].map((c, i) => (
            <button
              key={c}
              className={p.color === c ? "selectedDisk" : ""}
              onClick={() => l.settings({ ...p, color: c })}
            >
              <i className="dot" style={{ color: colors[i] }} />
              {c}
            </button>
          ))}
        </div>
      </section>
      <section className="panel pad">
        <h3>本地空间数据与历史</h3>
        <p>
          已分析的磁盘　{l.sources.join("、") || "暂无"}
          。在托盘运行时也可同步变化，保留 30 天的目录和软件占用汇总。
          {l.status.battery ? "电池供电中，已降低扫描并发。" : ""}
        </p>
        <div className="tools wrap">
          <button
            disabled={!!l.busy}
            onClick={() =>
              l.sync(
                disks.map((d) => d.id),
                "build",
              )
            }
          >
            重新统计所有文件
          </button>
          <button
            className="red"
            disabled={!!l.busy}
            onClick={() => l.ask(true)}
          >
            清除空间数据和历史
          </button>
        </div>
      </section>
      {(["manual", "chat"] as const).map((field) => (
        <section className="panel pad" key={field}>
          <div className="tools">
            <h3>{field === "chat" ? "聊天附件目录" : "手动指定软件目录"}</h3>
            <div className="spacer" />
            <button
              disabled={!!l.busy}
              onClick={async () => {
                const x = await api<string>("browse");
                if (x && x.length > 3 && !p[field].includes(x))
                  l.settings({ ...p, [field]: [...p[field], x] });
              }}
            >
              <Plus />
              添加目录
            </button>
          </div>
          <p>
            {field === "chat"
              ? "仅添加确认存放附件的文件夹。不会读取消息数据库。"
              : "适用于便携软件和自定义安装位置。更改后自动更新。"}
          </p>
          {p[field].map((x) => (
            <div key={x} className="tools delta">
              <span title={x}>{x}</span>
              <button
                disabled={!!l.busy}
                className="icon"
                onClick={() =>
                  l.settings({ ...p, [field]: p[field].filter((t) => t !== x) })
                }
              >
                <X />
              </button>
            </div>
          ))}
        </section>
      ))}
      {l.askClear && (
        <Drawer title="清除本地空间数据和空间历史？" close={() => l.ask(false)}>
          <p>
            自动统计将暂停，可在设置中重新开启。个人文件、迁移记录和恢复区不会受到影响。
          </p>
          <button className="danger" onClick={l.forget}>
            清除记录
          </button>
        </Drawer>
      )}
    </>
  );
}
export function Transfers() {
  const [records, error] = useQuery<
    {
      source: string;
      dest: string;
      phase: string;
      stamp: number;
      bytes: number;
    }[]
  >("records", {}, 0);
  return (
    <section className="panel pad">
      <h3>
        <ArrowLeftRight />
        最近迁移
      </h3>
      {error && <p>{error}</p>}
      {!records?.length && <p>尚无迁移记录。</p>}
      {records?.map((r, i) => (
        <div key={i} className="record">
          <strong>
            {r.phase}　{fmt(r.bytes)}
          </strong>
          <small>{time(r.stamp)}</small>
          <p className="breakPath">
            {r.source}
            <br />→ {r.dest}
          </p>
        </div>
      ))}
    </section>
  );
}

type FileRow = {
  uid: string;
  path: string;
  kind: string;
  app: string;
  size: number;
  mtime: number;
  reason: string;
  chat: string;
};
type Preview = {
  token: string;
  count: number;
  bytes: number;
  target: string;
  paths: string[];
  chat: boolean;
  direct: number;
};
type Result = {
  done: number;
  bytes: number;
  released: number;
  errors: string[];
  remaining: number;
};
type Report = { count: number; bytes: number; skipped: number };
type FilesProps = {
  lib: Lib;
  disks: Disk[];
  task: Task;
  after: () => Promise<void>;
  quick: React.ReactNode;
};
export function Files({ lib: l, disks, task, after, quick }: FilesProps) {
  const popup = usePopup();
  const prefs = l.filePrefs.current;
  const restore = useRef(!l.seed && !l.recent && prefs?.tab === l.fileTab);
  const [pick, set] = useState<Map<string, FileRow>>(new Map()),
    [page, to] = useState(0),
    [term, search] = useState(""),
    [query, q] = useState(""),
    [disk, select] = useState(""),
    [kind, filter] = useState(""),
    [order, sort] = useState("big"),
    [days, period] = useState(0);
  const [min, floor] = useState(100),
    [report, show] = useState<Report>(),
    [rev, refresh] = useState(0),
    [preview, confirm] = useState<Preview>(),
    [result, finish] = useState<Result>(),
    [rename, avoid] = useState(false),
    [direct, remove] = useState(false),
    [ok, accept] = useState(false),
    [focused, showFile] = useState<FileRow>(),
    [messenger, setMessenger] = useState(""),
    [app, choose] = useState("");
  const mode = ["large", "duplicates", "chat", "quick"][l.fileTab],
    dup = mode === "duplicates",
    chat = mode === "chat";
  const large = mode === "large";
  const choices = large ? disks.map((d) => d.id) : l.sources;
  const activeDisk = choices.includes(disk) ? disk : "";
  const targets = activeDisk ? [activeDisk] : choices;
  const hasAtlas = targets.filter((d) => l.sources.includes(d));
  const args = {
    disks: targets,
    term: query,
    messenger,
    app,
    kind,
    days,
    order,
    page,
    min: chat ? 1 : min * 1048576,
    mode,
  };
  const [rows, error] = useQuery<{
    count: number;
    bytes: number;
    items: FileRow[];
    sources?: { disk: string; everything: boolean; catalog: boolean }[];
  }>(
    "files",
    args,
    l.rev + rev + l.live,
    !dup && !!targets.length && l.fileTab !== 3,
  );
  useEffect(() => {
    if (!large || !rows || !pick.size) return;
    const identities = new Map(rows.items.map((f) => [f.path, f.uid]));
    const next = new Map(pick);
    for (const [uid, f] of pick) {
      if (identities.has(f.path) && identities.get(f.path) !== uid) next.delete(uid);
    }
    if (next.size !== pick.size) set(next);
  }, [rows, large, pick]);
  const [groups, gerror] = useQuery<{ count: number; groups: FileRow[][] }>(
    "groups",
    { page },
    rev,
    dup && !!report,
  );
  useEffect(() => {
    const id = setTimeout(() => q(term), 85);
    return () => clearTimeout(id);
  }, [term]);
  useEffect(() => {
    to(0);
    if (dup) {
      show(undefined);
      set(new Map());
    }
  }, [query, app, messenger, kind, order, days, disk, min]);
  useEffect(() => {
    if (restore.current && prefs) {
      restore.current = false;
      search(prefs.term);
      q(prefs.term);
      select(prefs.disk);
      choose(prefs.app);
      filter(prefs.kind);
      period(prefs.days);
      sort(prefs.order);
      floor(prefs.min);
      setMessenger(prefs.messenger);
      to(prefs.page);
      return;
    }
    search(l.seed);
    q(l.seed);
    to(0);
    choose("");
    filter("");
    show(undefined);
    period(l.recent?.days ?? 0);
    if (l.recent) {
      select(l.recent.disk);
      sort("new");
      l.setRecent(undefined);
    }
    setMessenger("");
    set(new Map());
    floor(dup ? 1 : 100);
    if (l.seed) l.seedPath("");
  }, [l.fileTab]);
  useEffect(() => {
    l.filePrefs.current = {
      term,
      disk,
      app,
      kind,
      days,
      order,
      min,
      messenger,
      page,
      tab: l.fileTab,
    };
  }, [term, disk, app, kind, days, order, min, messenger, page, l.fileTab]);
  const list = Array.from(pick.values());
  const toggle = (f: FileRow) => {
    const next = new Map(pick);
    if (next.has(f.uid)) next.delete(f.uid);
    else next.set(f.uid, f);
    set(next);
  };
  const find = () =>
    task("正在比对重复文件", async () => {
      const r = await api<Report>("duplicates", args);
      show(r);
      refresh((n) => n + 1);
      set(new Map());
      to(0);
    });
  const review = async (move: boolean) => {
    await task("正在确认文件状态", async () => {
      const target = move ? await api<string>("browse") : "";
      if (move && !target) return;
      const v = await api<Preview>("preview", {
        mode,
        target,
        ids: Array.from(pick.keys()),
      });
      accept(false);
      avoid(false);
      remove(v.direct > 0);
      confirm(v);
    });
  };
  const execute = () => {
    if (!preview) return;
    confirm(undefined);
    task("正在处理所选文件", async () => {
      const r = await api<Result>("execute", {
        token: preview.token,
        confirm: ok,
        immediate: direct,
        rename,
      });
      set(new Map());
      show(undefined);
      finish(r);
      await after();
      await l.sync(l.sources, "tick");
      refresh((n) => n + 1);
    });
  };
  const render = (f: FileRow, group?: FileRow[]) => {
    const disabled = !!f.reason || (!chat && !!f.chat);
    const last =
      group?.filter((g) => !pick.has(g.uid)).length === 1 && !pick.has(f.uid);
    const label =
      f.reason || (!chat && f.chat ? "聊天附件" : last ? "保留副本" : "");
    return (
      <div
        className={"row atlasFile " + (pick.has(f.uid) ? "marked" : "")}
        key={f.uid}
        onContextMenu={(e) => {
          e.preventDefault();
          const options: Popup["actions"] = [
            ["查看详情", () => showFile(f)],
            [
              "打开文件位置",
              () =>
                api("reveal", { path: f.path }).catch((e) => l.say(String(e))),
            ],
            [
              "复制完整路径",
              () =>
                navigator.clipboard
                  .writeText(f.path)
                  .catch(() => l.say("复制失败")),
            ],
          ];
          if (!disabled && !last)
            options.unshift([
              pick.has(f.uid) ? "取消选择" : "选择文件",
              () => toggle(f),
            ]);
          popup.open(e, names(f.path), options);
        }}
      >
        <button
          className="icon"
          aria-label={"选择 " + names(f.path)}
          disabled={disabled || last}
          title={label}
          onClick={() => toggle(f)}
        >
          <span className={"tick " + (disabled ? "disabled" : pick.has(f.uid) ? "yes" : "")}>
            {pick.has(f.uid) ? <Check /> : disabled ? <FolderLock /> : null}
          </span>
        </button>
        <button
          className="rowtext fileName"
          title={f.path}
          onClick={() => showFile(f)}
        >
          <strong>{names(f.path)}</strong>
          <small>{f.path}</small>
        </button>
        <small>{label || f.chat || f.kind}</small>
        <small className="modified">
          {f.mtime ? time(f.mtime).split(" ")[0] : "时间未知"}
        </small>
        <b>{fmt(f.size)}</b>
        <button
          className="icon"
          title="定位"
          onClick={() =>
            api("reveal", { path: f.path }).catch((e) => l.say(String(e)))
          }
        >
          <FolderOpen />
        </button>
      </div>
    );
  };
  const selectCopies = async (group: FileRow[], method: string) => {
    const path = method === "dir" ? await api<string>("browse") : "";
    if (method === "dir" && !path) return;
    const next = new Map(pick);
    let kept = group[0];
    if (method === "dir") {
      const inside = group.filter((f) =>
        f.path.toLowerCase().startsWith(path.toLowerCase() + "\\"),
      );
      if (!inside.length) {
        l.say("此目录里没有这组文件");
        return;
      }
      kept = inside[0];
    } else
      kept = [...group].sort((a, b) =>
        method === "new" ? b.mtime - a.mtime : a.mtime - b.mtime,
      )[0];
    for (const f of group) {
      if (
        f === kept ||
        (path && f.path.toLowerCase().startsWith(path.toLowerCase() + "\\"))
      )
        next.delete(f.uid);
      else next.set(f.uid, f);
    }
    set(next);
  };
  const summary = dup ? report : rows;
  const sources = large ? rows?.sources || [] : [];
  const fast = sources.some((s) => s.everything);
  const local = sources.some((s) => s.catalog);
  const missing = sources.filter((s) => !s.catalog && !s.everything).map((s) => s.disk);
  const sourceText = sources.map((s) =>
    s.disk + "　" + ([s.everything && "Everything", s.catalog && "清风"].filter(Boolean).join(" + ") || "暂无结果")
  ).join("\n");
  const sourceName = fast ? local ? "Everything + 清风" : "Everything" : local ? "清风" : "";
  return (
    <>
      <div className="tools atlasBar">
        <Tabs
          values={["大文件", "重复文件", "聊天附件", "快速查找"]}
          index={l.fileTab}
          set={l.mode}
        />
        <div className="spacer" />
        {l.fileTab !== 3 && choices.length > 0 && (
          <Tabs
            values={[large ? "全部磁盘" : "已分析的磁盘", ...choices]}
            index={["", ...choices].indexOf(activeDisk)}
            set={(i) => {
              select(choices[i - 1] || "");
              set(new Map());
            }}
          />
        )}
      </div>
      {l.fileTab === 3 ? (
        quick
      ) : !choices.length ? (
        <>
          <Build lib={l} disks={disks} />
          <Empty text="分析空间后可以勾选、迁移和暂存文件。只想查看位置，可用快速查找。" />
        </>
      ) : (
        <>
          <section className="results studioFiles">
            <div className="filters">
              <label className="search">
                <Search />
                <input
                  className="atlasInput"
                  placeholder="文件名或路径"
                  value={term}
                  onChange={(e) => search(e.target.value)}
                />
                {term && (
                  <button
                    className="icon"
                    aria-label="清空搜索"
                    onClick={() => search("")}
                  >
                    <X />
                  </button>
                )}
              </label>
              {!chat && (
                <select
                  aria-label="大小"
                  value={min}
                  onChange={(e) => floor(+e.target.value)}
                >
                  {(dup
                    ? [0, 1, 10, 100, 500]
                    : [1, 10, 50, 100, 500, 1024]
                  ).map((n) => (
                    <option key={n} value={n}>
                      {n === 0
                        ? "全部大小"
                        : n === 1024
                          ? "≥ 1 GB"
                          : "≥ " + n + " MB"}
                    </option>
                  ))}
                </select>
              )}
              {chat && (
                <select
                  aria-label="聊天软件"
                  value={messenger}
                  onChange={(e) => setMessenger(e.target.value)}
                >
                  <option value="">全部来源</option>
                  <option>微信</option>
                  <option>QQ</option>
                  <option>自选附件</option>
                </select>
              )}
              <select
                aria-label="文件类型"
                value={kind}
                onChange={(e) => filter(e.target.value)}
              >
                {[
                  "",
                  "视频",
                  "图片",
                  "音频",
                  "文档",
                  "压缩包",
                  "安装包与镜像",
                  "游戏资源",
                  "程序组件",
                  "日志与临时文件",
                  "其他",
                ].map((k) => (
                  <option key={k} value={k}>
                    {k || "全部类型"}
                  </option>
                ))}
              </select>
              <select
                aria-label="修改时间"
                value={days}
                onChange={(e) => period(+e.target.value)}
              >
                {[0, 1, 7, 30, 90, 180, 365].map((n) => (
                  <option key={n} value={n}>
                    {n ? "近 " + n + " 天" : "全部时间"}
                  </option>
                ))}
              </select>
              {!dup && (
                <select
                  aria-label="排序"
                  value={order}
                  onChange={(e) => sort(e.target.value)}
                >
                  <option value="big">最大优先</option>
                  <option value="new">最新优先</option>
                  <option value="old">最早优先</option>
                </select>
              )}
              <div className="spacer" />
              {dup ? (
                <button className="primary" onClick={find}>
                  开始比对
                </button>
              ) : (
                <button
                  className="icon"
                  title="刷新结果"
                  onClick={async () => {
                    try {
                      if (large) await api("refreshLookup");
                      if (hasAtlas.length) await l.sync(hasAtlas, "tick");
                      refresh((n) => n + 1);
                    } catch (e) {
                      l.say(String(e));
                    }
                  }}
                >
                  <RefreshCw />
                </button>
              )}
            </div>
            <div className="tools fileInfo">
              {sourceName && (
                <small className="lookupSource" title={sourceText}>{sourceName}</small>
              )}
              {app && (
                <button className="quiet" onClick={() => choose("")}>
                  {app}
                  <X />
                </button>
              )}
              <small>
                {summary
                  ? num(summary.count) +
                    (dup ? " 组重复文件" : " 个文件") +
                    "　" +
                    fmt(summary.bytes) +
                    (dup
                      ? " 可节省，已跳过 " + (report?.skipped || 0) + " 项"
                      : "")
                  : ""}
              </small>
              <div className="spacer" />
              <small>
                {chat
                  ? "仅可暂存，请先退出微信和 QQ"
                  : dup
                    ? "每组至少保留一份"
                    : missing.length
                      ? missing.join("、") + " 暂无数据"
                      : fast && !local ? "来自本机索引" : "系统及应用文件仅供查看"}
              </small>
            </div>
            {large && sources.some((s) => !s.catalog) && (
              <div className="tools lookupHelp">
                <small title={sourceText}>
                  {min < 50 ? "查找 50 MB 以下的文件需要先分析相应磁盘。"
                    : missing.length ? "部分磁盘暂无结果，可手动分析空间。"
                    : "可直接定位文件。分析空间后，才能选择和移动个人文件。"}
                </small>
                <button className="quiet" disabled={!!l.busy}
                  onClick={() => l.sync(sources.filter((s) => !s.catalog).map((s) => s.disk), "build")}>
                  分析空间
                </button>
              </div>
            )}
            <div className="scroll rows" key={page}>
              {error || gerror ? (
                <Empty text={error || gerror} />
              ) : dup ? (
                !report ? (
                  <Empty text="先按文件大小筛选，再核对内容。默认不勾选任何副本。" />
                ) : !report.count ? (
                  <Empty text="没有找到内容相同的可管理文件" />
                ) : (
                  groups?.groups.map((g, i) => (
                    <section className="duplicate" key={g[0].uid}>
                      <div className="tools">
                        <b>
                          第 {page * 12 + i + 1} 组　{g.length} 份
                        </b>
                        <div className="spacer" />
                        {["保留最新", "保留最早", "保留指定目录"].map(
                          (v, n) => (
                            <button
                              className="quiet"
                              key={v}
                              onClick={() =>
                                selectCopies(g, ["new", "old", "dir"][n])
                              }
                            >
                              {v}
                            </button>
                          ),
                        )}
                      </div>
                      {g.map((f) => render(f, g))}
                    </section>
                  ))
                )
              ) : !rows ? (
                <Empty text="正在查看本机文件" />
              ) : !rows.count ? (
                <Empty
                  text={
                    chat
                      ? "未找到可读附件，可在设置中添加聊天附件目录。"
                      : missing.length ? "没有可用的完整结果。可分析空间，或使用快速查找。"
                      : "没有符合条件的文件，试试更低的大小门槛。"
                  }
                />
              ) : (
                rows.items.map((f) => render(f))
              )}
            </div>
            <div className="tools mapBottom">
              <strong>
                已选 {list.length} 项　
                {fmt(list.reduce((n, f) => n + f.size, 0))}
              </strong>
              <button
                className="quiet"
                disabled={!list.length}
                onClick={() => set(new Map())}
              >
                清空
              </button>
              <Pager
                page={page}
                size={dup ? 12 : 50}
                total={summary?.count || 0}
                set={to}
              />
              <div className="spacer" />
              {!chat && !dup && (
                <button disabled={!list.length} onClick={() => review(true)}>
                  <ArrowLeftRight />
                  迁移
                </button>
              )}
              <button
                disabled={!list.length}
                className="primary"
                onClick={() => review(false)}
              >
                <ArchiveRestore />
                暂存
              </button>
            </div>
          </section>
        </>
      )}
      {popup.node}
      {focused && (
        <Drawer title={names(focused.path)} close={() => showFile(undefined)}>
          <p className="breakPath">{focused.path}</p>
          <h2>{fmt(focused.size)}</h2>
          <p>
            {focused.chat || focused.app || focused.kind}　
            {focused.mtime ? time(focused.mtime) : "时间未知"}　{focused.reason}
          </p>
          {focused.reason === "仅可定位" && (
            <p>Everything 找到了这个文件，清风还没有核对它的身份。请在空间分析更新后再查看。</p>
          )}
          <div className="tools wrap">
            <button
              onClick={() =>
                navigator.clipboard
                  .writeText(focused.path)
                  .then(() => l.say("路径已复制"))
              }
            >
              复制路径
            </button>
            <button
              onClick={() =>
                api("reveal", { path: focused.path }).catch((e) =>
                  l.say(String(e)),
                )
              }
            >
              打开位置
            </button>
            {focused.app && (
              <button
                onClick={() => {
                  choose(focused.app);
                  showFile(undefined);
                }}
              >
                只看此软件
              </button>
            )}
            {app && (
              <button
                onClick={() => {
                  choose("");
                  showFile(undefined);
                }}
              >
                全部软件
              </button>
            )}
          </div>
        </Drawer>
      )}
      {preview && (
        <Drawer
          title={
            preview.target
              ? "迁移到另一块磁盘？"
              : preview.chat
                ? "暂存聊天附件？"
                : "移入同盘恢复区？"
          }
          close={() => confirm(undefined)}
        >
          <h2>
            {preview.count} 项　{fmt(preview.bytes)}
          </h2>
          {preview.target && (
            <p className="breakPath">迁移到 {preview.target}</p>
          )}
          <div className="previewList">
            {list.map((f) => (
              <p key={f.uid} className="breakPath">
                {f.path}
              </p>
            ))}
          </div>
          {preview.target && (
            <label className="checkLine">
              <input
                type="checkbox"
                checked={rename}
                onChange={(e) => avoid(e.target.checked)}
              />
              遇到同名文件时另存一份，未勾选时跳过
            </label>
          )}
          {!!preview.direct && (
            <label className="checkLine">
              <input
                type="checkbox"
                checked={direct}
                onChange={(e) => {
                  remove(e.target.checked);
                  accept(false);
                }}
              />
              原盘空间紧张，核对副本后预计可立即腾出 {fmt(preview.direct)}
            </label>
          )}
          {direct || preview.chat ? (
            <label className="checkLine alert">
              <input
                type="checkbox"
                checked={ok}
                onChange={(e) => accept(e.target.checked)}
              />
              {preview.chat
                ? "我已退出微信和 QQ。暂存后，聊天里的附件可能打不开，需要时可还原。"
                : "我确认移除空间紧张磁盘上的原件，这些文件将无法从恢复区还原。其他磁盘的原件仍会暂存。"}
            </label>
          ) : (
            <p>原件会留在原盘恢复区。确认文件可用后，再到恢复区释放空间。</p>
          )}
          <button
            className={direct ? "danger" : "primary"}
            disabled={(direct || preview.chat) && !ok}
            onClick={execute}
          >
            {preview.target ? "确认迁移" : "确认暂存"}
          </button>
        </Drawer>
      )}
      {result && (
        <Drawer title="操作结果" close={() => finish(undefined)}>
          <h2>已完成 {result.done} 项</h2>
          <p>
            已处理 {fmt(result.bytes)}，立即释放 {fmt(result.released)}
            。尚未完成 {result.remaining} 项。
          </p>
          {result.errors.map((e, i) => (
            <p className="breakPath" key={i}>
              {e}
            </p>
          ))}
        </Drawer>
      )}
    </>
  );
}
