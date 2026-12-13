import { version as appVersion } from "../package.json";
import React, { useState as state, useEffect, useMemo, useRef } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import {
  Film,
  Image as ImageIcon,
  Database,
  Check,
  RefreshCw,
  Monitor,
  Boxes,
  PackageOpen,
  ChevronRight,
  X,
  Undo2,
  FolderOpen,
  Settings2,
  Search,
  FolderPlus,
  ShieldCheck,
  Copy,
  Trash2,
  Globe2,
  Gamepad2,
  FileClock,
  Code2,
  Layers,
  FileSearch,
  ArrowUpRight,
  Info,
  ChevronLeft,
  ArrowDownWideNarrow,
  ArchiveRestore,
  Sparkles,
  Minus,
  ScanLine,
  Wind,
  History,
  FileStack,
  Shield,
  ExternalLink,
  FolderLock,
  ArrowRight,
  Plus,
  Github,
} from "lucide-react";
import { listen } from "@tauri-apps/api/event";
document.addEventListener("contextmenu", (e) => {
  if (
    !(
      e.target instanceof Element &&
      e.target.closest("input,textarea,[contenteditable=true]")
    )
  )
    e.preventDefault();
});
import logo from "./mark.svg";
import "./style.css";
import {
  Overview,
  Space,
  SettingsPanel,
  Transfers,
  IndexProgress,
  useStudio,
  usePopup,
  Files,
} from "./Studio";
import { LayoutDashboard, ChartPie } from "lucide-react";
import "./studio.css";

type Disk = {
  id: string;
  label: string;
  system: boolean;
  total: number;
  free: number;
};
type Item = {
  id: number;
  path: string;
  label: string;
  kind: string;
  size: number;
  busy: boolean;
  routine: boolean;
  mtime: number;
  tip: string;
};
type Batch = { token: string; date: number; drive: string; items: Item[] };
type Options = {
  days: number;
  custom: string[];
  protect: string[];
  deep: boolean;
  disks: string[];
  ignore: string[];
  compact: boolean;
};
type Stats = {
  items: Item[];
  skipped: Record<string, number>;
  limited: boolean;
};
type Report = {
  completed: number[];
  bytes: number;
  skipped: Record<string, number>;
};
type Op = "hold" | "restore" | "purge";
type Action = { op: Op; rows: Item[]; token: string };
type Detail = { rows: Item[]; title: string; tip: string; batch?: Batch };
const nav = ["磁盘清理", "文件管理", "恢复区", "设置", "概览", "空间分析"];
const icons = [
  ScanLine,
  FileStack,
  ArchiveRestore,
  Settings2,
  LayoutDashboard,
  ChartPie,
];
const glyphs: Record<string, typeof Boxes> = {
  系统: Monitor,
  浏览器: Globe2,
  开发: Code2,
  游戏: Gamepad2,
  应用: Boxes,
  诊断: FileClock,
};
const fmt = (b: number) => {
  let n = 0;
  while (b >= 1024 && n < 5) {
    b /= 1024;
    n++;
  }
  return (
    Number(b.toFixed(n < 1 ? 0 : 2)) +
    " " +
    ["B", "KB", "MB", "GB", "TB", "PB"][n]
  );
};
const sum = (r: Item[]) => r.reduce((a, b) => a + b.size, 0);
const num = (n: number) => n.toLocaleString("en-US");
const drive = (i: Item) => i.path.slice(0, 2).toUpperCase();
const key = (i: Item) => drive(i) + " " + i.label;
const normalized = (p: string) => p.replaceAll("/", "\\");
const date = (t: number) => new Date(t * 1000).toLocaleDateString("zh-CN");
const breakdown = (s: Record<string, number>) =>
  Object.entries(s)
    .map(([k, v]) => k + " " + v + " 项")
    .join("，");
const prefsKey = "qingfeng.3.prefs";
function load(): Options {
  const defaults = {
    days: 0,
    custom: [],
    protect: [],
    deep: false,
    disks: [],
    ignore: [],
    compact: false,
  };
  return { ...defaults, ...JSON.parse(localStorage.getItem(prefsKey) || "{}") };
}
function Tick({
  yes,
  half = false,
  disabled = false,
}: {
  yes: boolean;
  half?: boolean;
  disabled?: boolean;
}) {
  return (
    <span
      className={
        "tick " + (yes || half ? "yes " : "") + (disabled ? "disabled" : "")
      }
    >
      {disabled ? <Minus /> : half ? <Minus /> : yes ? <Check /> : null}
    </span>
  );
}
function Empty({ title, desc }: { title: string; desc: string }) {
  return (
    <div className="empty">
      <Wind />
      <b>{title}</b>
      <small>{desc}</small>
    </div>
  );
}
function Modal({
  children,
  close,
  wide = false,
}: {
  children: React.ReactNode;
  close: () => void;
  wide?: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = dialog.current!;
    d.showModal();
    return () => d.close();
  }, []);
  return (
    <dialog
      ref={dialog}
      className={wide ? "wide" : ""}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
    >
      <button className="icon x" aria-label="关闭" onClick={close}>
        <X />
      </button>
      {children}
    </dialog>
  );
}
function Manager({
  detail,
  close,
  chosen,
  apply,
  act,
  protect,
  notify,
}: {
  detail: Detail;
  close: () => void;
  chosen: Set<number>;
  apply: (p: Set<number>) => void;
  act: (a: Action) => void;
  protect: (p: string) => void;
  notify: (m: string) => void;
}) {
  const { rows, title, tip, batch } = detail;
  const [q, search] = state(""),
    [pg, page] = state(0),
    [order, sort] = state(false),
    [sel, pick] = state(new Set<number>(batch ? [] : chosen)),
    [active, setActive] = state<Item | undefined>();
  const sorted = useMemo(
    () =>
      [...rows].sort((a, b) => (order ? a.mtime - b.mtime : b.size - a.size)),
    [rows, order],
  );
  const found = useMemo(() => {
    const term = q.trim().toLowerCase();
    return term
      ? sorted.filter((i) =>
          (normalized(i.path) + " " + i.label).toLowerCase().includes(term),
        )
      : sorted;
  }, [sorted, q]);
  const chosenRows = useMemo(
    () => rows.filter((i) => sel.has(i.id)),
    [rows, sel],
  );
  const toggle = (xs: Item[], v: boolean) => {
    const p = new Set(sel);
    xs.forEach((x) => {
      if (!v) p.delete(x.id);
      else if (batch || !x.busy) p.add(x.id);
    });
    pick(p);
  };
  const current = active || found[pg * 80];
  const path = current ? normalized(current.path) : "";
  return (
    <Modal wide close={close}>
      <h2>{title}</h2>
      <p>{tip}</p>
      <div className="tools">
        <label className="search">
          <Search />
          <input
            placeholder="搜索文件名、路径或应用"
            value={q}
            onChange={(e) => {
              search(e.target.value);
              page(0);
              setActive(undefined);
            }}
          />
        </label>
        <button
          onClick={() => {
            sort(!order);
            page(0);
            setActive(undefined);
          }}
        >
          <ArrowDownWideNarrow />
          {order ? "最早修改" : "大文件优先"}
        </button>
        <button onClick={() => toggle(found, true)}>选中匹配项</button>
        <button onClick={() => toggle(found, false)}>取消匹配项</button>
      </div>
      <div className="files" key={pg + "-" + q + order}>
        <div className="file headings">
          <span />
          文件名<span>所属项目</span>
          <span>修改日期</span>
          <span>大小</span>
        </div>
        {found.slice(pg * 80, pg * 80 + 80).map((i) => (
          <div
            key={i.id}
            className={"file " + (i === current ? "here" : "")}
            onClick={() => setActive(i)}
            title={normalized(i.path)}
          >
            <button
              className="icon"
              aria-label="选择文件"
              disabled={!batch && i.busy && !sel.has(i.id)}
              onClick={() => toggle([i], !sel.has(i.id))}
            >
              <Tick
                yes={sel.has(i.id)}
                disabled={!batch && i.busy && !sel.has(i.id)}
              />
            </button>
            <span>{normalized(i.path).split("\\").pop()}</span>
            <span>{i.label}</span>
            <span>{date(i.mtime)}</span>
            <strong>{fmt(i.size)}</strong>
          </div>
        ))}
        {!found.length && <Empty title="没有匹配文件" desc="试试其他关键词" />}
      </div>
      <div className="filepath">
        <span title={path}>{path || "暂无文件"}</span>
        <button
          className="quiet"
          disabled={!path}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(path);
              notify("已复制文件路径");
            } catch {
              notify("请手动复制路径");
            }
          }}
        >
          <Copy />
          复制
        </button>
        {!batch && (
          <button
            className="quiet"
            disabled={!path}
            onClick={() => protect(path.slice(0, path.lastIndexOf("\\")))}
          >
            <Shield />
            保护目录
          </button>
        )}
      </div>
      <div className="pages">
        <small>匹配 {num(found.length)} 项</small>
        <div className="spacer" />
        <button
          disabled={!pg}
          onClick={() => {
            page(pg - 1);
            setActive(undefined);
          }}
        >
          <ChevronLeft />
        </button>
        {pg + 1} / {Math.max(1, Math.ceil(found.length / 80))}
        <button
          disabled={(pg + 1) * 80 >= found.length}
          onClick={() => {
            page(pg + 1);
            setActive(undefined);
          }}
        >
          <ChevronRight />
        </button>
      </div>
      <div className="actions">
        <b>
          本列表已选 {num(chosenRows.length)} 项　{fmt(sum(chosenRows))}
        </b>
        <div className="spacer" />
        <button onClick={close}>取消</button>
        {batch ? (
          <>
            <button
              className="primary"
              disabled={!chosenRows.length}
              onClick={() =>
                act({ op: "restore", rows: chosenRows, token: batch.token })
              }
            >
              还原所选
            </button>
            <button
              className="danger"
              disabled={!chosenRows.length}
              onClick={() =>
                act({ op: "purge", rows: chosenRows, token: batch.token })
              }
            >
              永久删除
            </button>
          </>
        ) : (
          <button className="primary" onClick={() => apply(sel)}>
            应用选择
          </button>
        )}
      </div>
    </Modal>
  );
}

