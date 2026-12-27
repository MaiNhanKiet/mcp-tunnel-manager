import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, Trash2, Type, Rows3, Copy, Check, ClipboardPaste, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";

export type Kind = "stdio" | "http" | "sse";
/** `ignoredEnv` lists environment variables from the pasted config that the app cannot pass on yet. */
export type ImportedMcp = { name?: string; command?: string; args?: string[]; url?: string; kind?: Kind; ignoredEnv?: string[] };

/** "cmd /c uvx …" is only a Windows wrapper; the app runs the real program directly. */
function unwrapCmd(parts: string[]): string[] {
  return /^cmd(\.exe)?$/i.test(parts[0] ?? "") && /^\/c$/i.test(parts[1] ?? "") ? parts.slice(2) : parts;
}

/** Guards "Dán cấu hình" against random clipboard text being taken for a command. */
function looksLikeProgram(word: string): boolean {
  if (!/^[\w.\-\\/:@~]+$/.test(word)) return false;
  return /^(uvx|uv|npx|node|bunx|bun|deno|python3?|py|pipx|docker|dotnet|java|go)$/i.test(word)
    || /\.(exe|cmd|bat|ps1|py|js|mjs)$/i.test(word)
    || /[\\/]/.test(word)
    || /(mcp|cli|server)/i.test(word);
}

/** Splits a command line like a shell would: spaces separate, "double" or 'single' quotes group. */
export function splitCommandLine(line: string): string[] {
  const out: string[] = [];
  let cur = "", quote: string | null = null, has = false;
  for (const ch of line.trim()) {
    if (quote) { if (ch === quote) quote = null; else cur += ch; continue; }
    if (ch === '"' || ch === "'") { quote = ch; has = true; continue; }
    if (/\s/.test(ch)) { if (has || cur) out.push(cur); cur = ""; has = false; continue; }
    cur += ch;
  }
  if (has || cur) out.push(cur);
  return out;
}

