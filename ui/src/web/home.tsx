// The front page of a server: sign in, see documents, hand out rights, invite people.
import { render } from "preact";
import { signal } from "@preact/signals";
import { T, when } from "./text";
import "../vars.css";
import "./home.css";

const token = signal(localStorage.getItem("token") ?? ""), me = signal<any>(null), docs = signal<any[]>([]), err = signal(""), open = signal<string | null>(null), rights = signal<any>(null), cat = signal<any[]>([]), people = signal<any[] | null>(null), invite = signal(new URLSearchParams(location.hash.slice(1)).get("join") ?? "");
const api = async (method: string, path: string, body?: any) => {
  const r = await fetch(path, { method, headers: { "content-type": "application/json", ...(token.value ? { authorization: "Bearer " + token.value } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const v = await r.json().catch(() => ({}));
  if (r.status === 401 && path !== "/api/login") { token.value = ""; localStorage.removeItem("token"); me.value = null; }
  if (!r.ok) throw new Error(v.error ?? r.statusText);
  return v;
};
const run = async (f: () => Promise<any>) => { err.value = ""; try { await f(); } catch (e: any) { err.value = e.message; } };
const load = () => run(async () => {
  cat.value = (await api("GET", "/catalog/index.json")).packages;
  if (!token.value) return;
  me.value = await api("GET", "/api/me"); docs.value = (await api("GET", "/api/docs")).docs;
});
const ROLES: [string, string][] = [["look", T("see the model in a browser", "смотреть модель в браузере")], ["view", T("open, read only", "открывать без правки")], ["comment", T("comment", "комментировать")], ["edit", T("edit", "редактировать")], ["owner", T("manage", "управлять")]];
const Roles = ({ v, on, none }: any) => <select value={v} onChange={e => on(e.currentTarget.value)}>{ROLES.map(([k, l]) => <option value={k}>{l}</option>)}{none && <option value="none">{T("remove", "убрать")}</option>}</select>;
const show = (d: string) => run(async () => { open.value = open.value === d ? null : d; rights.value = null; if (open.value) rights.value = await api("GET", `/api/doc/${d}/links`); });
const again = (d: string) => api("GET", `/api/doc/${d}/links`).then(r => (rights.value = r));

function Sign() {
  const go = (e: Event) => { e.preventDefault(); const f = new FormData(e.target as HTMLFormElement), b = { name: f.get("name"), password: f.get("password"), invite: invite.value || undefined };
    run(async () => { token.value = (await api("POST", invite.value ? "/api/signup" : "/api/login", b)).token; localStorage.setItem("token", token.value); localStorage.setItem("name", String(b.name)); invite.value = ""; history.replaceState(null, "", "/"); await load(); }); };
  return <form onSubmit={go}><h2>{invite.value ? T("Create your account", "Создайте аккаунт") : T("Sign in", "Вход")}</h2>
    <label>{T("Name", "Имя")}<input name="name" autocomplete="username" required maxlength={40} autofocus /></label>
    <label>{T("Password", "Пароль")}<input name="password" type="password" autocomplete={invite.value ? "new-password" : "current-password"} required minlength={invite.value ? 8 : 1} /></label>
    {invite.value && <small>{T("At least 8 characters", "Не меньше 8 символов")}</small>}
    <button class="pri">{invite.value ? T("Create", "Создать") : T("Sign in", "Войти")}</button>
    {!invite.value && <p>{T("Accounts are made by invitation: ask the person who runs this server.", "Аккаунты создаются по приглашению: попросите того, кто ведёт этот сервер.")}</p>}</form>;
}
function Rights({ d }: any) {
  const r = rights.value, role = signal("view"), days = signal("");
  if (!r) return <div class="rights">…</div>;
  return <div class="rights">
    <h3>{T("Links", "Ссылки")}</h3>
    {r.links.map((l: any) => <div class="row"><span class="g">{ROLES.find(x => x[0] === l.role)?.[1]}{l.name ? ` · ${l.name}` : ""}{l.until ? ` · ${T("until", "до")} ${new Date(l.until).toLocaleDateString()}` : ""}</span><button onClick={e => { navigator.clipboard.writeText(`${location.origin}/v/${d}#${l.key}`); e.currentTarget.textContent = "✓"; }}>{T("Copy", "Копировать")}</button><button onClick={() => run(async () => { await api("DELETE", `/api/doc/${d}/links/${l.id}`); await again(d); })}>{T("Withdraw", "Отозвать")}</button></div>)}
    <div class="row"><Roles v={role.value} on={(v: string) => (role.value = v)} /><input placeholder={T("days, empty: no end", "дней, пусто: без срока")} size={18} onInput={e => (days.value = e.currentTarget.value)} /><button class="pri" onClick={() => run(async () => { await api("POST", `/api/doc/${d}/links`, { role: role.value, days: +days.value || undefined }); await again(d); })}>{T("New link", "Новая ссылка")}</button></div>
    <h3>{T("People", "Люди")}</h3>
    {r.members.map((m: any) => <div class="row"><span class="g">{m.name}</span><Roles v={m.role} none on={(v: string) => run(async () => { await api("PUT", `/api/doc/${d}/members`, { user: m.name, role: v === "none" ? null : v }); await again(d); })} /></div>)}
    <form class="row" onSubmit={e => { e.preventDefault(); const f = e.target as HTMLFormElement, u = new FormData(f).get("u"); run(async () => { await api("PUT", `/api/doc/${d}/members`, { user: u, role: "edit" }); f.reset(); await again(d); }); }}><input name="u" class="g" placeholder={T("account name", "имя аккаунта")} required /><button>{T("Add", "Добавить")}</button></form>
    <div class="row end"><button class="bad" onClick={() => confirm(T("Remove this document from the server for everybody? Copies on their computers stay.", "Удалить документ с сервера для всех? Копии на компьютерах останутся.")) && run(async () => { await api("DELETE", `/api/doc/${d}`); open.value = null; await load(); })}>{T("Remove from the server", "Удалить с сервера")}</button></div>
  </div>;
}
const App = () => <main>
  <header><h1>Tenon</h1><span class="g" />{me.value && <><b>{me.value.name}</b><button onClick={() => run(async () => { await api("POST", "/api/logout", {}); token.value = ""; me.value = null; localStorage.removeItem("token"); })}>{T("Sign out", "Выйти")}</button></>}</header>
  {err.value && <p class="err" role="alert">{err.value}</p>}
  {!me.value ? <Sign /> : <>
    <section><h2>{T("Documents", "Документы")}</h2>
      {docs.value.map(d => <div class="doc"><div class="row"><a class="g" href={"/v/" + d.doc}><b>{d.name || d.doc}</b> <small>{when(d.updated)}{d.people ? ` · ${T("open now", "сейчас открыт")}: ${d.people}` : ""}</small></a><small>{ROLES.find(x => x[0] === d.role)?.[1]}</small>{d.role === "owner" && <button onClick={() => show(d.doc)}>{T("Rights", "Права")}</button>}</div>{open.value === d.doc && <Rights d={d.doc} />}</div>)}
      {!docs.value.length && <p>{T("Nothing yet. In Tenon press Share, sign in to this server and put a document here.", "Пока пусто. В Tenon нажмите «Поделиться», войдите на этот сервер и выложите документ.")}</p>}</section>
    {me.value.admin && <section><h2>{T("People", "Люди")}</h2>
      <div class="row"><button class="pri" onClick={e => { const b = e.currentTarget; run(async () => { const r = await api("POST", "/api/invite", {}); await navigator.clipboard?.writeText(location.origin + r.path); b.textContent = T("Invitation copied, good for a week", "Приглашение скопировано, действует неделю"); }); }}>{T("Invite somebody", "Пригласить")}</button><button onClick={() => run(async () => { people.value = people.value ? null : (await api("GET", "/api/people")).people; })}>{T("Accounts", "Аккаунты")}</button></div>
      {people.value?.map(p => <div class="row"><span class="g">{p.name}{p.admin ? " ★" : ""}</span>{p.name !== me.value.name && <button class="bad" onClick={() => confirm(`${T("Remove the account", "Удалить аккаунт")} ${p.name}?`) && run(async () => { await api("DELETE", "/api/people/" + encodeURIComponent(p.name)); people.value = (await api("GET", "/api/people")).people; })}>{T("Remove", "Удалить")}</button>}</div>)}</section>}
  </>}
  {cat.value.length > 0 && <section><h2>{T("Catalogue of parts", "Каталог деталей")}</h2>{cat.value.map(p => <div class="row"><span class="g"><b>{p.label || p.name}</b> <small>{p.doc}</small></span><small>{p.author}</small></div>)}</section>}
</main>;
render(<App />, document.getElementById("app")!);
load();
