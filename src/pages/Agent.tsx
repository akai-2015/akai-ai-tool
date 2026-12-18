import { useEffect, useRef, useState } from "react";
import { api, type FsEntry, type ModelInfo } from "../api";
import { useApp, fmtSize, rankModels, allowedModels, SPECIAL_MODEL } from "../appctx";
import { toast, Icon, I, poll } from "../ui";

type Perm = "view" | "workspace" | "full";
type Step = { role: "user" | "agent" | "tool" | "error"; text: string; at: number };
type Task = {
  id: string;
  title: string;
  folder: string;
  perm: Perm;
  log: Step[];
  status: "idle" | "running" | "done" | "error";
  updated: number;
};

const KEY = "locmodel.agent.tasks.v2";
const read = (): Task[] => {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || "[]");
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
};

const EXAMPLES = [
  "把这个文件夹里的文件列个清单，标出大小",
  "初始化项目记忆 AGENTS.md，写清目标和待办",
  "看看 D 盘还剩多少空间，列出占空间最多的 3 个文件夹",
  "读一下最新的日志，总结最后 50 行",
];

export default function Agent() {
  const { tick, env, settings } = useApp();
  const [tasks, setTasks] = useState<Task[]>(read);
  const [active, setActive] = useState<string>(read()[0]?.id ?? "");
  const [folder, setFolder] = useState(read()[0]?.folder || "");
  const [perm, setPerm] = useState<Perm>("workspace");
  const [prompt, setPrompt] = useState("");
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [model, setModel] = useState("");
  const [port, setPort] = useState(0);
  const [running, setRunning] = useState(false);
  const [booting, setBooting] = useState(false);
  const [files, setFiles] = useState<FsEntry[]>([]);
  const [memory, setMemory] = useState("");
  const [showBrowse, setShowBrowse] = useState(false);
  const [browsePath, setBrowsePath] = useState("");
  const [browseFiles, setBrowseFiles] = useState<FsEntry[]>([]);
  const stopRef = useRef(false);
  const logRef = useRef<HTMLDivElement>(null);
  // 轮询闭包里拿不到最新 env，用 ref 存显存
  const vramRef = useRef(0);
  vramRef.current = env?.gpu?.vram_total ?? 0;
  const onlyRef = useRef<string[] | undefined>(undefined);
  onlyRef.current = settings?.only_load;

  const task = tasks.find((t) => t.id === active);

  const refreshSvc = async () => {
    try {
      const st = await api.gatewayState();
      setRunning(st.running);
      setPort(st.port || 0);
      if (st.running) {
        // 最优模型排第一，默认就选它；草稿/投影文件不能单独跑，不列出来
        const list = rankModels(
          allowedModels(
            (await api.listModels()).filter((m) => !SPECIAL_MODEL.test(m.path || m.id)),
            onlyRef.current
          ),
          vramRef.current
        );
        setModels(list);
        setModel((cur) => (cur && list.some((m) => m.id === cur) ? cur : list[0]?.id ?? ""));
      } else setModels([]);
    } catch {
      /* 瞬时错误忽略 */
    }
  };

  useEffect(() => {
    refreshSvc();
    return poll(refreshSvc, 8000);
  }, []);

  useEffect(() => {
    if (!folder) api.fsHome().then(setFolder).catch(() => setFolder("C:\\"));
  }, []);

  useEffect(() => {
    localStorage.setItem(KEY, JSON.stringify(tasks));
  }, [tasks]);

  useEffect(() => {
    logRef.current?.scrollTo({ top: logRef.current.scrollHeight });
  }, [task?.log.length]);

  const refreshFolder = async (p: string) => {
    if (!p) return;
    try {
      setFiles(await api.fsList(p));
    } catch {
      setFiles([]);
    }
    try {
      setMemory(await api.fsRead(p + "\\AGENTS.md", 20000));
    } catch {
      setMemory("");
    }
  };

  useEffect(() => {
    refreshFolder(folder);
  }, [folder]);

  const stats = (() => ({
    done: (memory.match(/^\s*[-*]\s*\[[xX]\]/gm) || []).length,
    todo: (memory.match(/^\s*[-*]\s*\[\s\]/gm) || []).length,
  }))();

  const patch = (id: string, up: (t: Task) => Task) => setTasks((l) => l.map((t) => (t.id === id ? up(t) : t)));
  const push = (id: string, s: Step) =>
    patch(id, (t) => ({ ...t, log: [...t.log, s], updated: Date.now() }));

  const newTask = () => {
    const t: Task = {
      id: Math.random().toString(36).slice(2),
      title: "新任务",
      folder,
      perm,
      log: [],
      status: "idle",
      updated: Date.now(),
    };
    setTasks((l) => [t, ...l]);
    setActive(t.id);
    setPrompt("");
  };

  const sysPrompt = (t: Task) =>
    [
      "你是本机上的执行型 Agent，运行在「阿凯AI工具」客户端里。",
      `工作文件夹：${t.folder}`,
      t.perm === "view"
        ? "权限：仅限查看，不能执行命令、不能写文件。"
        : t.perm === "workspace"
        ? "权限：仅限工作区，可以读写工作文件夹内的文件，不能访问其它目录。"
        : "权限：完全权限，可以在系统上执行命令、读写任意文件，请谨慎。",
      "需要执行命令时，用 ```sh 代码块写出完整命令，客户端会执行并把输出回给你；一次只给一条命令。",
      "需要写文件时，用 ```write 路径 的代码块，第一行写路径，后面是文件内容。",
      "不需要动手时直接回答，不要编造执行结果。",
    ].join("\n");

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

  const run = async () => {
    const q = prompt.trim();
    if (!q) return;
    if (!running) return toast("模型服务未启动，先在「运行」页或右上角启动");
    if (!model) return toast("没有可用模型");

    let t = task;
    if (!t) {
      const nt: Task = {
        id: Math.random().toString(36).slice(2),
        title: q.slice(0, 20),
        folder,
        perm,
        log: [],
        status: "running",
        updated: Date.now(),
      };
      setTasks((l) => [nt, ...l]);
      setActive(nt.id);
      t = nt;
    }
    const id = t.id;
    stopRef.current = false;
    setPrompt("");
    patch(id, (x) => ({
      ...x,
      title: x.log.length === 0 ? q.slice(0, 20) : x.title,
      folder,
      perm,
      status: "running",
      updated: Date.now(),
      log: [...x.log, { role: "user", text: q, at: Date.now() }],
    }));

    const msgs: { role: string; content: string }[] = [
      { role: "system", content: sysPrompt({ ...t, folder, perm }) },
      { role: "user", content: q },
    ];

    for (let step = 0; step < 8; step++) {
      if (stopRef.current) break;
      let answer = "";
      try {
        const res = await fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ model, messages: msgs, stream: false }),
        });
        if (!res.ok) throw new Error(`服务返回 ${res.status}`);
        const j = await res.json();
        answer = j.choices?.[0]?.message?.content ?? "";
      } catch (e: any) {
        push(id, { role: "error", text: String(e?.message ?? e), at: Date.now() });
        patch(id, (x) => ({ ...x, status: "error" }));
        return;
      }
      msgs.push({ role: "assistant", content: answer });
      push(id, { role: "agent", text: answer, at: Date.now() });

      const sh = answer.match(/```(?:sh|bash|powershell|cmd)\s*\n([\s\S]*?)```/);
      const wr = answer.match(/```write\s+([^\n]+)\n([\s\S]*?)```/);

      if (wr && perm !== "view") {
        const path = wr[1].trim();
        const content = wr[2];
        if (perm === "workspace" && !path.toLowerCase().startsWith(folder.toLowerCase())) {
          const msg = `⛔ 拒绝写入工作区外的路径：${path}`;
          msgs.push({ role: "user", content: msg });
          push(id, { role: "tool", text: msg, at: Date.now() });
          continue;
        }
        try {
          const n = await api.fsWrite(path, content);
          const msg = `已写入 ${path}（${n} 字节）`;
          msgs.push({ role: "user", content: msg });
          push(id, { role: "tool", text: `write ${path}\n${msg}`, at: Date.now() });
        } catch (e) {
          msgs.push({ role: "user", content: `写入失败：${e}` });
          push(id, { role: "error", text: `写入失败：${e}`, at: Date.now() });
        }
        await refreshFolder(folder);
        continue;
      }

      if (sh) {
        const cmd = sh[1].trim();
        if (perm === "view") {
          const msg = "⛔ 当前权限仅限查看，命令未执行。";
          msgs.push({ role: "user", content: msg });
          push(id, { role: "tool", text: msg, at: Date.now() });
          continue;
        }
        const r = await api.shellRun(folder, cmd);
        const out = `$ ${cmd}\n退出码 ${r.code} · ${r.ms}\n${r.stdout}${r.stderr ? "\n" + r.stderr : ""}`;
        msgs.push({ role: "user", content: `命令输出：\n${out}` });
        push(id, { role: "tool", text: out, at: Date.now() });
      } else if (!wr) break;
    }
    patch(id, (x) => ({ ...x, status: "done" }));
    await refreshFolder(folder);
  };

  const modelName = models.find((m) => m.id === model)?.display || model || "未选择";
  const tps = tick?.models.find((m) => m.id === model)?.tps ?? 0;

  return (
    <div className="agent-page">
      <aside className="rail">
        <div className="rail-head">
          <b>任务</b>
          <button className="new" title="新任务" onClick={newTask}>
            <Icon d={I.plus} size={14} />
          </button>
        </div>
        <div className="rail-list">
          {[...tasks].sort((a, b) => b.updated - a.updated).map((t) => (
            <div key={t.id} className={`conv ${t.id === active ? "on" : ""}`} onClick={() => setActive(t.id)}>
              <span className="t">{t.title}</span>
              <span className="d">
                {t.status === "running" ? "执行中…" : t.status === "error" ? "出错" : `${t.log.filter((l) => l.role === "tool").length} 步 · ${new Date(t.updated).toLocaleDateString()}`}
              </span>
            </div>
          ))}
          {tasks.length === 0 && <div className="muted" style={{ padding: "12px 9px", fontSize: 12 }}>还没有任务</div>}
        </div>
      </aside>

      <div className="agent-console">
        <div className="chat-top">
          <div className="model-pick">
            <Icon d={I.chip} size={13} />
            <select value={model} onChange={(e) => setModel(e.target.value)}>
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
            {running ? `127.0.0.1:${port}${tps > 0 ? ` · ${Math.round(tps)} tok/s` : ""}` : "服务未启动"}
          </span>
          <div className="grow" />
          {!running && (
            <button className="btn primary sm" onClick={startSvc} disabled={booting}>
              {booting ? "启动中…" : "启动服务"}
            </button>
          )}
          {task && task.status !== "running" && (
            <button className="btn sm ghost" onClick={newTask}>
              新任务
            </button>
          )}
          {task?.status === "running" && (
            <button className="btn sm danger" onClick={() => (stopRef.current = true)}>
              停止
            </button>
          )}
        </div>

        <div className="agent-log" ref={logRef}>
          <div className="agent-log-inner">
            {(!task || task.log.length === 0) && (
              <div className="agent-empty">
                <div className="av" style={{ margin: "0 auto 12px", width: 40, height: 40, borderRadius: 13 }}>
                  <Icon d={I.agent} size={20} />
                </div>
                <h2>交给它一个任务</h2>
                <p>Agent 会自己拆步骤：读写文件、跑命令，每步都显示在下面。</p>
                <div className="suggests">
                  {EXAMPLES.map((s) => (
                    <button key={s} onClick={() => setPrompt(s)}>
                      {s}
                    </button>
                  ))}
                </div>
              </div>
            )}

            {task?.log.map((l, i) => (
              <div key={i} className={`step ${l.role === "user" ? "user" : l.role === "tool" ? "tool" : l.role === "error" ? "error" : ""}`}>
                <div className="ic">
                  {l.role === "user" ? "你" : l.role === "tool" ? "⌘" : l.role === "error" ? "!" : "A"}
                </div>
                <div>
                  <div className="st-h">
                    {l.role === "user" ? "你" : l.role === "agent" ? "Agent" : l.role === "tool" ? "本机输出" : "错误"}
                    <span style={{ opacity: 0.7 }}>{new Date(l.at).toLocaleTimeString()}</span>
                  </div>
                  <div className="st-b" style={l.role === "error" ? { color: "var(--slow)" } : undefined}>
                    {l.text}
                  </div>
                </div>
              </div>
            ))}

            {task?.status === "running" && (
              <div className="step">
                <div className="ic">…</div>
                <div className="st-b muted">正在执行第 {task.log.filter((l) => l.role === "tool").length + 1} 步…</div>
              </div>
            )}
          </div>
        </div>

        <div className="chat-input">
          <div className="composer">
            <textarea
              value={prompt}
              placeholder="交给 Agent 一个任务，它会自己拆步骤、读写文件、跑命令…"
              onChange={(e) => setPrompt(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  run();
                }
              }}
            />
            <div className="composer-bar">
              <span className="icon-btn" style={{ cursor: "default" }}>
                <Icon d={I.folder} size={13} /> {folder.split("\\").filter(Boolean).pop() || folder || "未设文件夹"}
              </span>
              <span className={`icon-btn ${perm !== "view" ? "on" : ""}`} style={{ cursor: "default" }}>
                <Icon d={I.shield} size={13} /> {perm === "view" ? "只读" : perm === "workspace" ? "工作区" : "完全权限"}
              </span>
              <button className="send-btn" onClick={run} disabled={task?.status === "running" || !prompt.trim()}>
                <Icon d={I.send} size={15} />
              </button>
            </div>
          </div>
          <div className="chat-note">Enter 执行 · Shift + Enter 换行 · 每轮最多 8 步</div>
        </div>
      </div>

      <aside className="inspector">
        <div className="ins-block">
          <h3>工作文件夹</h3>
          <input type="text" value={folder} onChange={(e) => setFolder(e.target.value)} style={{ fontSize: 12 }} />
          <div className="row">
            <button
              className="btn sm"
              onClick={async () => {
                setShowBrowse(true);
                const p = folder || (await api.fsHome());
                setBrowsePath(p);
                try {
                  setBrowseFiles(await api.fsList(p));
                } catch {
                  setBrowseFiles([]);
                }
              }}
            >
              浏览
            </button>
            <button className="btn sm ghost" onClick={() => refreshFolder(folder)}>
              刷新
            </button>
            <button className="btn sm ghost" onClick={() => api.openPath(folder)}>
              打开
            </button>
          </div>
        </div>

        <div className="ins-block">
          <h3>权限</h3>
          <div className="perm-seg">
            {([
              ["view", "只读"],
              ["workspace", "工作区"],
              ["full", "完全"],
            ] as [Perm, string][]).map(([v, t]) => (
              <button key={v} className={perm === v ? "on" : ""} onClick={() => setPerm(v)}>
                {t}
              </button>
            ))}
          </div>
          <div className="muted" style={{ fontSize: 11 }}>
            {perm === "view"
              ? "只能读文件，不执行命令、不写文件。"
              : perm === "workspace"
              ? "可读写工作文件夹内文件、在其中执行命令。"
              : "可执行任意命令、读写任意路径。"}
          </div>
        </div>

        <div className="ins-block">
          <h3>
            项目记忆
            <span className="muted" style={{ fontSize: 10.5 }}>
              {stats.done} 完成 · {stats.todo} 待办
            </span>
          </h3>
          {memory ? (
            <div className="memo">{memory.slice(0, 3000)}</div>
          ) : (
            <div className="muted" style={{ fontSize: 11.5 }}>
              这个文件夹里还没有 AGENTS.md。
            </div>
          )}
          <div className="row wrap">
            <button
              className="btn sm ghost"
              onClick={() => setPrompt("初始化项目记忆：在工作文件夹创建 AGENTS.md，写清项目目标、当前进度和待办清单")}
            >
              初始化
            </button>
            <button
              className="btn sm ghost"
              onClick={async () => {
                const p = folder + "\\AGENTS.md";
                if (!confirm(`新建/覆盖 ${p}？`)) return;
                await api.fsWrite(p, "# 项目记忆\n\n## 目标\n\n## 待完成\n- [ ] \n\n## 已完成\n- [x] \n");
                await refreshFolder(folder);
                toast("已创建 AGENTS.md");
              }}
            >
              新建
            </button>
          </div>
        </div>

        <div className="ins-block">
          <h3>
            文件夹内容
            <button className="btn ghost sm" onClick={() => refreshFolder(folder)}>
              <Icon d={I.refresh} size={12} />
            </button>
          </h3>
          <div className="file-tree">
            {files.slice(0, 60).map((f) => (
              <div key={f.path} className="fi" onClick={() => api.fsOpen(f.path)}>
                <Icon d={f.dir ? I.folder : I.file} size={12} />
                <span className="nm">{f.name}</span>
                <span className="sz">{f.dir ? "" : fmtSize(f.size / 1024 / 1024)}</span>
              </div>
            ))}
            {files.length === 0 && (
              <div className="muted" style={{ fontSize: 11.5 }}>
                读不到内容，检查路径
              </div>
            )}
          </div>
        </div>
      </aside>

      {showBrowse && (
        <div className="mask" onClick={() => setShowBrowse(false)}>
          <div className="dialog" onClick={(e) => e.stopPropagation()}>
            <div className="dh">
              <h3>选择工作文件夹</h3>
              <button className="btn ghost" onClick={() => setShowBrowse(false)}>
                <Icon d={I.x} size={14} />
              </button>
            </div>
            <div className="row">
              <input type="text" value={browsePath} onChange={(e) => setBrowsePath(e.target.value)} />
              <button
                className="btn sm"
                onClick={async () => {
                  try {
                    setBrowseFiles(await api.fsList(browsePath));
                  } catch (e) {
                    toast(String(e));
                  }
                }}
              >
                打开
              </button>
            </div>
            <div className="file-tree" style={{ maxHeight: 320 }}>
              <div className="fi" onClick={() => setBrowsePath(browsePath.split("\\").slice(0, -1).join("\\") || "C:\\")}>
                <Icon d={I.back} size={12} />
                <span className="nm">上一级</span>
              </div>
              {browseFiles
                .filter((f) => f.dir)
                .map((f) => (
                  <div key={f.path} className="fi" onClick={() => setBrowsePath(f.path)}>
                    <Icon d={I.folder} size={12} />
                    <span className="nm">{f.name}</span>
                  </div>
                ))}
            </div>
            <div className="row" style={{ justifyContent: "flex-end" }}>
              <button
                className="btn primary sm"
                onClick={() => {
                  setFolder(browsePath);
                  setShowBrowse(false);
                }}
              >
                用这个文件夹
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

