import { useEffect, useMemo, useRef, useState } from "react";
import { api, type ProcInfo } from "../api";
import { useApp, fmtSize } from "../appctx";
import { toast, Icon, I, poll } from "../ui";

type Filter = "all" | "gpu" | "mem" | "cpu" | "model" | "app";

const FILTERS: [Filter, string][] = [
  ["all", "全部"],
  ["gpu", "占显存"],
  ["mem", "吃内存"],
  ["cpu", "占 CPU"],
  ["model", "模型进程"],
  ["app", "应用"],
];

const kindClass = (k: string) =>
  k.includes("模型") ? "kind model" : k.includes("本应用") ? "kind self" : k.includes("GPU") ? "kind gpu" : "kind";

export default function Procs() {
  const { env } = useApp();
  const [list, setList] = useState<ProcInfo[]>([]);
  const [f, setF] = useState<Filter>("all");
  const [q, setQ] = useState("");
  const [live, setLive] = useState(true);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(0);
  const timer = useRef<null | (() => void)>(null);

  const load = async () => {
    setLoading(true);
    try {
      setList(await api.procsList());
    } catch (e) {
      toast(String(e));
    }
    setLoading(false);
  };

  useEffect(() => {
    load();
  }, []);

  useEffect(() => {
    if (timer.current) timer.current();
    timer.current = live ? poll(load, 5000) : null;
    return () => {
      if (timer.current) timer.current();
    };
  }, [live]);

  const sum = useMemo(() => {
    const gpu = list.reduce((a, p) => a + p.gpu_mb, 0);
    const mem = list.reduce((a, p) => a + p.mem_mb, 0);
    const gpuCount = list.filter((p) => p.gpu_mb > 0).length;
    return { gpu, mem, gpuCount };
  }, [list]);

  const rows = useMemo(() => {
    const key = q.trim().toLowerCase();
    return list
      .filter((p) => {
        if (key && !p.name.toLowerCase().includes(key) && !p.exe.toLowerCase().includes(key)) return false;
        if (f === "gpu") return p.gpu_mb > 0;
        if (f === "mem") return p.mem_mb >= 300;
        if (f === "cpu") return p.cpu >= 3;
        if (f === "model") return p.kind.includes("模型") || p.kind.includes("本应用");
        if (f === "app") return p.kind.includes("应用") || p.gpu_mb > 0;
        return true;
      })
      .slice(0, 120);
  }, [list, f, q]);

  const maxGpu = Math.max(1, ...list.map((p) => p.gpu_mb));
  const maxMem = Math.max(1, ...list.map((p) => p.mem_mb));

  const kill = async (p: ProcInfo) => {
    if (!confirm(`结束进程 ${p.name}（PID ${p.pid}）？未保存的数据会丢失。`)) return;
    setBusy(p.pid);
    try {
      await api.procKill(p.pid);
      toast(`已结束 ${p.name}`);
      await load();
    } catch (e) {
      toast(String(e));
    }
    setBusy(0);
  };

  const vramTotal = env?.gpu?.vram_total ?? 0;
  const gpuUsed = env?.gpu?.vram_used || sum.gpu;
  const memTotal = env?.memory?.total_mb ?? 0;

  return (
    <div className="page wide">
      <div className="page-h">
        <div className="ph-txt">
          <h1>占用</h1>
          <span className="sub">看看是哪些软件在吃你的内存、显存和 GPU</span>
        </div>
        <div className="row">
          <button className={`chip ${live ? "on" : ""}`} onClick={() => setLive((v) => !v)}>
            <span style={{ width: 5, height: 5, borderRadius: 9, background: live ? "var(--fast)" : "var(--text-3)" }} />
            {live ? "每 3 秒刷新" : "已暂停"}
          </button>
          <button className="btn sm" onClick={load} disabled={loading}>
            <Icon d={I.refresh} size={13} /> 刷新
          </button>
        </div>
      </div>

      <div className="proc-sum">
        <div className="sum-card">
          <div className="k">
            <span>显存占用</span>
            <span>{vramTotal ? `${Math.round((gpuUsed / vramTotal) * 100)}%` : "—"}</span>
          </div>
          <div className="v">
            {fmtSize(gpuUsed)}
            <small>/ {vramTotal ? fmtSize(vramTotal) : "无独显"}</small>
          </div>
          <div className="bar">
            <i style={{ width: `${vramTotal ? Math.min(100, (gpuUsed / vramTotal) * 100) : 0}%` }} />
          </div>
          <div className="s">
            其中 {sum.gpuCount} 个进程共 {fmtSize(sum.gpu)} 可归属 · 显卡 {env?.gpu?.name || "未识别"}
          </div>
        </div>

        <div className="sum-card">
          <div className="k">
            <span>内存占用</span>
            <span>{memTotal ? `${Math.round((sum.mem / memTotal) * 100)}%` : "—"}</span>
          </div>
          <div className="v">
            {fmtSize(sum.mem)}
            <small>/ {memTotal ? fmtSize(memTotal) : "—"}</small>
          </div>
          <div className="bar blue">
            <i style={{ width: `${memTotal ? Math.min(100, (sum.mem / memTotal) * 100) : 0}%` }} />
          </div>
          <div className="s">
            全机已用 {fmtSize(env?.memory?.used_mb ?? 0)} · 共 {list.length} 个进程在列
          </div>
        </div>

        <div className="sum-card">
          <div className="k">
            <span>提示</span>
          </div>
          <div className="v" style={{ fontSize: 14, fontFamily: "var(--sans)", lineHeight: 1.6 }}>
            模型跑得慢，多半是显存被别的软件占着
          </div>
          <div className="s">关掉浏览器硬件加速、游戏、剪辑软件再试</div>
        </div>
      </div>

      <div className="filters">
        {FILTERS.map(([v, t]) => (
          <button key={v} className={`chip ${f === v ? "on" : ""}`} onClick={() => setF(v)}>
            {t}
          </button>
        ))}
        <input
          type="search"
          placeholder="搜进程名或路径"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          style={{ width: 200, marginLeft: "auto", padding: "5px 9px", fontSize: 12 }}
        />
      </div>

      <div className="tbl">
        <div className="tbl-h">
          <span className="c-name">进程</span>
          <span className="c-type">类型</span>
          <span className="c-fill">显存</span>
          <span className="c-fill">内存</span>
          <span className="c-cpu">CPU</span>
          <span className="c-act" style={{ flexBasis: 34 }} />
        </div>
        {rows.map((p) => (
          <div className="tbl-r" key={p.pid}>
            <div className="proc-name c-name">
              <b>{p.name}</b>
              <span title={p.exe}>
                PID {p.pid} · {p.exe || "—"}
              </span>
            </div>
            <span className={`${kindClass(p.kind)} c-type`}>{p.kind}</span>
            <div className="proc-bar c-fill">
              <div className="pb">
                <i style={{ width: `${(p.gpu_mb / maxGpu) * 100}%`, background: p.gpu_mb ? "var(--clay)" : "transparent" }} />
              </div>
              <span className="pv">{p.gpu_mb ? fmtSize(p.gpu_mb) : "—"}</span>
            </div>
            <div className="proc-bar c-fill">
              <div className="pb">
                <i style={{ width: `${(p.mem_mb / maxMem) * 100}%`, background: "var(--blue)" }} />
              </div>
              <span className="pv">{fmtSize(p.mem_mb)}</span>
            </div>
            <span className="mono c-cpu" style={{ fontSize: 11.5, color: p.cpu >= 10 ? "var(--slow)" : "var(--text-3)" }}>
              {p.cpu.toFixed(1)}%
            </span>
            <div className="c-act" style={{ flexBasis: 34 }}>
              <button className="btn sm ghost" disabled={busy === p.pid} title="结束进程" onClick={() => kill(p)}>
                <Icon d={I.trash} size={13} />
              </button>
            </div>
          </div>
        ))}
        {rows.length === 0 && (
          <div className="empty">{loading ? "正在读取进程…" : "没有符合条件的进程，换个筛选试试。"}</div>
        )}
      </div>

      <div className="muted" style={{ marginTop: 10, fontSize: 11.5 }}>
        显存数据来自 NVIDIA 驱动（nvidia-smi），只能逐进程统计 CUDA 计算型占用；浏览器、游戏等图形占用会显示在全卡已用里但无法归到某个进程。内存与 CPU 为任务管理器口径，列表按显存、内存、CPU 依次排序。
      </div>
    </div>
  );
}
