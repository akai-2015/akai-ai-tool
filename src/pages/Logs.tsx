import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, parseOps, type OpEntry } from "../api";
import { Icon, I, toast, poll } from "../ui";

const KINDS = ["全部", "调用", "服务", "模型", "下载", "对话", "设置", "网关", "资源", "更新", "应用"];
const LIMITS = [200, 500, 1000];

/** 只留 月-日 时:分:秒，年份在页头提示里 */
const shortAt = (at: string) => (at.length >= 19 ? at.slice(5) : at);

export default function Logs() {
  const [raw, setRaw] = useState("");
  const [kind, setKind] = useState("全部");
  const [limit, setLimit] = useState(500);
  const [live, setLive] = useState(true);
  const [loading, setLoading] = useState(false);
  const [file, setFile] = useState("");
  const [askClear, setAskClear] = useState(false);
  const boxRef = useRef<HTMLDivElement>(null);

  const load = useCallback(
    async (quiet = false) => {
      if (!quiet) setLoading(true);
      try {
        const txt = await api.opLogRead(limit);
        setRaw(txt);
        if (!file) api.opLogPath().then(setFile).catch(() => {});
      } catch (e) {
        if (!quiet) toast(String(e));
      }
      if (!quiet) setLoading(false);
    },
    [limit, file]
  );

  useEffect(() => {
    load();
  }, [limit]);

  useEffect(() => {
    if (!live) return;
    return poll(() => {
      load(true);
    }, 4000);
  }, [live, load]);

  const list = useMemo(() => {
    const all = parseOps(raw);
    const hit = kind === "全部" ? all : all.filter((x) => x.kind === kind);
    return hit.reverse(); // 新的在上
  }, [raw, kind]);

  const counts = useMemo(() => {
    const m: Record<string, number> = {};
    for (const e of parseOps(raw)) if (e.kind) m[e.kind] = (m[e.kind] || 0) + 1;
    return m;
  }, [raw]);

  const copyAll = async () => {
    try {
      await navigator.clipboard.writeText(list.map((e: OpEntry) => e.raw).join("\n"));
      toast(`已复制 ${list.length} 行日志`);
    } catch {
      toast("复制失败，可到日志文件里复制");
    }
  };

  return (
    <div className="page wide">
      <div className="page-h">
        <div className="ph-txt">
          <h1>日志</h1>
          <span className="sub">
            加载模型、下模型、改设置、启停服务……每一步都记在这里，出问题可以直接倒查
          </span>
        </div>
        <div className="row">
          <button
            className={`chip ${live ? "on" : ""}`}
            onClick={() => setLive((v) => !v)}
            title="改为不自动刷新"
          >
            <span
              style={{
                width: 5,
                height: 5,
                borderRadius: 9,
                background: live ? "var(--fast)" : "var(--text-3)",
              }}
            />
            {live ? "每 4 秒刷新" : "已暂停"}
          </button>
          <button className="btn sm" onClick={() => load()} disabled={loading}>
            <Icon d={I.refresh} size={13} /> 刷新
          </button>
          <button className="btn sm" onClick={copyAll} disabled={!list.length}>
            复制
          </button>
          <button
            className="btn sm"
            onClick={() => file && api.openPath(file).catch((e) => toast(String(e)))}
            disabled={!file}
            title={file || "日志文件位置未知"}
          >
            <Icon d={I.folder} size={13} /> 打开文件
          </button>
          <button
            className="btn sm"
            onClick={async () => {
              if (!askClear) {
                setAskClear(true);
                window.setTimeout(() => setAskClear(false), 4000);
                return;
              }
              setAskClear(false);
              try {
                await api.opLogClear();
                await load(true);
                toast("日志已清空");
              } catch (e) {
                toast(String(e));
              }
            }}
            title="点两次才会真的清空"
          >
            <Icon d={I.trash} size={13} /> {askClear ? "确认清空？" : "清空"}
          </button>
        </div>
      </div>

      <div className="log-bar">
        <div className="row wrap">
          {KINDS.map((k) => (
            <button key={k} className={`chip ${kind === k ? "on" : ""}`} onClick={() => setKind(k)}>
              {k}
              {k !== "全部" && counts[k] ? <small> {counts[k]}</small> : null}
            </button>
          ))}
        </div>
        <div className="row">
          <span className="hint">{list.length} 条</span>
          {LIMITS.map((n) => (
            <button key={n} className={`chip ${limit === n ? "on" : ""}`} onClick={() => setLimit(n)}>
              最近 {n}
            </button>
          ))}
        </div>
      </div>

      <div className="log-list" ref={boxRef}>
        {list.length === 0 ? (
          <div className="log-empty">
            {raw ? "这个类型还没有记录" : "还没有操作记录 —— 去加载个模型、下个文件试试"}
          </div>
        ) : (
          list.map((e, i) => (
            <div
              className="log-row"
              key={`${e.at}-${i}`}
              title="点击复制这一行"
              onClick={() => {
                navigator.clipboard?.writeText(e.raw).then(
                  () => toast("已复制这一行"),
                  () => {}
                );
              }}
            >
              <span className="log-time">{shortAt(e.at) || "—"}</span>
              <span className={`log-kind k-${e.kind}`}>{e.kind || "其它"}</span>
              <span className="log-text">{e.text}</span>
            </div>
          ))
        )}
      </div>

      <div className="log-foot">
        日志文件：<code>{file || "…"}</code>
        <span className="hint">超过 2 MB 自动裁掉最早的一半</span>
      </div>
    </div>
  );
}