type LargeFile = { path: string; size: number; mtime: number };
type Inventory = {
  full: boolean;
  indexed: boolean;
  indexed_disks?: string[];
  walked_disks?: string[];
  files: LargeFile[];
  checked: number;
  skipped: number;
  inaccessible: number;
  elapsed: number;
  drives: string[];
  at: string;
};
const fileGroups = [
  {
    name: "视频",
    icon: Film,
    color: "#6552cf",
    ext: "mp4 mkv avi mov webm m4v flv wmv ts m2ts",
  },
  {
    name: "压缩包",
    icon: PackageOpen,
    color: "#ac630e",
    ext: "zip rar 7z tar gz bz2 xz tgz zst",
  },
  {
    name: "安装包与镜像",
    icon: Database,
    color: "#1769b1",
    ext: "iso dmg exe msi msix apk vhd vhdx vmdk wim esd",
  },
  {
    name: "图片与音频",
    icon: ImageIcon,
    color: "#047e70",
    ext: "png jpeg jpg webp tif tiff psd raw flac mp3 wav aac",
  },
  {
    name: "游戏资源",
    icon: Gamepad2,
    color: "#8350af",
    ext: "pak vpk ucas unity3d forge rpf bundle",
  },
  { name: "其他", icon: FileStack, color: "#536985", ext: "" },
];
const extensionGroups = new Map(
  fileGroups.flatMap((g) => g.ext.split(" ").map((ext) => [ext, g] as const)),
);
function fileGroup(path: string) {
  const ext = path.split(".").pop()?.toLowerCase() || "";
  return extensionGroups.get(ext) ?? fileGroups[fileGroups.length - 1];
}
const sizes = [50, 100, 500, 1024];
const sizeLabel = (n: number) => (n === 1024 ? "1 GB" : n + " MB");
const timeNow = () =>
  new Date().toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  });
