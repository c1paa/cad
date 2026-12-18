import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { lang, t } from "./i18n";
import { modelingHelp } from "./tool-help-modeling";
import { sketchHelp } from "./tool-help-sketch";
import { utilityHelp } from "./tool-help-utility";
import type { ToolHelp } from "./tool-help-types";
import * as S from "./store";
import "./tool-help.css";

const HELP: Record<string, ToolHelp> = { ...modelingHelp, ...sketchHelp, ...utilityHelp };
export const TOOL_HELP_DELAY = 740;
export const toolHelpCatalog = () => Object.keys(HELP).sort();
export const toolHelpAudit = () => {
  const sources = [...Object.entries(modelingHelp), ...Object.entries(sketchHelp), ...Object.entries(utilityHelp)];
  const seen = new Set<string>(), art = new Set<string>();
  const issues: string[] = [];
  for (const [id, h] of sources) {
    if (seen.has(id)) issues.push(`${id}: duplicate id`);
    seen.add(id);
    if (!h.en.summary.trim() || !/[А-Яа-яЁё]/.test(h.ru.summary) ||
        [h.en, h.ru].some(l => l.steps.length < 2 || l.steps.some(s => !s.trim()))) issues.push(`${id}: incomplete translations`);
    const markup = h.svg.trim();
    if (!markup || /<(?:script|image|use|foreignObject|iframe|style)\b|\bon\w+\s*=|\b(?:src|href)\s*=/i.test(markup)) issues.push(`${id}: invalid local illustration`);
    if (art.has(markup)) issues.push(`${id}: repeated illustration`);
    art.add(markup);
  }
  return issues;
};
export const TOOL_HELP_TOP = ["home", "doc_new", "doc_open", "doc_save", "undo", "redo", "agents", "share", "search", "hist", "set"] as const;
export const TOOL_HELP_PALETTE = ["doc_save_as", "doc_open", "doc_new", "export", "share", "agents", "hist", "set", "keys"] as const;

export const toolHelpAttrs = (id: string, label: string, key = "", source: "ribbon" | "menu" | "palette" = "ribbon") => ({
  "data-tool-help": id, "data-tool-label": label, "data-tool-key": key, "data-tool-source": source,
});

type HelpAnchor = { node: HTMLElement; id: string; label: string; key: string; source: string };
const helpNode = (target: EventTarget | null) => target instanceof Element ? target.closest<HTMLElement>("[data-tool-help]") : null;
const tooltipId = "tenon-tool-card";

function placeCard(card: HTMLElement, a: HelpAnchor) {
  const r = a.node.getBoundingClientRect(), margin = 8, gap = 9;
  const viewW = document.documentElement.clientWidth, viewH = document.documentElement.clientHeight;
  const beside = a.source === "menu" || a.source === "palette" ? a.node.closest(".menu, .pal")?.getBoundingClientRect() ?? r : null;
  card.style.width = "";
  if (beside) {
    const room = Math.floor(Math.max(viewW - beside.right, beside.left) - margin - gap);
    if (room >= 220 && room < card.offsetWidth) card.style.width = room + "px";
  }
  const w = card.offsetWidth, h = card.offsetHeight;
  const clamp = (x: number, max: number) => Math.max(margin, Math.min(x, max - margin));
  let x = r.left, y = r.bottom + gap;
  if (beside) {
    const m = beside;
    if (m.right + gap + w <= viewW - margin) { x = m.right + gap; y = r.top; }
    else if (m.left - gap - w >= margin) { x = m.left - gap - w; y = r.top; }
    else if (m.bottom + gap + h <= viewH - margin) { x = m.left; y = m.bottom + gap; }
    else if (m.top - gap - h >= margin) { x = m.left; y = m.top - gap - h; }
    else {
      // A very small viewport may have no clear side. Keep the pointed row
      // visible even then; the card itself cannot capture the pointer.
      x = m.left + (m.left > viewW - m.right ? -w - gap : m.width + gap);
      y = r.bottom + gap + h <= viewH - margin ? r.bottom + gap : r.top - gap - h;
    }
  } else if (y + h > viewH - margin && r.top - gap - h >= margin) {
    y = r.top - gap - h;
  }
  card.style.left = `${clamp(x, viewW - w)}px`;
  card.style.top = `${clamp(y, viewH - h)}px`;
  card.style.visibility = "visible";
}