const quoteArg = (a: string) => (a === "" || /[\s"']/.test(a) ? `"${a.replace(/"/g, '\\"')}"` : a);
export const joinCommandLine = (parts: string[]) => parts.map(quoteArg).join(" ");

function fromServerEntry(name: string | undefined, v: Record<string, unknown>): ImportedMcp {
  const args = Array.isArray(v.args) ? v.args.map(String) : undefined;
  const url = typeof v.url === "string" ? v.url : typeof v.serverUrl === "string" ? v.serverUrl : undefined;
  const type = String(v.type ?? v.transport ?? "").toLowerCase();
  const env = v.env && typeof v.env === "object" ? Object.entries(v.env as Record<string, unknown>).map(([k, val]) => `${k}=${String(val)}`) : [];
  const ignoredEnv = env.length ? env : undefined;
  if (typeof v.command === "string") {
    const [command, ...rest] = unwrapCmd([v.command, ...(args ?? [])]);
    return { name, command, args: rest, kind: "stdio", ignoredEnv };
  }
  const kind: Kind | undefined = url ? (type.includes("sse") || /\/sse\b/.test(url) ? "sse" : "http") : undefined;
  return { name, url, kind, ignoredEnv };
}

/**
 * Accepts a command line ("uvx mcp-for-blender --port 9876"), a URL, or JSON in any of the common shapes:
 * {"mcpServers": {"blender": {...}}}, {"blender": {...}}, or {"command": "...", "args": [...]}.
 * Returns the first server found.
 */
export function parseMcpImport(text: string): ImportedMcp | null {
  let t = text.trim().replace(/^```[a-z]*\s*/i, "").replace(/\s*```$/, "").trim();
  if (!t) return null;
  const first = t.indexOf("{"), last = t.lastIndexOf("}");
  if (!t.startsWith("{") && !t.startsWith('"') && first > 0 && last > first && /mcpServers|"command"|"url"/.test(t)) t = t.slice(first, last + 1);
  if (t.startsWith("{")) {
    let data: unknown;
    try { data = JSON.parse(t); } catch { try { data = JSON.parse(`{${t.replace(/,\s*$/, "")}}`); } catch { return null; } }
    if (!data || typeof data !== "object") return null;
    const obj = data as Record<string, unknown>;
    const servers = (obj.mcpServers ?? obj.servers ?? obj) as Record<string, unknown>;
    if ("command" in servers || "url" in servers) return fromServerEntry(undefined, servers);
    const [name, entry] = Object.entries(servers).find(([, v]) => v && typeof v === "object") ?? [];
    return entry ? fromServerEntry(name, entry as Record<string, unknown>) : null;
  }
  if (/^"[^"]+"\s*:\s*\{/.test(t)) return parseMcpImport(`{${t.replace(/,\s*$/, "")}}`);
  if (/^https?:\/\//.test(t)) return { url: t, kind: /\/sse\b/.test(t) ? "sse" : "http" };
  if (t.includes("\n")) return null;
  const parts = unwrapCmd(splitCommandLine(t));
  if (!parts.length || !looksLikeProgram(parts[0])) return null;
  return { command: parts[0], args: parts.slice(1), kind: "stdio" };
}

type Row = { id: number; key: string; value: string };
let nextId = 1;
const isFlag = (a: string) => /^--?[A-Za-z]/.test(a);

/** Pairs "--flag value" into one row; positional arguments and bare flags get their own row. */
export function argsToRows(args: string[]): Row[] {
  const rows: Row[] = [];
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    const next = args[i + 1];
    if (isFlag(a) && !a.includes("=") && next !== undefined && !isFlag(next)) { rows.push({ id: nextId++, key: a, value: next }); i++; }
    else rows.push({ id: nextId++, key: a, value: "" });
  }
  return rows;
}
const rowsToArgs = (rows: Row[]) => rows.flatMap(r => [r.key.trim(), r.value.trim()]).filter(Boolean);

export const MCP_PRESETS: { label: string; name: string; slug: string; command: string; args: string[]; note: string }[] = [
  { label: "Blender", name: "Blender MCP", slug: "blender", command: "uvx", args: ["mcp-for-blender", "--host", "localhost", "--port", "9876"], note: "Cần mở Blender và bấm Connect trong addon." },
  { label: "Playwright", name: "Playwright", slug: "playwright", command: "npx", args: ["-y", "@playwright/mcp@latest"], note: "Điều khiển trình duyệt; lần đầu sẽ tải gói qua npm." },
  { label: "SolidCraft", name: "SolidCraft", slug: "solidcraft", command: "solidcraft-cli", args: ["mcp", "--connect", "127.0.0.1:27878"], note: "Cần mở ứng dụng SolidCraft trước." },
];

/** Structured editor for STDIO arguments with a plain-text fallback. */
export function ArgsEditor({ command, args, onChange }: { command: string; args: string[]; onChange: (args: string[]) => void }) {
  const [rows, setRowsState] = useState<Row[]>(() => argsToRows(args));
  const [textMode, setTextMode] = useState(false);
  const [text, setText] = useState(() => args.join("\n"));
  const [lastArgs, setLastArgs] = useState(args);
  // Re-sync when args are replaced from outside (paste / preset), not when they echo our own edit.
  if (args !== lastArgs) {
    setLastArgs(args);
    if (rowsToArgs(rows).join("\u0000") !== args.join("\u0000")) setRowsState(argsToRows(args));
    if (!textMode) setText(args.join("\n"));
  }
  const setRows = (next: Row[]) => { setRowsState(next); const a = rowsToArgs(next); setLastArgs(a); onChange(a); };
  const update = (id: number, patch: Partial<Row>) => setRows(rows.map(r => (r.id === id ? { ...r, ...patch } : r)));

  return <div className="args-editor">
    <div className="args-toolbar">
      <span>{args.length} tham số</span>
      <button type="button" className="args-mode" onClick={() => {
        if (textMode) setRows(argsToRows(text.split("\n").map(v => v.trim()).filter(Boolean)));
        else setText(args.join("\n"));
        setTextMode(!textMode);
      }}>{textMode ? <><Rows3 size={13}/> Dạng bảng</> : <><Type size={13}/> Dạng văn bản</>}</button>
    </div>
    {textMode
      ? <Textarea rows={5} spellCheck={false} value={text} placeholder={"mcp-for-blender\n--port\n9876"}
          onChange={e => { setText(e.target.value); const a = e.target.value.split("\n").map(v => v.trim()).filter(Boolean); setLastArgs(a); onChange(a); }}/>
      : <>
        {rows.length > 0 && <div className="args-rows">
          <div className="args-head"><span>Tham số / cờ</span><span>Giá trị (nếu có)</span><span/></div>
          {rows.map(r => <div className="args-row" key={r.id}>
            <Input value={r.key} spellCheck={false} placeholder="--port hoặc tên gói" aria-label="Tham số" onChange={e => update(r.id, { key: e.target.value })}/>
            <Input value={r.value} spellCheck={false} placeholder={isFlag(r.key) ? "giá trị" : "—"} aria-label="Giá trị" onChange={e => update(r.id, { value: e.target.value })}/>
            <Button type="button" variant="ghost" className="icon-button danger" title="Xóa" aria-label="Xóa tham số" onClick={() => setRows(rows.filter(x => x.id !== r.id))}><Trash2 size={14}/></Button>
          </div>)}
        </div>}
        <div className="args-add">
          <button type="button" onClick={() => setRows([...rows, { id: nextId++, key: "", value: "" }])}><Plus size={13}/> Tham số</button>
          <button type="button" onClick={() => setRows([...rows, { id: nextId++, key: "--", value: "" }])}><Plus size={13}/> Cờ --tên giá-trị</button>
        </div>
      </>}
    <div className="args-preview"><span>Lệnh sẽ chạy</span><code>{command.trim() ? joinCommandLine([command.trim(), ...args]) : "— nhập chương trình thực thi —"}</code></div>
  </div>;
}

/** Prompt the user pastes into ứng dụng AI to get a config this app can import. */
export function buildConfigPrompt(target: string): string {
  return `Tôi cần cấu hình một MCP server cho "MCP Tunnel Manager" trên Windows. App khởi chạy MCP qua STDIO (bằng Supergateway) hoặc kết nối tới MCP HTTP/SSE đang chạy sẵn.

MCP cần cấu hình: ${target.trim() || "<điền tên MCP hoặc link GitHub>"}

Hãy dựa vào tài liệu chính thức của MCP này và trả về DUY NHẤT một khối JSON, không giải thích, theo mẫu:

{"mcpServers": {"<slug>": {"command": "<chương trình>", "args": ["<tham số 1>", "<tham số 2>"]}}}

Nếu MCP là server HTTP hoặc SSE chạy sẵn thì dùng:
{"mcpServers": {"<slug>": {"url": "http://127.0.0.1:<port>/mcp", "type": "http"}}}   (type là "http" hoặc "sse")

Quy tắc:
- <slug> chỉ gồm a-z, 0-9 và dấu "-" (ví dụ: blender, playwright).
- "command" chạy trực tiếp trên Windows: uvx, npx, node, python hoặc tên file .exe. Không bọc bằng "cmd /c".
- Mỗi tham số là một phần tử riêng trong "args" ("--port" và "9876" là hai phần tử).
- Ưu tiên cờ dòng lệnh thay cho biến môi trường. Chỉ thêm "env" khi bắt buộc (ví dụ API key), giá trị để "<ĐIỀN_VÀO>".
- Giữ host/port mặc định của MCP.`;
}

async function readClipboard(): Promise<string> {
  try { const text = await navigator.clipboard.readText(); if (text.trim()) return text; } catch { /* fall back to the OS clipboard via Rust */ }
  return invoke<string>("read_clipboard");
}

/**
 * Compact "fill with AI" bar: name the MCP, copy a ready-made prompt for ứng dụng AI,
 * then paste its JSON answer back with one click. Presets sit on the same bar.
 */
export function QuickFill({ onImport, onPreset }: { onImport: (mcp: ImportedMcp) => void; onPreset: (preset: typeof MCP_PRESETS[number]) => void }) {
  const [target, setTarget] = useState("");
  const [copied, setCopied] = useState(false);
  const [status, setStatus] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);
  const [manual, setManual] = useState<string | null>(null);

  const apply = (text: string) => {
    const parsed = parseMcpImport(text);
    if (!parsed) { setStatus({ tone: "error", text: "Clipboard không chứa cấu hình MCP hợp lệ (JSON, dòng lệnh hoặc URL)." }); return false; }
    onImport(parsed);
    setManual(null);
    const summary = parsed.command ? `${parsed.command} ${(parsed.args ?? []).join(" ")}` : parsed.url;
    setStatus(parsed.ignoredEnv?.length
      ? { tone: "warn", text: `Đã điền ${summary}. Bỏ qua env (app chưa hỗ trợ): ${parsed.ignoredEnv.join(", ")}.` }
      : { tone: "ok", text: `Đã điền: ${summary}` });
    return true;
  };
  const copyPrompt = async () => {
    await navigator.clipboard.writeText(buildConfigPrompt(target));
    setCopied(true); setStatus({ tone: "ok", text: "Đã copy prompt. Dán vào ứng dụng AI, copy JSON trả về rồi bấm Dán cấu hình." });
    setTimeout(() => setCopied(false), 1800);
  };
  const paste = async () => {
    try { apply(await readClipboard()); }
    catch { setManual(""); setStatus({ tone: "warn", text: "Không đọc được clipboard. Dán thủ công vào ô bên dưới (Ctrl+V)." }); }
  };

  return <div className="quick-fill">
    <div className="quick-fill-head">
      <span><Sparkles size={13}/> Tạo cấu hình bằng AI</span>
      <div className="preset-row">{MCP_PRESETS.map(pr => <button type="button" key={pr.slug} className="preset-chip" title={`${pr.command} ${pr.args.join(" ")}\n${pr.note}`} onClick={() => { onPreset(pr); setStatus({ tone: "ok", text: `Mẫu ${pr.label}: ${pr.note}` }); }}>{pr.label}</button>)}</div>
    </div>
    <div className="quick-fill-row">
      <Input value={target} spellCheck={false} placeholder="Tên hoặc link GitHub của MCP, vd. github.com/ahujasid/blender-mcp" aria-label="MCP cần cấu hình" onChange={e => setTarget(e.target.value)}/>
      <Button type="button" variant="secondary" className="btn btn-secondary" onClick={() => void copyPrompt()} title={buildConfigPrompt(target)}>{copied ? <Check size={15}/> : <Copy size={15}/>} {copied ? "Đã copy" : "Copy prompt"}</Button>
      <Button type="button" className="btn btn-primary" onClick={() => void paste()} title="Đọc JSON / dòng lệnh từ clipboard và điền vào form"><ClipboardPaste size={15}/> Dán cấu hình</Button>
    </div>
    {manual !== null && <Textarea rows={2} autoFocus spellCheck={false} className="quick-fill-manual" value={manual} placeholder="Dán JSON hoặc dòng lệnh vào đây…"
      onChange={e => { setManual(e.target.value); if (e.target.value.trim()) apply(e.target.value); }}/>}
    {status && <p className={`quick-fill-status ${status.tone}`} title={status.text}>{status.text}</p>}
  </div>;
}
