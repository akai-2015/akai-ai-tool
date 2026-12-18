import { useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  events,
  logOp,
  dlBusy,
  dlPaused,
  dlDone,
  dlFailed,
  type DownloadEvt,
  type HfFile,
  type HfRepo,
  type ModelFile,
  type RecModel,
} from "../api";
import { useApp, fmtSize } from "../appctx";
import { MODEL_FILTERS, REC_QUERIES, keywordOf, modelMatches, repoKind } from "../modelkind";
import { toast } from "../ui";
import { bench, getTps, putTps, tpsLevel } from "../perf";
import {
  clearHistory,
  dirOf,
  dropHistory,
  fmtWhen,
  pushHistory,
  readHistory,
  type DlRecord,
} from "../dlhistory";

type Tab = "rec" | "installed" | "download" | "history" | "import";

/** 仓库内文件 → 本机落盘路径（与后端 download::dest_for 的规则一致） */
const localDest = (modelsDir: string, repo: string, file: string) => {
  const dir = `${modelsDir.replace(/[\\/]+$/, "")}\\${repo.replace(/\//g, "__")}`;
  return `${dir}\\${file.split("/").slice(-1)[0]}`;
};

/** 投机解码的草稿/投影文件：不能当普通模型单独加载，只能配合主模型 */
const DRAFT_RE = /dspark|dflash|draft|eagle|mtp/i;
const isDraft = (s: string) => DRAFT_RE.test(s);
const isProj = (s: string) => /mmproj|projector/i.test(s);

/** 本机模型筛选：适合我的电脑 + 统一用途分类 */
const KIND_FILTERS = ["适合我的电脑", ...MODEL_FILTERS];

/** 1256938 → 125.7万，892 → 892 */
const fmtCount = (n: number) => {
  if (!n) return "0";
  if (n >= 10000) return `${(n / 10000).toFixed(1)}万`;
  return String(n);
};

const DL_FILTERS = MODEL_FILTERS;

const PARAM_RE = /(\d+(?:\.\d+)?)\s*[bB](?![a-zA-Z0-9])/;
const BPP: [RegExp, number][] = [
  [/bf16|f16|fp16/i, 2],
  [/q8|q9/i, 1.06],
  [/q6/i, 0.82],
  [/q5/i, 0.72],
  [/q4|iq4/i, 0.59],
  [/q3|iq3/i, 0.46],
  [/q2|iq2|iq1/i, 0.34],
];

/** 只从仓库名粗估参数量和显存，够用来判断「能不能塞进你的卡」 */
const estimateOf = (id: string) => {
  const seg = id.split("/").pop() || id;
  const m = seg.match(PARAM_RE);
  const params = m ? parseFloat(m[1]) : 0;
  const bpp = BPP.find(([re]) => re.test(seg))?.[1] ?? 0.59;
  const sizeGb = params * bpp;
  const vramGb = sizeGb ? sizeGb * 1.15 + 0.8 : 0;
  return { params, sizeGb, vramGb };
};