export function ToolHelpCard() {
  const [shown, show] = useState<HelpAnchor | null>(null);
  const target = useRef<HelpAnchor | null>(null), timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined), card = useRef<HTMLDivElement>(null);
  const dismiss = () => { clearTimeout(timer.current); target.current = null; show(null); };
  const doc = S.docId.value, tab = S.tab.value, sketch = S.sketching.value?.id;
  const menu = S.menu.value, command = S.cmd.value?.kind, panel = S.panel.value, dialog = S.dialog.value?.kind, home = S.home.value;
  const locale = lang.value === "ru" ? "ru" : "en";
  useLayoutEffect(dismiss, [doc, tab, sketch, menu, command, panel, dialog, home, locale]);

  useLayoutEffect(() => {
    const start = (node: HTMLElement) => {
      const id = node.dataset.toolHelp;
      if (!id || !HELP[id] || target.current?.node === node) return;
      dismiss();
      const a = { node, id, label: node.dataset.toolLabel || id, key: node.dataset.toolKey || "", source: node.dataset.toolSource || "ribbon" };
      target.current = a;
      const display = () => {
        if (target.current === a && node.isConnected && node.getClientRects().length) show(a);
      };
      if (a.source === "ribbon") timer.current = setTimeout(display, TOOL_HELP_DELAY);
      else display();
    };
    const over = (e: PointerEvent) => {
      const node = e.pointerType === "touch" ? null : helpNode(e.target);
      if (node) start(node);
    };
    const out = (e: PointerEvent) => {
      const node = helpNode(e.target);
      if (node && node === target.current?.node && helpNode(e.relatedTarget) !== node) dismiss();
    };
    const focus = (e: FocusEvent) => {
      const el = e.target;
      const node = helpNode(el);
      if (node && el instanceof HTMLElement && el.matches(":focus-visible")) start(node);
    };
    const blur = (e: FocusEvent) => {
      if (helpNode(e.target) === target.current?.node && helpNode(e.relatedTarget) !== target.current?.node) dismiss();
    };
    const key = (e: KeyboardEvent) => { if (["Escape", "Enter", " "].includes(e.key)) dismiss(); };
    document.addEventListener("pointerover", over, true);
    document.addEventListener("pointerout", out, true);
    document.addEventListener("focusin", focus, true);
    document.addEventListener("focusout", blur, true);
    document.addEventListener("pointerdown", dismiss, true);
    document.addEventListener("click", dismiss, true);
    document.addEventListener("scroll", dismiss, true);
    document.addEventListener("keydown", key, true);
    window.addEventListener("blur", dismiss);
    window.addEventListener("resize", dismiss);
    return () => {
      clearTimeout(timer.current);
      document.removeEventListener("pointerover", over, true);
      document.removeEventListener("pointerout", out, true);
      document.removeEventListener("focusin", focus, true);
      document.removeEventListener("focusout", blur, true);
      document.removeEventListener("pointerdown", dismiss, true);
      document.removeEventListener("click", dismiss, true);
      document.removeEventListener("scroll", dismiss, true);
      document.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", dismiss);
      window.removeEventListener("resize", dismiss);
    };
  }, []);

  useLayoutEffect(() => {
    if (!shown || !card.current) return;
    const owner = shown.node.matches("button") ? shown.node : shown.node.querySelector("button");
    const previous = owner?.getAttribute("aria-describedby");
    owner?.setAttribute("aria-describedby", [previous, tooltipId].filter(Boolean).join(" "));
    placeCard(card.current, shown);
    return () => { if (previous) owner?.setAttribute("aria-describedby", previous); else owner?.removeAttribute("aria-describedby"); };
  }, [shown]);

  if (!shown) return null;
  const help = HELP[shown.id], copy = help[locale];
  const disabled = shown.node.matches(":disabled") || !!shown.node.querySelector(":disabled");
  return <div key={shown.id} ref={card} class="tool-help-card" id={tooltipId} role="tooltip" data-help-command={shown.id} data-help-source={shown.source}>
    <header class="tool-help-heading"><strong>{shown.label}</strong>{shown.key && <kbd>{shown.key}</kbd>}</header>
    <p>{copy.summary}</p>
    <svg class="tool-help-diagram" viewBox="0 0 280 128" aria-hidden="true" focusable="false">
      <defs><marker id="tool-help-arrow" viewBox="0 0 9 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path class="h-dot" d="M0 0L9 5L0 10Z"/></marker></defs>
      <g dangerouslySetInnerHTML={{ __html: help.svg }} />
    </svg>
    <ol>{copy.steps.map((s, i) => <li key={i}>{s}</li>)}</ol>
    {disabled && <p class="tool-help-disabled">{t("Unavailable in the current context.")}</p>}
  </div>;
}