const analysisLabel = "正在分析大文件";
function LargeView({
  disks,
  result,
  analyze,
  notify,
  input,
  running,
}: {
  running: boolean;
  disks: Disk[];
  result?: Inventory;
  analyze: (scope: string[], full: boolean) => void;
  notify: (s: string) => void;
  input: React.RefObject<HTMLInputElement>;
}) {
  const [full, setFull] = state(false);
  const [targets, setTargets] = state(result?.drives ?? disks.map((d) => d.id));
  const [minimum, setMinimum] = state(100),
    [driveId, setDrive] = state(""),
    [category, setCategory] = state(""),
    [term, setTerm] = state(""),
    [page, setPage] = state(0);
  const [explain, setExplain] = state(false);
  const all = useMemo(
    () => result?.files.map((f) => ({ ...f, group: fileGroup(f.path) })) ?? [],
    [result],
  );
  const matches = useMemo(
    () =>
      all.filter(
        (f) =>
          f.size >= minimum * 1048576 &&
          (!driveId || f.path.startsWith(driveId)) &&
          f.path.toLowerCase().includes(term.trim().toLowerCase()),
      ),
    [all, minimum, driveId, term],
  );
  const rows = matches.filter((f) => !category || f.group.name === category);
  const total = rows.reduce((a, f) => a + f.size, 0);
  const pages = Math.max(1, Math.ceil(rows.length / 50));
  const pos = Math.min(page, pages - 1);
  const resetFilters = () => {
    setDrive("");
    setCategory("");
    setTerm("");
    setPage(0);
  };
  useEffect(() => {
    resetFilters();
    if (result) setTargets(result.drives);
  }, [result]);
  useEffect(() => {
    setTargets((old) => {
      const valid = old.filter((id) => disks.some((d) => d.id === id));
      return valid.length ? valid : disks.map((d) => d.id);
    });
  }, [disks]);
  const toggle = (d: string) =>
    setTargets((old) =>
      old.includes(d) ? old.filter((id) => id !== d) : [...old, d],
    );
  const changed =
    result &&
    (full !== result.full ||
      targets.length !== result.drives.length ||
      targets.some((d) => !result.drives.includes(d)));
  return (
    <>
      <section className="panel volume">
        <div className="tools">
          <strong>扫描范围</strong>
          <div className="volumeList">
            {disks.map((d) => (
              <button
                className={targets.includes(d.id) ? "on" : ""}
                title={d.label + "　可用 " + fmt(d.free)}
                key={d.id}
                disabled={running}
                aria-pressed={targets.includes(d.id)}
                onClick={() => toggle(d.id)}
              >
                <Tick yes={targets.includes(d.id)} />
                {d.id}
              </button>
            ))}
          </div>
          <div className="spacer" />
          <div className="pills method" aria-label="检索方式">
            {["智能加速", "完整遍历"].map((method, i) => (
              <button
                key={method}
                disabled={running}
                className={+full === i ? "current" : ""}
                aria-pressed={+full === i}
                onClick={() => setFull(!!i)}
                title={
                  i
                    ? "逐层检查目录，不依赖索引"
                    : "优先使用本地 Everything 索引，无法使用时自动遍历"
                }
              >
                {method}
              </button>
            ))}
          </div>
          <button
            className="quiet scopeHelp"
            aria-label="范围说明"
            title="范围说明"
            onClick={() => setExplain(true)}
          >
            <Info />
          </button>
          <button
            className="primary"
            disabled={running || !targets.length}
            onClick={() => analyze(targets, full)}
          >
            {result ? <RefreshCw /> : <FileSearch />}
            {running
              ? "分析中"
              : !result
                ? "开始分析"
                : changed
                  ? "分析所选盘"
                  : "重新分析"}
          </button>
        </div>
        {result && (
          <small className="scanReport">
            {changed && <span>显示上次结果</span>}
            {result.indexed && <strong>Everything　{result.indexed_disks?.join("、")}</strong>}
            {!!result.walked_disks?.length && <strong>完整遍历　{result.walked_disks.join("、")}</strong>}
            <span>{result.at}</span>
            <span>
              已检查 {num(result.checked)} 项
            </span>
            <span>跳过 {num(result.skipped + result.inaccessible)} 项</span>
            <span>{(result.elapsed / 1000).toFixed(2)} 秒</span>
            {result.indexed && (
              <span className="indexNote">可能遗漏部分文件</span>
            )}
          </small>
        )}
      </section>
      {!result ? (
        <section className="panel startLarge scroll">
          <div className="scopeArt">
            <FileSearch />
          </div>
          <h2>
            {running ? "正在查找大文件，可以切换页面" : "找出占空间的大文件"}
          </h2>
          <p>
            {full
              ? "逐层检查可访问目录，文件较多时需要一些时间。"
              : "优先查询本机 Everything 索引，索引不可用时自动遍历磁盘。"}
            <br />
            默认显示 100 MB 及以上，可调至 50 MB。
          </p>
          <div className="readOnly">
            <ShieldCheck />
            只读分析，可随时停止。文件不会被选中或删除。
          </div>
        </section>
      ) : (
        <>
          <section className="results largeResults">
            <div className="filters">
              <div className="pills">
                {sizes.map((n) => (
                  <button
                    key={n}
                    className={minimum === n ? "current" : ""}
                    aria-pressed={minimum === n}
                    onClick={() => {
                      setMinimum(n);
                      setPage(0);
                    }}
                  >
                    ≥ {sizeLabel(n)}
                  </button>
                ))}
              </div>
              <div className="spacer" />
              <label className="search">
                <Search />
                <input
                  ref={input}
                  value={term}
                  placeholder="搜索文件名或路径"
                  onChange={(e) => {
                    setTerm(e.target.value);
                    setPage(0);
                  }}
                />
                {term && (
                  <button
                    aria-label="清除搜索"
                    className="icon"
                    onClick={() => {
                      setTerm("");
                      setPage(0);
                    }}
                  >
                    <X />
                  </button>
                )}
              </label>
            </div>
            <div className="toolrow">
              {result.drives.length > 1 && (
                <div className="pills">
                  {["", ...result.drives].map((d) => (
                    <button
                      key={d}
                      className={driveId === d ? "current" : ""}
                      onClick={() => {
                        setDrive(d);
                        setPage(0);
                      }}
                    >
                      {d || "全部磁盘"}
                    </button>
                  ))}
                </div>
              )}
              <div className="pills typeList">
                {["", ...fileGroups.map((x) => x.name)].map((k) => (
                  <button
                    key={k}
                    className={category === k ? "current" : ""}
                    onClick={() => {
                      setCategory(k);
                      setPage(0);
                    }}
                  >
                    {k || "全部类型"}
                  </button>
                ))}
              </div>
            </div>
            <div
              className="scroll rows"
              key={[minimum, term, category, driveId, pos, result.at].join("|")}
            >
              {rows.slice(pos * 50, pos * 50 + 50).map((f, i) => {
                const Icon = f.group.icon;
                const split = f.path.lastIndexOf("\\");
                return (
                  <div key={f.path} className="row largeRow" title={f.path}>
                    <small className="rank">{pos * 50 + i + 1}</small>
                    <span
                      className="typeBadge"
                      style={{
                        color: f.group.color,
                        background: f.group.color + "10",
                      }}
                      title={f.group.name}
                    >
                      <Icon />
                    </span>
                    <div className="rowtext">
                      <strong>{f.path.slice(split + 1)}</strong>
                      <small>{f.path.slice(0, split + 1)}</small>
                    </div>
                    <small className="modified">
                      {f.mtime ? date(f.mtime) : ""}
                    </small>
                    <b>
                      {fmt(f.size)}
                      <span
                        className="weight"
                        style={{ width: (100 * f.size) / rows[0].size + "%" }}
                      />
                    </b>
                    <button
                      className="icon"
                      title="复制完整路径"
                      aria-label="复制完整路径"
                      onClick={() =>
                        navigator.clipboard.writeText(f.path).then(
                          () => notify("路径已复制"),
                          () => notify("复制失败，可选中路径手动复制"),
                        )
                      }
                    >
                      <Copy />
                    </button>
                    <button
                      className="quiet"
                      title="在资源管理器中选中"
                      onClick={() =>
                        invoke("reveal", { path: f.path }).catch((e) =>
                          notify(String(e)),
                        )
                      }
                    >
                      <FolderOpen />
                      定位
                    </button>
                  </div>
                );
              })}
              {!rows.length && (
                <div className="empty">
                  <FileSearch />
                  <strong>当前范围没有符合条件的文件</strong>
                  <small>
                    {all.length
                      ? "可调低大小门槛，或清除路径和类型筛选。"
                      : "没有找到可读取的 50 MB 及以上文件。试试其他磁盘。"}
                  </small>
                  {!!all.length && (
                    <button
                      onClick={() => {
                        resetFilters();
                        setMinimum(50);
                      }}
                    >
                      查看 50 MB 以上的全部结果
                    </button>
                  )}
                </div>
              )}
            </div>
            <div className="pages largePages">
              <strong>
                {num(rows.length)} 个文件　{fmt(total)}
              </strong>
              <small>逻辑大小合计，仅供分析</small>
              <div className="spacer" />
              <button
                disabled={pos === 0}
                aria-label="上一页"
                onClick={() => setPage(pos - 1)}
              >
                <ChevronLeft />
              </button>
              {pos + 1} / {pages}
              <button
                disabled={pos + 1 === pages}
                aria-label="下一页"
                onClick={() => setPage(pos + 1)}
              >
                <ChevronRight />
              </button>
            </div>
          </section>
        </>
      )}
      {explain && (
        <Modal close={() => setExplain(false)}>
          <h2>大文件分析范围</h2>
          <p>
            智能加速优先查询本机 Everything
            索引，核对候选文件的大小和路径。索引可能排除部分目录或尚未同步变更。某个盘没有可用索引时，仅遍历该盘，其他磁盘继续使用索引。
          </p>
          <p>
            完整遍历从盘符根目录逐层检查，不依赖索引。两种方式仅读取文件属性，筛选无需重新分析。
          </p>
          <p>
            跳过保护目录、链接、离线占位文件、恢复区、回收站以及系统卷信息。无法访问的项目也会跳过。
          </p>
          {result && (
            <p>
              上次按规则跳过 {num(result.skipped)} 项，无法读取{" "}
              {num(result.inaccessible)} 项。跳过一整个目录时只计一项。
            </p>
          )}
          <p>
            这里按文件长度排名。硬链接、压缩或稀疏文件可能让合计与磁盘实际占用不同。请通过系统设置管理应用、游戏和系统文件。
          </p>
        </Modal>
      )}
    </>
  );
}

