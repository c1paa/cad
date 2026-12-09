// Everything the window says to the local server goes through here.
const q = new URLSearchParams(location.search);
export const token = q.get("t") || sessionStorage.getItem("t") || "";
if (q.get("t")) {
  sessionStorage.setItem("t", token);
  history.replaceState(null, "", location.pathname);
}
export const clientId = Math.random().toString(36).slice(2, 10);
let me = "me";
export const setMe = (n: string) => { me = n; };
export const getMe = () => me;

const headers = () => ({ "x-tenon-token": token, "x-agent": encodeURIComponent(me), "content-type": "application/json" });

export async function get(path: string): Promise<any> {
  const r = await fetch(path, { headers: headers() });
  const v = await r.json();
  if (v && v.error) throw new Error(v.error);
  return v;
}
export async function post(path: string, body: any, signal?: AbortSignal): Promise<any> {
  const r = await fetch(path, { method: "POST", headers: headers(), body: JSON.stringify(body), signal });
  const v = await r.json();
  if (v && v.error) throw new Error(v.error);
  return v;
}
/** Runs a tool: the very same ones that agents use. */
export async function tool(name: string, args: any = {}): Promise<any> {
  return (await post("/api/tool/" + name, args)).ok;
}
export async function bin(path: string): Promise<ArrayBuffer | null> {
  const r = await fetch(path, { headers: headers() });
  return r.ok ? r.arrayBuffer() : null;
}

let ws: WebSocket | null = null;
export function connect(on: (m: any) => void, up: (ok: boolean) => void) {
  const go = () => {
    ws = new WebSocket(`ws://${location.host}/ws?t=${token}`);
    ws.onopen = () => up(true);
    ws.onmessage = e => on(JSON.parse(e.data));
    ws.onclose = () => { up(false); setTimeout(go, 800); };
  };
  go();
}
export const send = (m: any) => { if (ws?.readyState === 1) ws.send(JSON.stringify(m)); };

// --- things only the native window can do
const waiting = new Map<number, (v: any) => void>();
let n = 0;
(window as any).__native = (id: number, v: any) => { waiting.get(id)?.(v); waiting.delete(id); };
export const isNative = !!(window as any).ipc;
export function native(cmd: string, args: any = {}): Promise<any> {
  if (!isNative) return Promise.resolve(null);
  return new Promise(res => {
    waiting.set(++n, res);
    (window as any).ipc.postMessage(JSON.stringify({ id: n, cmd, ...args }));
  });
}
let askPath: (title: string, value: string) => Promise<string | null> = async (title, value) => prompt(title, value);
/** How a plain browser asks for a path: the store gives a dialog of the window. */
export function setAskPath(f: typeof askPath) { askPath = f; }
/** File dialogs; in a plain browser the path is typed in. */
export async function pickOpen(title: string, ext: string[]): Promise<string | null> {
  return isNative ? native("open", { title, ext }) : askPath(title + " (" + ext.join(", ") + ")", "~/Desktop/");
}
export async function pickSave(title: string, name: string, ext: string[]): Promise<string | null> {
  return isNative ? native("save", { title, name, ext }) : askPath(title, "~/Desktop/" + name);
}
