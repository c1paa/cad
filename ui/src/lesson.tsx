// Short lessons inside the window: one step at a time, the button to press lights up, and a step is done when the model shows it.
import { computed, signal } from "@preact/signals";
import * as S from "./store";
import { lang, t } from "./i18n";

interface Step { en: string; ru: string; tab?: string; button?: string; done: () => boolean }
interface Lesson { id: string; en: string; ru: string; steps: Step[] }

const comp = () => S.doc.value?.components[S.active.value.comp];
const sketches = () => Object.values(comp()?.sketches ?? {});
const has = (type: string) => (comp()?.features ?? []).some(f => f.type === type && !f.suppressed);

export const LESSONS: Lesson[] = [
  { id: "first_part", en: "First part", ru: "Первая деталь", steps: [
    { en: "Press Sketch (K), then click the XY plane to draw on it.", ru: "Нажмите «Эскиз» (K) и щёлкните по плоскости XY, чтобы рисовать на ней.", tab: "Solid", button: "newsketch", done: () => !!S.sketching.value || sketches().length > 0 },
    { en: "Draw a rectangle (R): click two corners. Then a circle (C) inside it: the centre, then the edge.", ru: "Нарисуйте прямоугольник (R): щёлкните два угла. Потом окружность (C) внутри: центр, затем край.", button: "rect", done: () => sketches().some(k => (k.regions?.length ?? 0) >= 2) },
    { en: "Press Finish Sketch. The numbers on the lines are dimensions: double-click one to change it.", ru: "Нажмите «Завершить эскиз». Числа у линий — размеры: двойной щелчок меняет их.", button: "finish", done: () => !S.sketching.value && sketches().length > 0 },
    { en: "Extrude (E): click the area between rectangle and circle, type 10 for the distance, press Enter.", ru: "Выдавливание (E): щёлкните по области между прямоугольником и окружностью, введите 10, нажмите Enter.", tab: "Solid", button: "extrude", done: () => (comp()?.bodies.length ?? 0) > 0 },
    { en: "Round the edges: Fillet (F), click a few edges of the plate, set 2 mm, Enter.", ru: "Скруглите рёбра: «Скругление» (F), щёлкните по нескольким рёбрам, задайте 2 мм, Enter.", tab: "Solid", button: "fillet", done: () => has("fillet") },
    { en: "Write down what the part must satisfy: Inspect → Requirements, add size_z <= 10. It turns green at the bottom.", ru: "Запишите, чему деталь должна соответствовать: «Проверка» → «Требования», добавьте size_z <= 10. Внизу загорится зелёным.", tab: "Inspect", button: "reqs", done: () => (S.doc.value?.requirements?.length ?? 0) > 0 },
    { en: "Done. Drag the marker on the timeline at the bottom back to see how the part was built. Cmd+K finds any command.", ru: "Готово. Перетащите маркер на шкале истории внизу назад — увидите, как строилась деталь. Cmd+K находит любую команду.", done: () => false },
  ] },
  { id: "first_assembly", en: "First assembly", ru: "Первая сборка", steps: [
    { en: "Open the Assemble tab, press Library and add a Screw M5.", ru: "Откройте вкладку «Сборка», нажмите «Библиотека» и добавьте винт M5.", tab: "Assemble", button: "library", done: () => root().instances.length >= 1 },
    { en: "Add a Hex nut M5 from the Library too.", ru: "Добавьте из библиотеки и гайку M5.", tab: "Assemble", button: "library", done: () => root().instances.length >= 2 },
    { en: "Right-click the screw in the browser and choose Ground: it will stay where it is.", ru: "Щёлкните правой кнопкой по винту в дереве и выберите «Закрепить»: он останется на месте.", done: () => root().instances.some(i => i.fixed) },
    { en: "Joint (J): click the round edge of the screw's shank, then the round edge of the nut's hole. Choose Revolute and press Enter.", ru: "Соединение (J): щёлкните по круглому ребру стержня винта, потом по круглому ребру отверстия гайки. Выберите «Вращение» и нажмите Enter.", tab: "Assemble", button: "joint", done: () => root().joints.length >= 1 },
    { en: "Done. Drag the nut with the mouse: it turns about the screw and nothing else. Motion Study turns it through a range and finds collisions.", ru: "Готово. Потяните гайку мышью: она вращается вокруг винта и только. «Исследование движения» прогонит её по диапазону и найдёт столкновения.", tab: "Assemble", button: "motion", done: () => false },
  ] },
];
const root = () => S.doc.value?.components.root ?? { instances: [], joints: [] } as any;

export const current = signal<{ id: string } | null>(null);
/** the step on now: the first one not done yet */
export const step = computed(() => {
  const l = LESSONS.find(x => x.id === current.value?.id);
  if (!l) return null;
  S.doc.value; S.sketching.value; S.active.value;
  const i = l.steps.findIndex(s => !s.done());
  return { l, i: i < 0 ? l.steps.length - 1 : i, s: l.steps[i < 0 ? l.steps.length - 1 : i] };
});
/** the toolbar button the step wants pressed */
export const lit = computed(() => step.value?.s.button ?? null);

export async function start(id: string) {
  await S.newDoc();
  current.value = { id };
}

export function LessonPane() {
  const st = step.value;
  if (!st) return null;
  const ru = lang.value === "ru", { l, i, s } = st, last = i === l.steps.length - 1;
  if (s.tab && S.tab.value !== s.tab && !S.sketching.value) queueMicrotask(() => (S.tab.value = s.tab!));
  return (
    <div class="pane lesson" role="status">
      <div class="row"><b class="grow">{ru ? l.ru : l.en}</b><span style={{ color: "var(--dim)" }}>{i + 1}/{l.steps.length}</span></div>
      <div class="bar"><i style={{ width: `${(100 * i) / (l.steps.length - 1)}%` }} /></div>
      <p>{ru ? s.ru : s.en}</p>
      <div class="row" style={{ justifyContent: "flex-end", gap: "6px" }}><button class="btn" onClick={() => (current.value = null)}>{last ? t("Close") : ru ? "Закончить урок" : "End lesson"}</button></div>
    </div>
  );
}