// Keep progress ticks out of the file list's render path. Wait for each
// IPC request to finish before scheduling the next one.
function JobProgress({ job }: { job: string }) {
  const [progress, update] = state({ percent: 0, text: "准备中" });
  useEffect(() => {
    let closed = false;
    let timer: number;
    const poll = async () => {
      try {
        const next = await invoke<typeof progress>("progress");
        if (!closed)
          update((old) =>
            old.text === next.text && old.percent === next.percent ? old : next,
          );
      } catch {
        /* A transient progress error must not cancel the active operation. */
      }
      if (!closed) timer = window.setTimeout(poll, 240);
    };
    timer = window.setTimeout(poll, 150);
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, []);
  if (job === analysisLabel)
    return (
      <div className="analyzing" role="status">
        <RefreshCw />
        <span>{progress.text || "准备分析所选磁盘"}</span>
        <div className="spacer" />
        <button onClick={() => invoke("cancel")}>停止分析</button>
      </div>
    );
  return (
    <Modal close={() => invoke("cancel")}>
      <div className="about">
        <Wind />
        <h2>{job}</h2>
        <p>{progress.text || "正在核对文件"}</p>
      </div>
      <div className="gauge">
        <i style={{ width: Math.max(3, progress.percent) + "%" }} />
      </div>
      <div className="actions">
        <small>停止不会撤销已完成的操作</small>
        <div className="spacer" />
        <button onClick={() => invoke("cancel")}>停止</button>
      </div>
    </Modal>
  );
}
function App() {
  const largeInput = useRef<HTMLInputElement>(null);
  const currentTab = useRef(0);
  const [analysis, setAnalysis] = state<Inventory>();
  const analyze = (drives: string[], full: boolean) =>
    task(analysisLabel, async () => {
      const out = await invoke<Inventory>("analyze", {
        disks: drives,
        full,
        protect: opt.protect,
      });
      setAnalysis({ ...out, drives, full, at: timeNow() });
      if (currentTab.current !== 1)
        say("分析完成，已检查 " + num(out.checked) + " 个文件");
    });

  const [opt, setOpt] = state(load),
    [disks, setDisks] = state<Disk[]>([]),
    [vault, setVault] = state<Batch[]>([]),
    [data, setData] = state<Item[]>([]),
    [revision, rev] = state(0);
  const [recovery, viewRecovery] = state(0);
  const recoveryMenu = usePopup();
  const [tab, go] = state(4),
    [filter, choose] = state("全部"),
    [disk, focus] = state(""),
    [q, search] = state(""),
    [selected, pick] = state(new Set<number>());
  const [detail, show] = state<Detail>(),
    [action, confirm] = state<Action>(),
    [message, say] = state(""),
    [warning, warn] = state(""),
    [job, start] = state(""),
    [time, stamp] = state("");
  const [about, info] = state(false),
    [prompt, ask] = state<{ title: string; note: string; ok: () => void }>(),
    [stats, setStats] = state(""),
    [scope, setScope] = state(-1);
  const [hist, setHist] = state<
    { when: string; op: string; num: number; bytes: number }[]
  >(() => JSON.parse(localStorage.getItem("qingfeng.logs") || "[]"));
  currentTab.current = tab;
  const initialScan = useRef(false);
  const lib = useStudio(opt.protect, say, warn);
  useEffect(() => {
    if (tab === 0 && lib.seed && revision && !job) {
      search(lib.seed);
      lib.seedPath("");
    }
  }, [tab, lib.seed, revision, job]);
  const input = useRef<HTMLInputElement>(null);
  const locked = useRef(false);
  const save = (o: Options) => {
    localStorage.setItem(prefsKey, JSON.stringify(o));
    setOpt(o);
  };
  const reset = () => {
    search("");
    focus("");
    choose("全部");
    setScope(-1);
  };
  const refresh = async () => {
    const ds = await invoke<Disk[]>("disks");
    setDisks(ds);
    setVault(await invoke<Batch[]>("inventory"));
    return ds;
  };
  useEffect(() => {
    const update = (e: Event) => {
      void refresh().catch((e) => warn(String(e)));
      const bytes = (e as CustomEvent<number>).detail;
      if (bytes != null)
        setHist((old) => {
          const next = [
            {
              when: new Date().toLocaleString("zh-CN"),
              op: "文件夹已移入恢复区",
              num: 1,
              bytes,
            },
            ...old,
          ].slice(0, 30);
          localStorage.setItem("qingfeng.logs", JSON.stringify(next));
          return next;
        });
    };
    window.addEventListener("vault-change", update);
    void invoke<number | null>("atlas", { op: "route", args: {} })
      .then((n) => {
        if (n != null) go(n);
      })
      .catch(() => {});
    const nav = listen<number>("navigate", (e) => go(e.payload)).catch(
      () => undefined,
    );
    return () => {
      window.removeEventListener("vault-change", update);
      void nav.then((f) => f?.());
    };
  }, []);
  const task = async (label: string, cb: () => Promise<void>) => {
    if (locked.current) {
      say("请等待当前任务完成或停止任务");
      return;
    }
    locked.current = true;
    start(label);
    warn("");
    try {
      await cb();
    } catch (e) {
      warn(String(e));
    } finally {
      locked.current = false;
      start("");
    }
  };
  const run = (o: Options) =>
    task("正在扫描", async () => {
      const [id, out] = await invoke<[number, Stats]>("scan_files", { opt: o });
      setData(out.items);
      rev(id);
      pick(new Set());
      reset();
      save(o);
      stamp(
        new Date().toLocaleTimeString("zh-CN", {
          hour: "2-digit",
          minute: "2-digit",
        }),
      );
      setStats(
        breakdown(out.skipped) +
          (out.limited ? " 已达到单次 10 万项上限，请分盘扫描。" : ""),
      );
      await refresh();
    });
  useEffect(() => {
    refresh()
      .then((ds) => {
        const ids = ds.map((d) => d.id);
        const keep = opt.disks.filter((x) => ids.includes(x));
        if (ids.length) save({ ...opt, disks: keep.length ? keep : ids });
      })
      .catch((e) => warn(String(e)));
  }, []);
  useEffect(() => {
    if (
      tab === 0 &&
      disks.length &&
      !initialScan.current &&
      !revision &&
      !locked.current
    ) {
      initialScan.current = true;
      run(opt);
    }
  }, [tab, disks, job]);
  useEffect(() => {
    if (message) {
      const t = setTimeout(() => say(""), 3400);
      return () => clearTimeout(t);
    }
  }, [message]);
  useEffect(() => {
    const keydown = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.key === "f") {
        e.preventDefault();
        (
          document.querySelector<HTMLInputElement>(
            'main .atlasInput,main input[placeholder*="搜索"]',
          ) ?? (currentTab.current === 1 ? largeInput : input).current
        )?.focus();
      }
    };
    document.addEventListener("keydown", keydown);
    return () => document.removeEventListener("keydown", keydown);
  }, []);
  const rescan = (o: Options) => {
    if (!o.disks.length) {
      say("至少选择一个磁盘");
      return;
    }
    const ok = () => {
      if (locked.current) {
        say("请在分析完成后扫描缓存");
        return;
      }
      go(0);
      run(o);
    };
    if (selected.size)
      ask({
        title: "重新扫描？",
        note: "更改范围会清空现有勾选，不会移动文件。",
        ok,
      });
    else ok();
  };
  const pathChange = (field: "protect" | "custom", p: string, del = false) => {
    if (!p) return;
    if (locked.current) {
      say("请在分析完成后更改范围");
      return;
    }
    const path = normalized(p);
    if (!del && opt[field].includes(path)) {
      say("路径已在清单中");
      return;
    }
    if (
      !del &&
      field === "custom" &&
      (!/^[a-z]:.\S/i.test(path) ||
        /^(?:[a-z]:.)(?:windows|programdata|windowsapps|qingfengstudio|system volume information)(?:[\\/]|$)/i.test(
          path,
        ))
    ) {
      say("请选择具体的非系统临时子目录");
      return;
    }
    ask({
      title: del
        ? "移除此规则？"
        : field === "protect"
          ? "保护此目录？"
          : "添加临时目录？",
      note:
        path +
        "。更改后需要重新检查。" +
        (field === "custom" ? "自选目录仅在深度清理中检查。" : ""),
      ok: () => {
        save({
          ...opt,
          [field]: del
            ? opt[field].filter((x) => x !== path)
            : [...opt[field], path],
        });
        show(undefined);
        if (field === "protect") setAnalysis(undefined);
        setData([]);
        rev(0);
        stamp("");
        setStats("");
        pick(new Set());
        reset();
        say("规则已更新，请重新扫描");
      },
    });
  };
  const elsewhere = async (b: Batch) => {
    try {
      const target = await invoke<string>("atlas", { op: "browse", args: {} });
      if (!target) return;
      ask({
        title: "还原到其他位置？",
        note: b.items[0].label + " 将还原到 " + target + "，不会覆盖已有内容。",
        ok: () =>
          task("正在还原", async () => {
            await invoke("atlas", {
              op: "restoreElsewhere",
              args: { target, token: b.token, confirm: true },
            });
            await refresh();
            say("文件夹已还原");
            await lib.sync([b.drive], "tick");
          }),
      });
    } catch (e) {
      warn(String(e));
    }
  };
  const operate = (a: Action) => {
    const op = a.op;
    confirm(undefined);
    show(undefined);
    task(
      { hold: "正在暂存", restore: "正在还原", purge: "正在永久删除" }[op],
      async () => {
        const r = await invoke<Report>("operate", {
          op,
          token: a.token,
          ids: a.rows.map((f) => f.id),
          revision,
        });
        if (r.completed.length) setAnalysis(undefined);
        const set = new Set(r.completed);
        if (op === "hold") {
          setData(data.filter((e) => !set.has(e.id)));
          pick(new Set());
          reset();
        }
        if (op === "restore" && r.completed.length) {
          setData([]);
          rev(0);
          stamp("");
          setStats("");
          pick(new Set());
          reset();
        }
        const log = {
          when: new Date().toLocaleString("zh-CN"),
          op: { hold: "已移入恢复区", restore: "已还原", purge: "已永久删除" }[
            op
          ],
          num: set.size,
          bytes: r.bytes,
        };
        const next = [log, ...hist].slice(0, 30);
        setHist(next);
        localStorage.setItem("qingfeng.logs", JSON.stringify(next));
        const skipped = breakdown(r.skipped);
        warn(
          log.op +
            " " +
            set.size +
            " 项，合计 " +
            fmt(r.bytes) +
            (skipped ? "。跳过 " + skipped : "") +
            (op === "hold" ? "。确认无误后去恢复区释放空间。" : ""),
        );
        await refresh();
        if (set.size && op !== "purge") await lib.sync(lib.sources, "tick");
      },
    );
  };
  const status = (i: Item) =>
    i.busy ? 2 : i.routine && !opt.ignore.includes(i.label) ? 0 : 1;
  // Aggregate once for each new scan. Filtering and progress ticks only touch
  // application groups, never the full file list.
  const { groups, byDrive, totalBytes } = useMemo(() => {
    const map = new Map<string, Item[]>();
    const byDrive = new Map<string, number>();
    let totalBytes = 0;
    for (const file of data) {
      const k = key(file),
        d = drive(file);
      const group = map.get(k);
      if (group) group.push(file);
      else map.set(k, [file]);
      byDrive.set(d, (byDrive.get(d) ?? 0) + file.size);
      totalBytes += file.size;
    }
    const groups = Array.from(map, ([id, rows]) => ({
      id,
      first: rows[0],
      rows,
      bytes: sum(rows),
    })).sort((a, b) => b.bytes - a.bytes);
    return { groups, byDrive, totalBytes };
  }, [data]);
  const { chosen, counts, chosenBytes } = useMemo(() => {
    const chosen: Item[] = [],
      counts = new Map<string, number>();
    let chosenBytes = 0;
    if (selected.size)
      for (const f of data)
        if (selected.has(f.id)) {
          chosen.push(f);
          chosenBytes += f.size;
          const k = key(f);
          counts.set(k, (counts.get(k) ?? 0) + 1);
        }
    return { chosen, counts, chosenBytes };
  }, [data, selected]);
  const term = q.trim().toLowerCase();
  const visible = groups.filter(
    ({ first: i }) =>
      (!disk || drive(i) === disk) &&
      (filter === "全部" || i.kind === filter) &&
      (scope < 0 || status(i) === scope) &&
      (!term || (i.label + i.kind + drive(i)).toLowerCase().includes(term)),
  );
  const available = visible.filter((g) => status(g.first) === 0);
  const totals = [0, 0, 0];
  for (const group of groups) totals[status(group.first)] += group.bytes;
  const review = (rows: Item[], title: string, tip: string, batch?: Batch) =>
    show({ rows, title, tip, batch });
  const vaultSize = useMemo(
    () => vault.reduce((a, b) => a + sum(b.items), 0),
    [vault],
  );
  const selectedHere = visible.reduce((n, g) => n + (counts.get(g.id) ?? 0), 0);
  const change = (rows: Item[], add: boolean) => {
    let next = new Set(selected);
    for (const i of rows)
      if (add && !i.busy) next.add(i.id);
      else if (!add) next.delete(i.id);
    pick(next);
  };
  const manual = [
    ...new Set([
      ...opt.ignore,
      ...groups.filter((g) => g.first.routine).map((g) => g.first.label),
    ]),
  ];
  return (
    <div className={"shell " + (opt.compact ? "compact" : "")}>
      <aside>
        <div className="brand">
          <img src={logo} />
          <div>
            清风清理<small>QINGFENG</small>
          </div>
        </div>
        <div className="navtitle">工作台</div>
        {[4, 0, 5, 1, 2, 3].map((i) => {
          const s = nav[i];
          const I = icons[i];
          return (
            <button
              key={s}
              className={"nav " + (i === tab ? "active" : "")}
              onClick={() => {
                go(i);
                warn("");
              }}
            >
              <I />
              <span>{s}</span>
              {i === 2 && vault.length > 0 && <em>{vault.length}</em>}
            </button>
          );
        })}
        <div className="spacer" />
        <button
          className="bgStatus"
          title="后台更新"
          onClick={() => lib.showPanel(true)}
        >
          <i />
          {lib.status.paused
            ? "已暂停更新"
            : lib.busy || lib.status.running
              ? "正在更新"
              : lib.status.waiting
                ? "等待空闲"
                : lib.status.enabled
                  ? "自动更新"
                  : "后台设置"}
        </button>
        <div className="vaultcard">
          <div>
            <ArchiveRestore />
            恢复区占用
          </div>
          <b>{fmt(vaultSize)}</b>
          <small>确认后才释放磁盘空间</small>
          <button onClick={() => go(2)}>
            管理恢复区 <ArrowRight />
          </button>
        </div>
        <button
          className="owner"
          onClick={() => invoke("author")}
          title="打开 GitHub 个人主页"
        >
          <Github />
          <span>@Huayunong2</span>
          <ArrowUpRight />
        </button>
      </aside>
      <main>
        <header>
          <h1>{nav[tab]}</h1>
          {tab === 0 && time && <small className="scanTime">{time} 扫描</small>}
          <div className="spacer" />
          {tab === 0 && (
            <>
              <div className="seg">
                {["快速清理", "深度清理"].map((x, i) => (
                  <button
                    title={
                      i
                        ? "增加旧日志、游戏缓存和自选临时目录。全盘查找请用文件管理"
                        : "仅检查已知的缓存与临时目录"
                    }
                    className={+opt.deep === i ? "active" : ""}
                    key={x}
                    onClick={() => {
                      if (i !== +opt.deep) rescan({ ...opt, deep: !!i });
                    }}
                  >
                    {x}
                  </button>
                ))}
              </div>
              <button
                className="primary"
                disabled={!!job}
                onClick={() => rescan(opt)}
              >
                <RefreshCw />
                {revision ? "重新扫描" : "开始扫描"}
              </button>
            </>
          )}
          {tab === 2 && (
            <button
              disabled={!!job}
              onClick={() => refresh().catch((e) => warn(String(e)))}
            >
              <RefreshCw />
              刷新
            </button>
          )}
          <button
            className="icon help"
            onClick={() => info(true)}
            title="关于清风"
          >
            <Info />
          </button>
        </header>
        {job && <JobProgress key={job} job={job} />}
        {lib.panel && (
          <div className="menuScreen" onClick={() => lib.showPanel(false)}>
            <div
              className="actionMenu bgMenu"
              onClick={(e) => e.stopPropagation()}
            >
              <strong>后台更新</strong>
              {(lib.busy || lib.status.running) && <IndexProgress />}
              {lib.status.paused ? (
                <button onClick={() => lib.control("resume")}>继续更新</button>
              ) : (
                <>
                  <button onClick={() => lib.control("15")}>
                    暂停 15 分钟
                  </button>
                  <button onClick={() => lib.control("60")}>暂停 1 小时</button>
                  <button onClick={() => lib.control("pause")}>
                    暂停到手动恢复
                  </button>
                </>
              )}
              <button
                onClick={() => {
                  go(3);
                  lib.showPanel(false);
                }}
              >
                后台设置
              </button>
              <button onClick={() => lib.showPanel(false)}>关闭</button>
            </div>
          </div>
        )}
        {tab === 4 && (
          <Overview lib={lib} disks={disks} go={go} vault={vaultSize} />
        )}
        {tab === 5 && (
          <Space
            lib={lib}
            disks={disks}
            go={go}
            protect={(p) => pathChange("protect", p)}
          />
        )}
        {warning && (
          <div className="notice">
            <Info />
            <span>{warning}</span>
            <button className="icon" onClick={() => warn("")}>
              <X />
            </button>
          </div>
        )}
        {tab === 0 && (
          <>
            <div className="overview">
              <section className="hero">
                <div className="cap">
                  {revision ? "扫描发现" : "快速清理检查"}
                  <span>
                    {revision ? num(data.length) + " 个文件" : "只读扫描"}
                  </span>
                </div>
                <div className="number">
                  {revision ? fmt(totalBytes).split(" ")[0] : "—"}{" "}
                  <span>{revision ? fmt(totalBytes).split(" ")[1] : ""}</span>
                </div>
                <div className="legend">
                  {["可重新生成", "按需选择", "运行中"].map((l, i) => (
                    <button
                      key={l}
                      title={"筛选" + l}
                      aria-pressed={scope === i}
                      className={scope === i ? "active" : ""}
                      onClick={() => setScope(scope === i ? -1 : i)}
                    >
                      <i className={"dot s" + i} />
                      {l}
                      <b>{fmt(totals[i])}</b>
                    </button>
                  ))}
                </div>
              </section>
              <div className="drives">
                {disks.map((d) => {
                  let on = opt.disks.includes(d.id);
                  let size = byDrive.get(d.id) ?? 0;
                  return (
                    <button
                      key={d.id}
                      className={"disk " + (on ? "on" : "")}
                      title={
                        (on ? "取消扫描此盘" : "加入扫描") +
                        "，已用 " +
                        Math.round(100 - (100 * d.free) / d.total) +
                        "%，总容量 " +
                        fmt(d.total)
                      }
                      onClick={() =>
                        rescan({
                          ...opt,
                          disks: on
                            ? opt.disks.filter((x) => x !== d.id)
                            : [...opt.disks, d.id],
                        })
                      }
                    >
                      <span
                        className="spaceRing"
                        style={{
                          background:
                            "conic-gradient(" +
                            (d.free / d.total < 0.1
                              ? "#df893a"
                              : d.system
                                ? "#4777ed"
                                : "#07978c") +
                            " " +
                            (100 - (100 * d.free) / d.total) +
                            "%,#e7eef8 0)",
                        }}
                      >
                        <span>{d.id}</span>
                      </span>
                      <div>
                        <div className="diskhead">
                          <strong>
                            {d.label || (d.system ? "系统盘" : "本地磁盘")}
                          </strong>
                          <small>
                            {on && revision
                              ? "找到 " + fmt(size)
                              : on
                                ? "就绪"
                                : "未扫描"}
                          </small>
                        </div>
                        <small>
                          {fmt(d.free)} 可用，共 {fmt(d.total)}
                        </small>
                      </div>
                      <Tick yes={on} />
                    </button>
                  );
                })}
              </div>
            </div>
            <div className="results cleanResults">
              <div className="filters">
                {["全部", ...Object.keys(glyphs)].map((k) => (
                  <button
                    key={k}
                    className={k === filter ? "active" : ""}
                    onClick={() => choose(k)}
                  >
                    {k}
                  </button>
                ))}
                <div className="spacer" />
                <label className="search">
                  <Search />
                  <input
                    placeholder="搜索应用"
                    ref={input}
                    value={q}
                    onChange={(e) => search(e.target.value)}
                  />
                  {q && (
                    <button
                      type="button"
                      className="icon"
                      aria-label="清空搜索"
                      onClick={() => search("")}
                    >
                      <X />
                    </button>
                  )}
                </label>
              </div>
              <div className="toolrow">
                <div className="pills">
                  {["", ...opt.disks].map((d) => (
                    <button
                      key={d}
                      onClick={() => focus(d)}
                      className={disk === d ? "current" : ""}
                    >
                      {d || "全部磁盘"}
                    </button>
                  ))}
                </div>
                <small>{visible.length} 项</small>
                <button
                  className="quiet scopeHelp"
                  aria-label="扫描说明"
                  title="磁盘清理仅检查已知目录"
                  onClick={() =>
                    warn(
                      "仅检查规则覆盖的目录。深度清理会增加旧日志、游戏缓存和自选临时目录。查找其他文件请前往文件管理。" +
                        (stats ? " 跳过 " + stats : ""),
                    )
                  }
                >
                  <Info />
                  <span>扫描说明</span>
                </button>
                <button
                  className="quiet fullScan"
                  onClick={() => {
                    lib.mode(3);
                    go(1);
                    reset();
                    warn("");
                  }}
                >
                  <FileSearch />
                  全盘找大文件
                </button>
                <div className="spacer" />
                <button
                  className="quiet"
                  title="仅追加当前筛选范围中的可重新生成"
                  disabled={!available.length}
                  onClick={() => {
                    change(
                      available.flatMap((g) => g.rows),
                      true,
                    );
                  }}
                >
                  <Sparkles />
                  选择可再生成的缓存
                </button>
              </div>
              <section className="scroll rows">
                {visible.map(({ first: i, rows, bytes }) => {
                  const I = glyphs[i.kind] || Database;
                  const n = counts.get(key(i)) ?? 0;
                  return (
                    <div
                      key={key(i)}
                      className={"row " + (n ? "marked" : "")}
                      onClick={() => review(rows, i.label, i.tip)}
                    >
                      <button
                        className="icon"
                        aria-label={"选择" + i.label}
                        disabled={i.busy}
                        onClick={(e) => {
                          e.stopPropagation();
                          change(rows, n < rows.length);
                        }}
                      >
                        <Tick
                          yes={n === rows.length}
                          half={n > 0 && n < rows.length}
                          disabled={i.busy}
                        />
                      </button>
                      <div
                        className={
                          "glyph k" + Object.keys(glyphs).indexOf(i.kind)
                        }
                      >
                        <I />
                      </div>
                      <div className="rowtext">
                        <strong>{i.label}</strong>
                        <small>
                          {drive(i)}　{num(rows.length)} 个文件{"　"}
                          {n
                            ? "已选 " + num(n) + " 个"
                            : i.busy
                              ? "退出应用后重新扫描"
                              : i.tip.split(/[。，]/)[0]}
                        </small>
                      </div>
                      <span className={"badge s" + status(i)}>
                        {["日常", "按需", "运行中"][status(i)]}
                      </span>
                      <b>{fmt(bytes)}</b>
                      <button aria-label="查看文件" className="icon">
                        <ChevronRight />
                      </button>
                    </div>
                  );
                })}
                {!visible.length && (
                  <Empty
                    title={revision ? "没有匹配文件" : "准备扫描"}
                    desc={
                      revision
                        ? "可清除筛选或切换深度清理。查找其他文件请使用文件管理。"
                        : "请选择磁盘并开始扫描。"
                    }
                  />
                )}
              </section>
            </div>
          </>
        )}
        {tab === 1 && !!disks.length && (
          <Files
            lib={lib}
            disks={disks}
            task={task}
            after={async () => {
              setAnalysis(undefined);
              setData([]);
              rev(0);
              pick(new Set());
              initialScan.current = false;
              await refresh();
            }}
            quick={
              <LargeView
                running={job === analysisLabel}
                disks={disks}
                result={analysis}
                analyze={analyze}
                notify={say}
                input={largeInput}
              />
            }
          />
        )}
        {tab === 0 && (
          <footer>
            <div>
              <strong>已选 {num(chosen.length)} 个文件</strong>
              <b>{fmt(chosenBytes)}</b>
              <small>
                {tab === 0 && selectedHere < chosen.length
                  ? "当前筛选隐藏了 " +
                    num(chosen.length - selectedHere) +
                    " 个已选文件。"
                  : "可还原，永久删除后释放空间"}
              </small>
            </div>
            <div className="spacer" />
            <button
              className="quiet"
              disabled={!chosen.length}
              onClick={() => pick(new Set())}
            >
              清空
            </button>
            <button
              disabled={!chosen.length}
              onClick={() =>
                review(chosen, "查看已选", "这里包含所有磁盘和分类的已选文件。")
              }
            >
              查看已选
            </button>
            <button
              className="primary"
              disabled={!chosen.length}
              onClick={() => confirm({ op: "hold", rows: chosen, token: "" })}
            >
              <ArchiveRestore />
              移入恢复区
            </button>
          </footer>
        )}

        {tab === 2 && (
          <div className="scroll">
            <div className="intro">
              <ArchiveRestore />
              <div>
                <h3>
                  可还原 {vault.reduce((n, x) => n + x.items.length, 0)}{" "}
                  项　占用 {fmt(vaultSize)}
                </h3>
                <small>永久删除后才释放空间。还原时保留原有同名文件。</small>
              </div>
            </div>
            <div className="recoveryTabs">
              {["可还原文件", "操作记录", "迁移记录"].map((x, i) => (
                <button
                  className="quiet"
                  aria-pressed={recovery === i}
                  key={x}
                  onClick={() => viewRecovery(i)}
                >
                  {x}
                </button>
              ))}
            </div>
            {recoveryMenu.node}
            {recovery === 0 &&
              vault.map((b) => (
                <section
                  className="panel pad"
                  key={b.token}
                  onContextMenu={(e) =>
                    recoveryMenu.open(e, b.drive + " 恢复区", [
                      [
                        "查看内容",
                        () =>
                          review(
                            b.items,
                            "管理可还原文件",
                            "选择要处理的项目",
                            b,
                          ),
                      ],
                      [
                        "还原到原位置",
                        () =>
                          confirm({
                            op: "restore",
                            token: b.token,
                            rows: b.items,
                          }),
                      ],
                      [
                        "永久删除…",
                        () =>
                          confirm({
                            op: "purge",
                            token: b.token,
                            rows: b.items,
                          }),
                      ],
                    ])
                  }
                >
                  <div className="tools">
                    <b>
                      {b.drive}　
                      {new Date(b.date * 1000).toLocaleString("zh-CN")}
                    </b>
                    <div className="spacer" />
                    <strong>
                      {num(b.items.length)} 项　{fmt(sum(b.items))}
                    </strong>
                  </div>
                  <p>
                    {Array.from(new Set(b.items.map((e) => e.label))).join(
                      "、",
                    )}
                  </p>
                  <div className="actions">
                    <button
                      onClick={() =>
                        review(
                          b.items,
                          "管理可还原文件",
                          "选择想要还原或永久删除的文件。",
                          b,
                        )
                      }
                    >
                      查看内容
                    </button>
                    <div className="spacer" />
                    {b.items[0]?.kind === "文件夹" && (
                      <button onClick={() => elsewhere(b)}>还原到…</button>
                    )}
                    <button
                      onClick={() =>
                        confirm({
                          op: "restore",
                          token: b.token,
                          rows: b.items,
                        })
                      }
                    >
                      <Undo2 />
                      {b.items[0]?.kind === "文件夹" ? "还原" : "还原整批"}
                    </button>
                    <button
                      className="red"
                      onClick={() =>
                        confirm({ op: "purge", token: b.token, rows: b.items })
                      }
                    >
                      <Trash2 />
                      {b.items[0]?.kind === "文件夹"
                        ? "永久删除"
                        : "永久删除整批"}
                    </button>
                  </div>
                </section>
              ))}
            {recovery === 0 && !vault.length && (
              <Empty
                title="恢复区是空的"
                desc="移入恢复区的文件和文件夹会显示在这里。"
              />
            )}
            {recovery === 1 && (
              <section className="panel">
                {hist.length ? (
                  hist.map((h, i) => (
                    <div className="row history" key={i}>
                      <History />
                      <strong>{h.op}</strong>
                      <small>{h.when}</small>
                      <div className="spacer" />
                      <span>{h.num} 项</span>
                      <b>{fmt(h.bytes)}</b>
                    </div>
                  ))
                ) : (
                  <p className="pad">尚无清理记录</p>
                )}
              </section>
            )}
            {recovery === 2 && <Transfers />}
          </div>
        )}
        {tab === 3 && (
          <div className="scroll settings">
            <SettingsPanel lib={lib} disks={disks} />
            <section className="panel pad">
              <h3>
                <ShieldCheck />
                文件保留期限
              </h3>
              <p>
                按最后修改时间判断。每条规则与这里的设置取更长的保留期。更改后重新扫描。
              </p>
              <div className="seg">
                {[0, 7, 14, 30, 90].map((days) => (
                  <button
                    key={days}
                    className={days === opt.days ? "active" : ""}
                    onClick={() => rescan({ ...opt, days })}
                  >
                    {days ? days + " 天" : "规则默认"}
                  </button>
                ))}
              </div>
            </section>
            {(["protect", "custom"] as const).map((k) => (
              <section key={k} className="panel pad">
                <div className="tools">
                  <h3>
                    {k === "protect" ? <FolderLock /> : <FolderPlus />}
                    {k === "protect" ? "保护目录" : "自定义临时目录"}
                  </h3>
                  <div className="spacer" />
                  <button
                    onClick={async () => {
                      const path = await invoke<string | null>("browse");
                      if (path) pathChange(k, path);
                    }}
                  >
                    <Plus />
                    添加目录
                  </button>
                </div>
                <p>
                  {k === "protect"
                    ? "扫描和暂存都跳过目录及其子目录。不会改变已移入恢复区的批次。"
                    : "仅在已选盘启用深度清理时扫描，最多深入四层。只检查超过 14 天的 .tmp / .temp 和超过 30 天的 .log 文件。"}
                </p>
                {opt[k].map((p) => (
                  <div className="row" key={p}>
                    <FolderOpen />
                    <span className="path">{p}</span>
                    <div className="spacer" />
                    <button
                      aria-label="移除规则"
                      onClick={() => pathChange(k, p, true)}
                    >
                      <Trash2 />
                    </button>
                  </div>
                ))}
              </section>
            ))}
            <section className="panel pad">
              <h3>
                <Sparkles />
                可重新生成
              </h3>
              <p>控制快捷选择包含的应用。取消后仍可在清理页手动选择。</p>
              <div className="wrap">
                {manual.map((label) => (
                  <button
                    key={label}
                    onClick={() => {
                      save({
                        ...opt,
                        ignore: opt.ignore.includes(label)
                          ? opt.ignore.filter((x) => x !== label)
                          : [...opt.ignore, label],
                      });
                      change(
                        data.filter((i) => i.label === label),
                        false,
                      );
                    }}
                  >
                    <Tick yes={!opt.ignore.includes(label)} />
                    {label}
                  </button>
                ))}
                {!manual.length && <small>扫描后列出可用的应用缓存。</small>}
              </div>
            </section>
            <section className="panel pad tools">
              <h3>
                <Layers />
                紧凑列表
              </h3>
              <div className="spacer" />
              <button onClick={() => save({ ...opt, compact: !opt.compact })}>
                <Tick yes={opt.compact} />
                一屏显示更多文件
              </button>
            </section>
            <section className="panel pad">
              <h3>磁盘与范围</h3>
              <p>
                自动识别当前电脑的本地固定磁盘。系统更新、回收站、游戏安装文件、聊天数据和下载文件不在默认清理范围。新接入磁盘可在此重新检测。
              </p>
              <button
                onClick={async () => {
                  if (locked.current) {
                    say("请在分析完成后重新检测磁盘");
                    return;
                  }
                  const ds = await refresh();
                  setAnalysis(undefined);
                  const disks = opt.disks.filter((id) =>
                    ds.some((d) => d.id === id),
                  );
                  rescan({
                    ...opt,
                    disks: disks.length ? disks : ds.map((d) => d.id),
                  });
                }}
              >
                <RefreshCw />
                重新检测并扫描
              </button>
            </section>
          </div>
        )}
      </main>
      {detail && (
        <Manager
          detail={detail}
          chosen={selected}
          close={() => show(undefined)}
          apply={(s) => {
            pick(s);
            show(undefined);
          }}
          act={confirm}
          protect={(p) => pathChange("protect", p)}
          notify={say}
        />
      )}
      {about && (
        <Modal close={() => info(false)}>
          <div className="about">
            <img src={logo} />
            <h2>清风清理</h2>
            <p>本地磁盘管理　Windows x64</p>
            <small>版本 {appVersion}</small>
          </div>
          <p>
            由 @Huayunong2 维护。Rust + Tauri 2 +
            React。扫描结果仅在本机处理，默认不勾选任何文件。
          </p>
          <p>
            本项目早期版本受到 BleachBit
            启发。此版本重新实现扫描与清理规则，使用独立恢复区，不读取旧版暂存记录。
          </p>
          <button onClick={() => invoke("author")}>
            <Github />
            @Huayunong2 <ExternalLink />
          </button>
        </Modal>
      )}
      {action && (
        <Modal close={() => confirm(undefined)}>
          <h2>
            {
              {
                hold: "确认移入恢复区？",
                restore: "还原所选文件？",
                purge: "永久删除所选文件？",
              }[action.op]
            }
          </h2>
          <p>
            {action.op === "hold"
              ? "包含其他筛选页上的选择。文件将暂存在原盘，暂不释放空间。请先保存工作并退出相关软件。"
              : action.op === "restore"
                ? "已存在同名文件或原目录缺失时，文件会保留在恢复区。"
                : "操作无法撤销，文件不会进入系统回收站。"}
          </p>
          <div className="confirmList">
            {[...new Set(action.rows.map(key))].map((k) => (
              <div className="tools" key={k}>
                <span>{k}</span>
                <div className="spacer" />
                <b>{fmt(sum(action.rows.filter((r) => key(r) === k)))}</b>
              </div>
            ))}
          </div>
          <div className="actions">
            <strong>
              {num(action.rows.length)} 项　{fmt(sum(action.rows))}
            </strong>
            <div className="spacer" />
            <button autoFocus onClick={() => confirm(undefined)}>
              取消
            </button>
            <button
              className={action.op === "purge" ? "danger" : "primary"}
              disabled={!!job}
              title={job ? "请等待大文件分析结束" : undefined}
              onClick={() => operate(action)}
            >
              {
                { hold: "确认移入", restore: "确认还原", purge: "永久删除" }[
                  action.op
                ]
              }
            </button>
          </div>
        </Modal>
      )}
      {prompt && (
        <Modal close={() => ask(undefined)}>
          <h2>{prompt.title}</h2>
          <p>{prompt.note}</p>
          <div className="actions">
            <div className="spacer" />
            <button autoFocus onClick={() => ask(undefined)}>
              取消
            </button>
            <button
              className="primary"
              onClick={() => {
                ask(undefined);
                prompt.ok();
              }}
            >
              确认
            </button>
          </div>
        </Modal>
      )}
      {message && <div className="toast">{message}</div>}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