export default function Models() {
  const { env, tick, settings, refresh, goto, setFocusModel, dlIntent } = useApp();
  const [tab, setTab] = useState<Tab>("rec");
  const [filter, setFilter] = useState("适合我的电脑");
  const [recs, setRecs] = useState<RecModel[]>([]);
  const [dls, setDls] = useState<Record<string, DownloadEvt>>({});
  const [source, setSource] = useState<"hf" | "ms">("hf");
  const [q, setQ] = useState("");
  const [repos, setRepos] = useState<HfRepo[]>([]);
  const [repo, setRepo] = useState<HfRepo | null>(null);
  const [repoSrc, setRepoSrc] = useState<"hf" | "ms">("hf");
  const [files, setFiles] = useState<HfFile[]>([]);
  const [chosen, setChosen] = useState<Record<string, HfFile>>({});
  const [searching, setSearching] = useState(false);
  const [importPath, setImportPath] = useState("");
  const [importList, setImportList] = useState<ModelFile[]>([]);
  const [selectedRec, setSelectedRec] = useState<string>("");
  const [dlFilter, setDlFilter] = useState("全部");
  const [dlSort, setDlSort] = useState("相关度");
  const [benchId, setBenchId] = useState("");
  const [recRepos, setRecRepos] = useState<(HfRepo & { src: "hf" | "ms" })[]>([]);
  const [recLoading, setRecLoading] = useState(false);
  const [hist, setHist] = useState<DlRecord[]>(() => readHistory());
  /** 仓库文件 → 本机是否已经有了（key 用仓库内路径） */
  const [have, setHave] = useState<Record<string, boolean>>({});
  /** 下载记录里的文件是否还在本机（路径 → 是否缺失） */
  const [gone, setGone] = useState<Record<string, boolean>>({});
  /** 下载任务 key → 来源信息，完成时用来写下载记录 */
  const dlMeta = useRef<Record<string, { repo: string; file: string; sizeMb: number; src: "hf" | "ms" }>>({});
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const recCache = useRef<Record<string, (HfRepo & { src: "hf" | "ms" })[]>>({});
  const timer = useRef<number>(0);
  const totalVram = (env?.gpu.vram_total ?? 0) / 1024; // GB

  // 推荐模型：实时从 HuggingFace 和魔搭拉，按用途分组缓存
  useEffect(() => {
    if (tab !== "rec") return;
    const cached = recCache.current[filter];
    if (cached) {
      setRecRepos(cached);
      return;
    }
    const qs = REC_QUERIES[filter] ?? REC_QUERIES["对话"];
    let alive = true;
    setRecLoading(true);
    setRecRepos([]);
    (async () => {
      const tasks = qs.flatMap((qq) => [
        api.hfSearch(qq).then((l) => l.map((r) => ({ ...r, src: "hf" as const }))).catch(() => []),
        api.msSearch(qq).then((l) => l.map((r) => ({ ...r, src: "ms" as const }))).catch(() => []),
      ]);
      const all = (await Promise.all(tasks)).flat();
      const seen = new Set<string>();
      const merged = all
        .filter((r) => {
          const k = r.id.toLowerCase();
          if (!k.includes("/") || seen.has(k)) return false;
          seen.add(k);
          return true;
        })
        .sort((a, b) => b.downloads - a.downloads);
      if (!alive) return;
      recCache.current[filter] = merged;
      setRecRepos(merged);
      setRecLoading(false);
    })();
    return () => {
      alive = false;
    };
  }, [tab, filter]);

  useEffect(() => {
    if (tab !== "rec") return;
    api.recommendModels().then(setRecs).catch(() => setRecs([]));
  }, [tab]);

  useEffect(() => {
    const un = events.onDownload((p) => {
      setDls((d) => {
        const old = d[p.key];
        // 进度事件里的 msg 只有出问题时才带文字，别把文件名冲掉
        return { ...d, [p.key]: { ...p, msg: p.msg || old?.msg || p.path } };
      });
      if (dlDone(p.status)) {
        const base = (p.path || p.msg || "").split(/[\\/]/).filter(Boolean).slice(-1)[0] || "模型";
        const meta = dlMeta.current[p.key];
        // 1) 写下载记录
        if (p.path) {
          setHist(
            pushHistory({
              key: p.key,
              repo: meta?.repo || "",
              file: meta?.file || p.msg || base,
              name: base,
              sizeMb: (p.total || (meta?.sizeMb || 0) * 1048576) / 1048576,
              src: meta?.src || "hf",
              path: p.path,
              at: Date.now(),
            })
          );
        }
        // 2) 新 gguf 要先重写 preset 才进模型列表，所以重启一次服务，然后自动加载
        //    投影文件、投机解码草稿模型单独加载必然失败，跳过
        const proj = isProj(base);
        const draft = isDraft(base);
        void (async () => {
          try {
            const list0 = await api.listModels().catch(() => []);
            const find = (l: typeof list0) =>
              l.find((m) => m.path.toLowerCase() === (p.path || "").toLowerCase()) ||
              l.find((m) => (m.path.split(/[\\/]/).pop() || "").toLowerCase() === base.toLowerCase());
            let hit = proj || draft ? undefined : find(list0);
            if (!hit && !proj && !draft) {
              await api.serviceRestart();
              const list1 = await api.listModels().catch(() => []);
              hit = find(list1);
            }
            await refresh();
            if (proj) {
              toast(`下载完成：${base}（视觉投影文件，跟着主模型一起用，不单独加载）`);
              return;
            }
            if (draft) {
              toast(`下载完成：${base}（投机解码草稿模型，要配合主模型用，不能单独加载）`);
              return;
            }
            if (!hit) {
              toast(`下载完成：${base}，已加入「已安装」`);
              return;
            }
            const cap = settingsRef.current?.max_loaded || 1;
            const loaded = list0.filter((m) => m.status === "loaded").length;
            if (cap > 0 && loaded >= cap) {
              toast(`下载完成：${base}；已挂满 ${cap} 个模型，去「运行」页加载它`);
              return;
            }
            toast(`下载完成，正在加载 ${hit.display || hit.id}…`);
            await api.loadModel(hit.id);
            toast(`已自动加载：${hit.display || hit.id}`);
            await refresh();
          } catch (e) {
            toast(`下载完成：${base}（自动加载失败：${String(e)}）`);
          }
        })();
      }
      if (dlFailed(p.status)) toast(`下载失败：${p.msg || "网络中断"}`);
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  // 打开仓库后核对：这些文件本机是不是已经下过（落盘规则与后端一致，直接问后端要真实结果）
  useEffect(() => {
    if (!repo || !files.length) return;
    const dir = settingsRef.current?.models_dir || "D:\\AI-Models";
    const installed = env?.models ?? [];
    let alive = true;
    const next: Record<string, boolean> = {};
    (async () => {
      for (const f of files) {
        const base = f.path.split("/").slice(-1)[0];
        const hit = installed.some((m) => (m.file_name || "").toLowerCase() === base.toLowerCase());
        next[f.path] = hit || (await api.pathExists(localDest(dir, repo.id, f.path)).catch(() => false));
      }
      if (alive) setHave(next);
    })();
    return () => {
      alive = false;
    };
  }, [repo, files, env]);

  useEffect(() => {
    setSelectedRec("");
  }, [selectedRec && tab]);

  // 进下载记录页时核对文件还在不在（被删的就标出来，避免点了没反应）
  useEffect(() => {
    if (tab !== "history" || !hist.length) return;
    let alive = true;
    (async () => {
      const next: Record<string, boolean> = {};
      for (const h of hist) next[h.path] = !(await api.pathExists(h.path).catch(() => true));
      if (alive) setGone(next);
    })();
    return () => {
      alive = false;
    };
  }, [tab, hist.length]);

  // 推荐结果只留装得进本机显存的：先保证「适合我」，再按能占满卡 + 下载量排
  const recFit = useMemo(() => {
    const cap = totalVram ? totalVram * 0.92 : 0;
    const base = recRepos.filter(
      (r) => filter === "适合我的电脑" || modelMatches(repoKind(r.id), r.id, filter)
    );
    const fit: typeof base = [];
    const over: typeof base = [];
    for (const r of base) {
      const v = estimateOf(r.id).vramGb;
      (!cap || !v || v <= cap ? fit : over).push(r);
    }
    const used = fit.length ? fit : over;
    // 排序 = 下载热度（主）+ 能不能用满这张卡（次），避免冷门大模型压过热门合适款
    const score = (r: (typeof used)[number]) => {
      const v = estimateOf(r.id).vramGb;
      const fill = cap ? Math.min(v / cap, 1) : 0;
      return Math.log10(r.downloads + 1) * 0.65 + fill * 0.35;
    };
    const sorted = [...used].sort((a, b) => score(b) - score(a));
    // 同一仓库名的不同镜像/搬运只留下载量最高的那个，避免一排同名卡片
    const seenName = new Set<string>();
    const uniq = sorted.filter((r) => {
      const k = (r.id.split("/").pop() || r.id).toLowerCase();
      if (seenName.has(k)) return false;
      seenName.add(k);
      return true;
    });
    return { list: uniq.slice(0, 12), total: base.length, fitCount: fit.length, overCount: over.length };
  }, [recRepos, filter, totalVram]);

  const targetModel = (r: RecModel) => {
    const key = r.name.toLowerCase().replace(/[^a-z0-9.]/g, "").slice(0, 6);
    return env?.models.find((m) => {
      const n = m.name.toLowerCase().replace(/[^a-z0-9.]/g, "");
      return m.quant.toLowerCase() === r.quant.toLowerCase() && n.includes(key);
    });
  };

  const doSearch = async (text?: string) => {
    const term = (text ?? q).trim();
    if (!term) return;
    setSearching(true);
    setRepo(null);
    setRepos([]);
    try {
      const search = async () => (source === "hf" ? api.hfSearch(term) : api.msSearch(term));
      let list = await search();
      // HF 偶尔返回空列表（限流/抖动），再试一次
      if (!list.length) {
        await new Promise((r) => setTimeout(r, 1200));
        list = await search();
      }
      setRepos(list);
      if (!list.length) toast(`没搜到「${term}」，换个词或换魔搭试试`);
    } catch (e) {
      toast(String(e));
    }
    setSearching(false);
  };

  const openRepo = async (r: HfRepo, src?: "hf" | "ms") => {
    const useSrc = src ?? source;
    if (src && src !== source) setSource(src);
    setRepoSrc(useSrc);
    setRepo(r);
    setFiles([]);
    setChosen({});
    try {
      const f = useSrc === "hf" ? await api.hfFiles(r.id) : await api.msFiles(r.id);
      setFiles(f);
    } catch (e) {
      toast(String(e));
    }
  };

  /** 推荐卡片点「查看文件」：切到搜索下载页并把仓库文件列表打开 */
  const viewFiles = async (r: HfRepo, src: "hf" | "ms") => {
    setTab("download");
    await openRepo(r, src);
  };

  /** 统一的起下载入口：登记来源信息（写下载记录用）+ 建一条内存进度 */
  const beginDownload = async (repoId: string, file: string, size: number, src: "hf" | "ms") => {
    const key = await api.hfDownload(repoId, file, src);
    dlMeta.current[key] = { repo: repoId, file, sizeMb: size / 1048576, src };
    setDls((d) => ({
      ...d,
      [key]: { key, status: "连接中", done: 0, total: size, pct: 0, speed: 0, path: "", msg: file },
    }));
    return key;
  };

  const startDownload = async (r: HfRepo, f: HfFile) => {
    try {
      await beginDownload(r.id, f.path, f.size, repoSrc);
      toast("已开始下载，进度见上方下载列表");
    } catch (e) {
      toast(String(e));
    }
  };

  /** 概览 / 推荐卡点「去下载 / 查看」：带着仓库和量化跳过来，这里直接打开文件列表并按需开下 */
  const handledIntent = useRef(0);
  useEffect(() => {
    if (!dlIntent || dlIntent.t === handledIntent.current) return;
    handledIntent.current = dlIntent.t;
    (async () => {
      const src = dlIntent.src;
      setTab("download");
      setSource(src);
      setRepoSrc(src);
      setRepo({ id: dlIntent.repo, downloads: 0, likes: 0, updated: "" });
      setFiles([]);
      setChosen({});
      try {
        const list = src === "hf" ? await api.hfFiles(dlIntent.repo) : await api.msFiles(dlIntent.repo);
        setFiles(list);
        const hit =
          list.find((f) => f.quant.toLowerCase() === (dlIntent.quant || "").toLowerCase()) ??
          [...list].sort((a, b) => b.size - a.size)[0];
        if (hit) setChosen((c) => ({ ...c, [dlIntent.repo]: hit }));
        if (!dlIntent.auto) return;
        if (!hit) {
          toast("这个仓库里没有可下载的 gguf");
          return;
        }
        await beginDownload(dlIntent.repo, hit.path, hit.size, src);
        toast(`已开始下载 ${hit.path.split("/").slice(-1)[0]}`);
      } catch (e) {
        toast(`打开 ${dlIntent.repo} 失败：${String(e)}`);
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dlIntent]);

  const chooseQuant = (r: RecModel, f: HfFile) => {
    setChosen((c) => ({ ...c, [r.repo]: f }));
  };

  const downloadRec = async (r: RecModel) => {
    const f = chosen[r.repo];
    try {
      if (f) {
        await beginDownload(r.repo, f.path, f.size, "hf");
        return;
      }
      const list = await api.hfFiles(r.repo);
      const hit =
        list.find((x) => x.quant.toLowerCase() === r.quant.toLowerCase()) ??
        list.sort((a, b) => b.size - a.size)[0];
      if (!hit) return toast("这个仓库没有可下载的 gguf");
      await beginDownload(r.repo, hit.path, hit.size, "hf");
    } catch (e) {
      toast(String(e));
    }
  };

  const importOne = async () => {
    if (!importPath.trim()) return toast("填一个 gguf 的完整路径");
    try {
      const m = await api.ggufPeek(importPath.trim());
      setImportList((l) => [m, ...l.filter((x) => x.path !== m.path)]);
      toast(`已识别：${m.name} · ${m.kind}`);
    } catch (e) {
      toast(String(e));
    }
  };

  const measure = async (model: string) => {
    setBenchId(model);
    try {
      const gw = await api.gatewayState();
      if (!gw.running) return toast("先到「运行」页启动模型服务");
      const st = await api.listModels();
      const hit = st.find((m) => m.id === model || m.path === model || m.display === model);
      if (hit && hit.status !== "loaded") {
        toast(`正在加载 ${hit.display || hit.id}…`);
        try {
          await api.loadModel(hit.id);
        } catch (le) {
          toast(`加载失败：${String(le)}｜显存可能不够，去「占用」页一键清理后再测`);
          setBenchId("");
          return;
        }
      }
      const t = await bench(model, gw.port);
      putTps(model, t);
      toast(`实测 ${t.toFixed(1)} tok/s`);
    } catch (e) {
      toast(String(e));
    }
    setBenchId("");
  };

  const installed = useMemo(() => env?.models ?? [], [env]);
  const shown = installed.filter((m) =>
    filter === "适合我的电脑"
      ? !totalVram || m.size_mb / 1024 <= totalVram * 0.9
      : modelMatches(m.kind, m.name, filter)
  );
  const repoShown = useMemo(() => {
    const list = repos.filter((r) => dlFilter === "全部" || repoKind(r.id) === dlFilter);
    if (dlSort === "下载最多") return [...list].sort((a, b) => b.downloads - a.downloads);
    if (dlSort === "最多收藏") return [...list].sort((a, b) => b.likes - a.likes);
    if (dlSort === "最近更新") return [...list].sort((a, b) => (b.updated || "").localeCompare(a.updated || ""));
    return list;
  }, [repos, dlFilter, dlSort]);

  const running = (path: string) =>
    (tick?.models ?? []).find((m) => m.id === path || m.id.endsWith(path.split("\\").slice(-1)[0]));

  const dlList = Object.values(dls).filter((d) => dlBusy(d.status) || dlPaused(d.status));

  return (
    <div className="page">
      <div className="page-h">
        <h1>模型</h1>
        <div className="row">
          <button className="btn sm" onClick={() => setTab("import")}>
            导入本地 GGUF
          </button>
          <button
            className="btn sm"
            onClick={async () => {
              await api.scanModels();
              await refresh();
              toast("已重新扫描模型目录");
            }}
          >
            刷新列表
          </button>
        </div>
      </div>

      <div className="tabs">
        <button className={tab === "rec" ? "on" : ""} onClick={() => setTab("rec")}>
          推荐模型
        </button>
        <button className={tab === "installed" ? "on" : ""} onClick={() => setTab("installed")}>
          已安装（{installed.length}）
        </button>
        <button className={tab === "history" ? "on" : ""} onClick={() => setTab("history")}>
          下载记录{hist.length ? `（${hist.length}）` : ""}
        </button>
        <button className={tab === "download" ? "on" : ""} onClick={() => setTab("download")}>
          搜索 HuggingFace / 魔搭
        </button>
        <button className={tab === "import" ? "on" : ""} onClick={() => setTab("import")}>
          导入本地
        </button>
      </div>

      {(tab === "rec" || tab === "installed") && (
        <div className="filters">
          {KIND_FILTERS.map((f) => (
            <button key={f} className={`chip ${filter === f ? "on" : ""}`} onClick={() => setFilter(f)}>
              {f}
            </button>
          ))}
        </div>
      )}

      {tab === "rec" && (
        <>
        {recFit.total > 0 && (
          <div className="rec-note">
            只推荐装得进你 {totalVram ? totalVram.toFixed(0) : "本机"}GB 显存的模型
            {recFit.overCount > 0 && recFit.fitCount > 0 ? `（另有 ${recFit.overCount} 个偏大的已隐藏）` : ""}
            {recFit.list.length < recFit.total ? ` · 显示 ${recFit.list.length} / ${recFit.total} 个` : ` · 共 ${recFit.total} 个`}
          </div>
        )}
        <div className="mgrid">
          {recFit.list.map((r) => {
              const e = estimateOf(r.id);
              const fit = !e.vramGb ? "未知" : e.vramGb < totalVram * 0.9 ? "流畅" : e.vramGb < totalVram ? "够用" : "偏慢";
              return (
                <div className="mcard" key={r.src + r.id}>
                  <div className="t">
                    <h3 title={r.id}>{r.id.split("/").pop()}</h3>
                    <span className="tag">{repoKind(r.id)}</span>
                  </div>
                  <div className="sub">
                    {r.id} · {r.src === "hf" ? "HuggingFace" : "魔搭"}
                  </div>
                  <div className="desc">
                    下载 {fmtCount(r.downloads)} · ★ {fmtCount(r.likes)} · 更新 {r.updated || "未知"}
                    {e.params ? ` · 约${e.params}B，估 ${e.vramGb.toFixed(1)} GB 显存` : " · 显存待查"}
                  </div>
                  <div className="foot">
                    {fit === "未知" ? (
                      <span className="tag">显存待查</span>
                    ) : (
                      <span className={`tier ${fit === "流畅" ? "fast" : fit === "够用" ? "ok" : "slow"}`}>
                        {fit === "流畅" ? "适合你" : fit === "够用" ? "够用" : "偏大"}
                      </span>
                    )}
                    <button className="btn sm" onClick={() => viewFiles(r, r.src)}>
                      查看文件
                    </button>
                  </div>
                </div>
              );
            })}
          {recLoading && <div className="empty">正在从 HuggingFace 和魔搭拉推荐…</div>}
          {!recLoading && recRepos.length === 0 && (
            <div className="empty">没拉到推荐仓库，检查网络，或去「搜索 HuggingFace / 魔搭」自己搜</div>
          )}
          {!recLoading && recRepos.length > 0 && recFit.total === 0 && (
            <div className="empty">
              「{filter}」这类暂时没有装得进 {totalVram.toFixed(0)}GB 显存的模型，换个用途看看
            </div>
          )}
        </div>
        </>
      )}

      {tab === "installed" && (
        <div className="mgrid">
          {shown.map((m) => {
            const rt = running(m.path);
            const sp = isDraft(m.file_name || m.name) || isProj(m.path);
            return (
              <div className="mcard" key={m.path}>
                <div className="t">
                  <h3 title={m.name}>{m.name}</h3>
                  <span className="tag">{m.kind}</span>
                </div>
                <div className="sub">
                  {m.quant || "未知量化"} · {fmtSize(m.size_mb)} {m.mmproj ? "· 含视觉投影" : ""}
                  {isDraft(m.file_name || m.name) ? " · 草稿模型" : ""}
                  {isProj(m.path) ? " · 视觉投影" : ""}
                </div>
                <div className="desc" title={m.path}>
                  {m.path}
                </div>
                <div className="foot">
                  {(() => {
                    if (sp) return <span className="tag" title="草稿 / 投影文件跟着主模型跑，自身不可单独测速">—</span>;
                    const saved = getTps(m.path);
                    const live = rt?.status === "loaded" ? Math.round(rt.tps) : 0;
                    const tps = live || saved;
                    if (!tps) return <span className="tag">速度未测</span>;
                    return (
                      <span className={`tier ${tpsLevel(tps)}`} title={live ? "实时速度" : "上次实测速度"}>
                        {live ? `运行中 · ${live}` : `实测 · ${Math.round(tps)}`} tok/s
                      </span>
                    );
                  })()}
                  <div className="row" style={{ gap: 5 }}>
                    <button
                      className="btn ghost sm"
                      disabled={benchId === m.path || sp}
                      title={sp ? "草稿 / 投影文件不能单独加载，测速没有意义" : "实测一下 tok/s"}
                      onClick={() => measure(m.path)}
                    >
                      {benchId === m.path ? "测速中…" : "测速"}
                    </button>
                    {isDraft(m.file_name || m.name) ? (
                      <span className="tag" title="投机解码的草稿模型，要配合主模型使用，单独加载会失败">
                        草稿·需配合主模型
                      </span>
                    ) : isProj(m.path) ? (
                      <span className="tag" title="视觉投影文件，跟随主模型一起加载">
                        投影·跟随主模型
                      </span>
                    ) : (
                      <button
                        className="btn sm"
                        onClick={() => {
                          setFocusModel(m.path);
                          goto("run");
                        }}
                      >
                        运行
                      </button>
                    )}
                    <button className="btn ghost sm" onClick={() => api.fsOpen(m.path)}>
                      打开
                    </button>
                    {rt?.status === "loaded" && (
                      <button className="btn ghost sm" onClick={() => api.unloadModel(m.path)}>
                        卸载
                      </button>
                    )}
                    <button
                      className="btn ghost sm"
                      title="删除模型文件"
                      onClick={async () => {
                        if (!confirm(`确认删除模型文件？\n${m.file_name}\n${fmtSize(m.size_mb)}`)) return;
                        try {
                          await api.deleteModelFile(m.path);
                          await refresh();
                          toast("已删除");
                        } catch (e) {
                          toast(String(e));
                        }
                      }}
                    >
                      删除
                    </button>
                  </div>
                </div>
              </div>
            );
          })}
          {shown.length === 0 && (
            <div className="empty">这个筛选下还没有模型，去「搜索 HuggingFace / 魔搭」下载一个</div>
          )}
        </div>
      )}

      {tab === "history" && (
        <div className="stack">
          <div className="card big">
            <div className="spread" style={{ marginBottom: hist.length ? 6 : 0 }}>
              <div>
                <h3>下载记录{hist.length ? ` · ${hist.length} 条` : ""}</h3>
                <div className="muted" style={{ marginTop: 3 }}>
                  下过的模型都记在这里，换电脑或清空模型目录后还能照单重新下载；记录只存在本机。
                </div>
              </div>
              {hist.length > 0 && (
                <button
                  className="btn ghost sm"
                  onClick={() => {
                    if (!confirm("清空下载记录？（不会删除已下载的模型文件）")) return;
                    setHist(clearHistory());
                    logOp("下载", "清空下载记录");
                    toast("下载记录已清空");
                  }}
                >
                  清空记录
                </button>
              )}
            </div>
            {hist.map((h) => {
              const local = installed.find((m) => (m.file_name || "").toLowerCase() === h.name.toLowerCase());
              const lost = gone[h.path];
              return (
                <div className="hrow" key={h.path}>
                  <div className="rn">
                    <b title={h.path}>{h.name}</b>
                    <div className="muted" title={h.path}>
                      {h.repo || "本地/来源未知"} · {fmtWhen(h.at)} · {fmtSize(h.sizeMb)}
                    </div>
                  </div>
                  <div className="row" style={{ gap: 5 }}>
                    {lost ? <span className="tag">文件已删除</span> : <span className="tag ok">已下载</span>}
                    {local && !lost && (
                      <button
                        className="btn sm"
                        onClick={() => {
                          setFocusModel(local.path);
                          goto("run");
                        }}
                      >
                        运行
                      </button>
                    )}
                    {!lost && (
                      <button className="btn ghost sm" onClick={() => api.openPath(dirOf(h.path))}>
                        打开目录
                      </button>
                    )}
                    {!!h.repo && (
                      <button
                        className="btn ghost sm"
                        onClick={async () => {
                          try {
                            await beginDownload(h.repo, h.file, h.sizeMb * 1048576, h.src || "hf");
                            setTab("download");
                            toast(`重新下载：${h.name}`);
                          } catch (e) {
                            toast(String(e));
                          }
                        }}
                      >
                        重新下载
                      </button>
                    )}
                    <button
                      className="btn ghost sm"
                      title="只删这条记录，不动文件"
                      onClick={() => {
                        setHist(dropHistory(h.path));
                        logOp("下载", `删除下载记录 ${h.name}`);
                      }}
                    >
                      删记录
                    </button>
                  </div>
                </div>
              );
            })}
            {hist.length === 0 && (
              <div className="empty">还没有下载记录，去「搜索 HuggingFace / 魔搭」下一个试试</div>
            )}
          </div>
        </div>
      )}

      {tab === "download" && (
        <div className="stack">
          <div className="card pad">
            <div className="row field-row" style={{ marginBottom: 10 }}>
              <div className="seg">
                <button className={source === "hf" ? "on" : ""} onClick={() => setSource("hf")}>
                  HuggingFace
                </button>
                <button className={source === "ms" ? "on" : ""} onClick={() => setSource("ms")}>
                  魔搭 ModelScope
                </button>
              </div>
              <input
                type="search"
                placeholder={
                  source === "hf"
                    ? "搜用途或模型名：embedding、rerank、whisper、Qwen3 27B"
                    : "搜魔搭，例如 Qwen3-8B-GGUF、bge-m3"
                }
                value={q}
                onChange={(e) => setQ(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && doSearch()}
              />
              <button className="btn primary sm" onClick={() => doSearch()} disabled={searching}>
                {searching ? "搜索中…" : "搜索"}
              </button>
            </div>
            <div className="filters" style={{ margin: "0 0 8px", alignItems: "center" }}>
              {DL_FILTERS.map((f) => (
                <button
                  key={f}
                  className={`chip ${dlFilter === f ? "on" : ""}`}
                  onClick={() => {
                    setDlFilter(f);
                    const kw = keywordOf[f];
                    const left = f === "全部" ? repos.length : repos.filter((r) => repoKind(r.id) === f).length;
                    if (kw && left === 0) {
                      setQ(kw);
                      doSearch(kw);
                    }
                  }}
                >
                  {f}
                </button>
              ))}
              <span style={{ flex: 1 }} />
              <span className="muted" style={{ fontSize: 12 }}>排序</span>
              <select className="mini" value={dlSort} onChange={(e) => setDlSort(e.target.value)}>
                {["相关度", "下载最多", "最近更新", "最多收藏"].map((s) => (
                  <option key={s} value={s}>{s}</option>
                ))}
              </select>
            </div>
            <div className="muted">
              {source === "hf"
                ? "从 HuggingFace 搜索 gguf 仓库；用途筛选按仓库名自动归类，嵌入/向量、重排、语音都能单独看。"
                : "魔搭是国内直连，下载更快；用途筛选按仓库名自动归类。"}
            </div>
          </div>

          {dlList.length > 0 && (
            <div className="card big" style={{ marginBottom: 12 }}>
              <div className="spread" style={{ marginBottom: 8 }}>
                <h3>正在下载 {dlList.length}</h3>
                <span className="muted">进度实时刷新</span>
              </div>
              {dlList.map((d) => (
                <div className="dlrow" key={d.key}>
                  <div className="nm" title={d.msg}>
                    {d.msg.split(/[\\/]/).slice(-1)[0] || d.key}
                  </div>
                  <div className="progress">
                    <i style={{ width: `${Math.max(1, d.pct)}%` }} />
                  </div>
                  <div className="sp">
                    {dlPaused(d.status)
                      ? "已暂停"
                      : d.status === "连接中" || d.status === "续传中"
                      ? `${d.status}…`
                      : `${d.pct.toFixed(0)}% · ${(d.speed / 1024 / 1024).toFixed(1)} MB/s`}
                  </div>
                  <button className="btn ghost sm" onClick={() => api.cancelDownload(d.key)}>
                    {dlPaused(d.status) ? "移除" : "取消"}
                  </button>
                </div>
              ))}
            </div>
          )}

          {repo ? (
            <div className="card big">
              <div className="spread" style={{ marginBottom: 10 }}>
                <div>
                  <h3>{repo.id}</h3>
                  <div className="muted">
                    下载 {fmtCount(repo.downloads)} · 收藏 {fmtCount(repo.likes)} · 更新 {repo.updated || "未知"} ·{" "}
                    {repoSrc === "hf" ? "HuggingFace" : "魔搭"}
                  </div>
                </div>
                <button className="btn sm" onClick={() => setRepo(null)}>
                  返回列表
                </button>
              </div>
              <div className="rlist" style={{ marginTop: 0 }}>
                {files.map((f) => (
                  <div className="rrow" key={f.path} style={{ gridTemplateColumns: "1fr 90px 110px auto" }}>
                    <div className="rn">
                      <b>{f.path.split("/").slice(-1)[0]}</b>
                      <div className="muted">{f.path}</div>
                    </div>
                    <div className="rt">{f.gb.toFixed(2)} GB</div>
                    <div className="rd muted" title={isDraft(f.path) ? "投机解码草稿模型，需要配合主模型使用" : isProj(f.path) ? "视觉投影文件，跟随主模型加载" : undefined}>
                      {isDraft(f.path) ? "草稿模型·需配合主模型" : isProj(f.path) ? "视觉投影·跟随主模型" : f.verdict}
                    </div>
                    {(() => {
                      const dl = Object.values(dls).find((d) => d.msg === f.path);
                      const base = f.path.split("/").slice(-1)[0];
                      const local = installed.find((m) => (m.file_name || "").toLowerCase() === base.toLowerCase());
                      const dest = localDest(settings?.models_dir || "D:\\AI-Models", repo.id, f.path);
                      if (!dl && (have[f.path] || (local && dlDone("完成")))) {
                        return (
                          <div className="dl-inline">
                            <span className="tag ok">已下载</span>
                            {local ? (
                              <button
                                className="btn sm"
                                onClick={() => {
                                  setFocusModel(local.path);
                                  goto("run");
                                }}
                              >
                                运行
                              </button>
                            ) : (
                              <button className="btn ghost sm" onClick={() => api.openPath(dirOf(dest))}>
                                打开目录
                              </button>
                            )}
                          </div>
                        );
                      }
                      if (!dl) {
                        return (
                          <button className="btn primary sm" onClick={() => startDownload(repo, f)}>
                            下载
                          </button>
                        );
                      }
                      const ok = dlDone(dl.status);
                      const bad = dlFailed(dl.status);
                      return (
                        <div className="dl-inline">
                          <div className="progress">
                            <i style={{ width: `${ok ? 100 : Math.max(1, dl.pct)}%` }} />
                          </div>
                          <span className="pc">
                            {ok
                              ? "已完成"
                              : bad
                              ? "失败"
                              : dlPaused(dl.status)
                              ? "已暂停"
                              : dl.status === "连接中" || dl.status === "续传中"
                              ? dl.status
                              : `${dl.pct.toFixed(0)}%`}
                          </span>
                          {!ok && (
                            <button className="btn ghost sm" onClick={() => api.cancelDownload(dl.key)}>
                              取消
                            </button>
                          )}
                        </div>
                      );
                    })()}
                  </div>
                ))}
                {files.length === 0 && <div className="empty">这个仓库里没有 gguf 文件</div>}
              </div>
            </div>
          ) : (
            <div className="rlist">
              {repoShown.map((r) => (
                <div className="rrow clickable" key={r.id} style={{ gridTemplateColumns: "1fr 84px 106px auto" }} onClick={() => openRepo(r)}>
                  <div className="rn">
                    <b>{r.id}</b>
                    <div className="muted">
                      下载 {fmtCount(r.downloads)} · ★ {fmtCount(r.likes)} · 更新 {r.updated || "未知"}
                    </div>
                  </div>
                  <span className={`tag`}>{repoKind(r.id)}</span>
                  <div className="rt">{source === "hf" ? "HuggingFace" : "魔搭"}</div>
                  <button
                    className="btn sm"
                    onClick={(e) => {
                      e.stopPropagation();
                      openRepo(r);
                    }}
                  >
                    查看文件
                  </button>
                </div>
              ))}
              {repos.length === 0 && !searching && (
                <div className="empty">
                  {q.trim() ? `没搜到「${q}」的仓库，换个词或稍后再试` : "输入关键词搜索，回车即可；也可以直接点上面的用途标签"}
                </div>
              )}
              {repos.length === 0 && searching && <div className="empty">正在搜索 HuggingFace / 魔搭…</div>}
              {repos.length > 0 && repoShown.length === 0 && (
                <div className="empty">这批结果里没有「{dlFilter}」用途的仓库，换个关键词或切回「全部」</div>
              )}
            </div>
          )}
        </div>
      )}

      {tab === "import" && (
        <div className="stack">
          <div className="card big">
            <h3>导入本地 GGUF</h3>
            <p className="muted" style={{ marginTop: 4 }}>
              直接把 gguf 文件路径贴进来，软件会读取大小、量化与用途（文本 / 看图 / 语音 / 嵌入）。
              也可以把文件放进模型目录后点「刷新列表」。
            </p>
            <div className="row field-row" style={{ marginTop: 10 }}>
              <input
                type="text"
                placeholder="D:\\AI-Models\\xxx.gguf"
                value={importPath}
                onChange={(e) => setImportPath(e.target.value)}
              />
              <button className="btn sm" onClick={async () => {
                try {
                  const home = await api.fsHome();
                  setImportPath(home);
                } catch {}
              }}>
                用户目录
              </button>
              <button className="btn primary sm" onClick={importOne}>
                识别
              </button>
            </div>
          </div>
          <div className="mgrid">
            {importList.map((m) => (
              <div className="mcard" key={m.path}>
                <div className="t">
                  <h3>{m.name}</h3>
                  <span className="tag">{m.kind}</span>
                </div>
                <div className="sub">
                  {m.quant} · {fmtSize(m.size_mb)} · {m.mmproj ? "含视觉投影" : "纯文本权重"}
                </div>
                <div className="desc" title={m.dir}>{m.dir}</div>
                <div className="foot">
                  <span />
                  <div className="row" style={{ gap: 5 }}>
                    <button className="btn sm" onClick={() => api.fsOpen(m.dir)}>
                      打开目录
                    </button>
                    <button
                      className="btn soft sm"
                      onClick={() => {
                        setFocusModel(m.path);
                        goto("run");
                      }}
                    >
                      运行
                    </button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

