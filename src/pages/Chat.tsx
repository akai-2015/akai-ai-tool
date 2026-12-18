import { useEffect, useMemo, useRef, useState } from "react";
import { api, logOp, type ModelInfo } from "../api";
import { useApp, rankModels, allowedModels, SPECIAL_MODEL } from "../appctx";
import { toast, Icon, I, poll } from "../ui";

type Msg = { role: "user" | "assistant"; content: string; think?: string };
type Conv = { id: string; title: string; msgs: Msg[]; model: string; updated: number };

const KEY = "locmodel.chats.v2";

const read = (): Conv[] => {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || "[]");
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
};

const SUGGEST = [
  "把这周的零散记录整理成一份周报",
  "解释一下 MoE 和稠密模型的区别",
  "帮我写一段产品介绍，控制在 120 字",
  "给这个需求列一份可执行的清单",
];

export default function Chat() {
  const { tick, env, settings } = useApp();
  const [convs, setConvs] = useState<Conv[]>(read);
  const [active, setActive] = useState<string>(read()[0]?.id ?? "");
  const [q, setQ] = useState("");
  const [input, setInput] = useState("");
  const [streaming, setStreaming] = useState(false);
  const [think, setThink] = useState(false);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [model, setModel] = useState("");
  const [port, setPort] = useState(0);
  const [running, setRunning] = useState(false);
  const [booting, setBooting] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const abort = useRef<AbortController | null>(null);
  // env 在轮询闭包里可能是第一帧的 null，用 ref 每次都拿最新的显存
  const vramRef = useRef(0);
  vramRef.current = env?.gpu?.vram_total ?? 0;
  // 轮询闭包里 settings 也是第一帧的，白名单要用最新的
  const onlyRef = useRef<string[] | undefined>(undefined);
  onlyRef.current = settings?.only_load;

  const conv = convs.find((c) => c.id === active);

  const refreshSvc = async () => {
    try {
      const st = await api.gatewayState();
      setRunning(st.running);
      setPort(st.port || 0);
      if (st.running) {
        // 草稿 / 投影文件不能单独对话，选了必报错，直接不列出来；
        // 排序按「最优模型」打分，第一个就是默认要用的那个
        const list = rankModels(
          allowedModels(
            (await api.listModels()).filter((m) => !SPECIAL_MODEL.test(m.path || m.id)),
            onlyRef.current
          ),
          vramRef.current
        );
        setModels(list);
        setModel((cur) => (cur && list.some((m) => m.id === cur) ? cur : list[0]?.id ?? ""));
      } else {
        setModels([]);
      }
    } catch {
      /* 忽略瞬时错误 */
    }
  };

  useEffect(() => {
    refreshSvc();
    return poll(refreshSvc, 8000);
  }, []);

  useEffect(() => {
    const saved = localStorage.getItem(KEY + ".model");
    if (saved) setModel((cur) => cur || saved);
  }, []);

  useEffect(() => {
    localStorage.setItem(KEY, JSON.stringify(convs.slice(0, 80)));
  }, [convs]);

  useEffect(() => {
    bodyRef.current?.scrollTo({ top: bodyRef.current.scrollHeight });
  }, [conv?.msgs.length, streaming]);

  const patch = (id: string, up: (c: Conv) => Conv) => setConvs((l) => l.map((c) => (c.id === id ? up(c) : c)));

  const newConv = () => {
    const c: Conv = { id: Math.random().toString(36).slice(2), title: "新对话", msgs: [], model, updated: Date.now() };
    setConvs((l) => [c, ...l]);
    setActive(c.id);
    setInput("");
  };

  const startSvc = async () => {
    setBooting(true);
    try {
      const p = await api.serviceStart();
      toast(`服务已启动 · 端口 ${p}`);
      await refreshSvc();
    } catch (e) {
      toast(String(e));
    }
    setBooting(false);
  };

  const send = async (text?: string) => {
    const content = (text ?? input).trim();
    if (!content || streaming) return;
    if (!running) return toast("模型服务未启动，点右上角「启动服务」");
    if (!model) return toast("还没有可用模型，先去「模型」页添加");

    let id = active;
    let base = conv;
    if (!base) {
      const c: Conv = { id: Math.random().toString(36).slice(2), title: content.slice(0, 20), msgs: [], model, updated: Date.now() };
      setConvs((l) => [c, ...l]);
      setActive(c.id);
      id = c.id;
      base = c;
    }

    setInput("");
    const history: Msg[] = [...(base.msgs ?? []), { role: "user", content }];
    const withAnswer: Msg[] = [...history, { role: "assistant", content: "" }];
    patch(id, (c) => ({
      ...c,
      msgs: withAnswer,
      model,
      title: c.msgs.length === 0 ? content.slice(0, 20) : c.title,
      updated: Date.now(),
    }));

    const ctrl = new AbortController();
    abort.current = ctrl;
    setStreaming(true);
    let answer = "";
    let reason = "";
    logOp("对话", `提问 ${model} · ${content.length} 字`);
    const t0 = Date.now();

    const paint = () =>
      patch(id, (c) => {
        const list = [...c.msgs];
        list[list.length - 1] = { role: "assistant", content: answer, think: reason };
        return { ...c, msgs: list };
      });

    try {
      const res = await fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        signal: ctrl.signal,
        body: JSON.stringify({
          model,
          stream: true,
          messages: history.map((m) => ({ role: m.role, content: m.content })),
          ...(think ? { chat_template_kwargs: { enable_thinking: true } } : {}),
        }),
      });
      if (!res.ok || !res.body) throw new Error(`服务返回 ${res.status}，请检查「运行」页服务状态`);

      const reader = res.body.getReader();
      const dec = new TextDecoder();
      let buf = "";
      let tickUi = 0;
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        const lines = buf.split("\n");
        buf = lines.pop() ?? "";
        for (const line of lines) {
          const s = line.trim();
          if (!s.startsWith("data:")) continue;
          const data = s.slice(5).trim();
          if (!data || data === "[DONE]") continue;
          try {
            const j = JSON.parse(data);
            const d = j.choices?.[0]?.delta ?? {};
            if (d.reasoning_content) {
              reason += d.reasoning_content;
              tickUi = 1;
            }
            if (d.content) {
              answer += d.content;
              tickUi = 1;
            }
            if (tickUi) {
              tickUi = 0;
              paint();
            }
          } catch {
            /* 分片不完整，等下一行 */
          }
        }
      }
      if (!answer && !reason) {
        answer = "（模型没有返回内容，可能是上下文超限或该模型不支持对话）";
      }
    } catch (e: any) {
      const msg = String(e?.name === "AbortError" ? "已停止生成" : e?.message ?? e);
      answer = answer || `⚠️ ${msg}`;
      logOp("对话", `${model} 回复中断：${msg}`);
    }
    if (answer) {
      const sec = ((Date.now() - t0) / 1000).toFixed(1);
      logOp("对话", `${model} 回复 ${answer.length} 字 · 用 ${sec}s`);
    }
    paint();
    setStreaming(false);
    abort.current = null;
  };

  const list = useMemo(() => {
    const k = q.trim().toLowerCase();
    return convs
      .filter((c) => !k || c.title.toLowerCase().includes(k) || c.msgs.some((m) => m.content.toLowerCase().includes(k)))
      .sort((a, b) => b.updated - a.updated);
  }, [convs, q]);

  const del = (c: Conv) => {
    if (!confirm(`删除对话「${c.title}」？`)) return;
    setConvs((l) => l.filter((x) => x.id !== c.id));
    if (active === c.id) setActive("");
  };

  const modelName = models.find((m) => m.id === model)?.display || model || "本机模型";
  const tps = tick?.models.find((m) => m.id === model)?.tps ?? 0;

  return (
    <div className="chat-page">
      <aside className="rail">
        <div className="rail-head">
          <b>对话</b>
          <button className="new" title="新对话" onClick={newConv}>
            <Icon d={I.plus} size={14} />
          </button>
        </div>
        <div className="rail-search">
          <input type="search" placeholder="搜索对话" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <div className="rail-list">
          {list.map((c) => (
            <div key={c.id} className={`conv ${c.id === active ? "on" : ""}`} onClick={() => { setActive(c.id); if (c.model && models.some((m) => m.id === c.model)) setModel(c.model); }}>
              <span className="t">
                <span className="tt" title={c.title}>{c.title}</span>
                <button className="conv-del" title="删除" onClick={(e) => (e.stopPropagation(), del(c))}>
                  ×
                </button>
              </span>
              <span className="d">
                {c.msgs.length ? `${c.msgs.filter((m) => m.role === "user").length} 轮 · ${new Date(c.updated).toLocaleDateString()}` : "空对话"}
              </span>
            </div>
          ))}
          {list.length === 0 && <div className="muted" style={{ padding: "12px 9px", fontSize: 12 }}>还没有对话</div>}
        </div>
      </aside>

      <div className="chat-main">
        <div className="chat-top">
          <div className="model-pick">
            <Icon d={I.chip} size={13} />
            <select
              value={model}
              onChange={(e) => {
                setModel(e.target.value);
                localStorage.setItem(KEY + ".model", e.target.value);
              }}
            >
              {model && !models.some((m) => m.id === model) && (
                <option value={model}>{model}（不在服务里）</option>
              )}
              {models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.display || m.id}
                </option>
              ))}
              {models.length === 0 && <option value="">没有可用模型</option>}
            </select>
          </div>
          <span className="sep" />
          <span className="muted" style={{ fontSize: 12 }}>
            {running ? (
              <>
                本机 · {`127.0.0.1:${port}`} {tps > 0 && <span className="mono"> · {Math.round(tps)} tok/s</span>}
              </>
            ) : (
              "模型服务未启动"
            )}
          </span>
          <div className="grow" />
          {!running && (
            <button className="btn primary sm" onClick={startSvc} disabled={booting}>
              {booting ? "启动中…" : "启动服务"}
            </button>
          )}
          <button className="btn sm ghost" title="新对话" onClick={newConv}>
            新对话
          </button>
        </div>

        <div className="chat-body" ref={bodyRef}>
          {(!conv || conv.msgs.length === 0) && (
            <div className="chat-empty">
              <div className="big">
                <Icon d={I.spark} size={22} />
              </div>
              <h2>有什么可以帮你？</h2>
              <p>模型完全在这台电脑上运行，内容不会上传。</p>
              <div className="suggests">
                {SUGGEST.map((s) => (
                  <button key={s} onClick={() => send(s)}>
                    {s}
                  </button>
                ))}
              </div>
            </div>
          )}

          <div className="msgs">
            {conv?.msgs.map((m, i) =>
              m.role === "user" ? (
                <div key={i} className="msg-row user">
                  <div className="msg user">
                    <div className="bubble">{m.content}</div>
                  </div>
                </div>
              ) : (
                <div key={i} className="msg-row">
                  <div className="av">阿</div>
                  <div className="msg-col msg">
                    <div className="who">
                      {modelName}
                      {streaming && i === conv.msgs.length - 1 && <span className="cursor" />}
                    </div>
                    {m.think ? (
                      <details className="think">
                        <summary>思考过程（{m.think.length} 字）</summary>
                        <div className="body" style={{ marginTop: 6 }}>
                          {m.think}
                        </div>
                      </details>
                    ) : null}
                    <div className="body">
                      {m.content || (streaming && i === conv.msgs.length - 1 ? "…" : "")}
                    </div>
                  </div>
                </div>
              )
            )}
          </div>
        </div>

        <div className="chat-input">
          <div className="composer">
            <textarea
              value={input}
              placeholder="问点什么，或贴一段内容让我处理…"
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  send();
                }
              }}
            />
            <div className="composer-bar">
              <button
                className={`icon-btn ${think ? "on" : ""}`}
                title="让支持的模型先输出思考过程"
                onClick={() => setThink((v) => !v)}
              >
                <Icon d={I.spark} size={13} /> 思考
              </button>
              <button className="icon-btn" onClick={() => toast("对话内容只在本机，可放心使用")}>
                <Icon d={I.shield} size={13} /> 本机运行
              </button>
              <button
                className="send-btn"
                title={streaming ? "停止" : "发送"}
                disabled={!streaming && !input.trim()}
                onClick={() => (streaming ? abort.current?.abort() : send())}
              >
                <Icon d={streaming ? I.stop : I.send} size={15} />
              </button>
            </div>
          </div>
          <div className="chat-note">Enter 发送 · Shift + Enter 换行</div>
        </div>
      </div>
    </div>
  );
}
