# Промпты: идеи FreeCAD в Tenon

План работ по разбору FreeCAD (декабрь 2026; локальный файл `docs/freecad-analysis.md`, в git не входит). Каждый промпт самодостаточен:
скопируй файл целиком в нового агента. Общие правила (лицензия, `decisions/`, проверки, ветки) повторены в конце каждого промпта.
Ключевые решения, на которых держится план, уже записаны в [`../decisions/`](../decisions/README.md) (0001–0015).

**Запустить всё сразу** можно одним агентом-оркестратором: [`ORCHESTRATOR.md`](ORCHESTRATOR.md). Он раздаёт промпты субагентам по волнам,
проверяет, вливает в `main`, иногда пушит и ведёт журнал [`PROGRESS.md`](PROGRESS.md).

**Сборка на этом Mac** — только `OBJC2_PATCHED=1 scripts/cargo.sh …` (см. `AGENTS.md`, [`decisions/0015`](../decisions/0015-managed-mac-cargo-wrapper.md)).

`main.md` — исходный промпт проекта, к этому плану не относится.

## Список

| № | Промпт | Что получится | Главные файлы | Объём |
|---|---|---|---|---|
| 01 | [sketch-conflict-groups](01-sketch-conflict-groups.md) | Группы конфликтующих ограничений, «удалите c7», удаление лишних одной командой | `solver.rs`, `sketch.rs`, `tools/model.rs`, `sketcher.tsx`, `panels.tsx` | 3–4 дня |
| 02 | [solver-fallback-validation](02-solver-fallback-validation.md) | LM → DogLeg → BFGS → дополненная система; откат «вывернутой» геометрии | `solver.rs`, `sketch.rs` | 2–3 дня |
| 03 | [sketch-analysis](03-sketch-analysis.md) | Открытые концы с координатами, почти совпадающие точки, `fix:true`, понятная ошибка экструзии | `sketch.rs`, `feature.rs`, `tools/model.rs`, `panels.tsx` | 2 дня |
| 04 | [constraint-active-block](04-constraint-active-block.md) | Выключить ограничение без удаления; `block` | `sketch.rs`, `sketcher.tsx`, `import_freecad.rs` | 1–2 дня |
| 05 | [sketch-autoconstraints](05-sketch-autoconstraints.md) | Касательное продолжение, середины, шаг угла, H/V везде | `sketcher.tsx`, `sketchmath.ts` | 2–3 дня |
| 06 | [sketch-split-rotate-scale](06-sketch-split-rotate-scale.md) | Split, поворот и масштаб выделенного, скругление с сохранением угла | `sketch.rs`, `tools/model.rs`, окно | 2–3 дня |
| 07 | [freecad-test-corpus](07-freecad-test-corpus.md) | Файлы FreeCAD скачиваются и проверяются в CI | `scripts/`, `tests/freecad_corpus.rs`, `ci.yml`, `import_freecad.rs` | 1–2 дня |
| 08 | [solver-curves-ellipse](08-solver-curves-ellipse.md) | `AngleViaPoint`, точка на кривой, эллипс в решателе, импорт эллипсов | `solver.rs`, `sketch.rs`, `import_freecad.rs` | 1–1.5 недели |
| 09 | [bspline-poles](09-bspline-poles.md) | Полюса сплайна двигает решатель, гладкое сопряжение | `solver.rs`, `sketch.rs`, `import_freecad.rs` | 1.5–2 недели |
| 10 | [solver-sparse-large](10-solver-sparse-large.md) | `faer` для больших компонент, бенчмарк на 2000 элементов | `solver.rs`, `Cargo.toml`, `bench` | 3–5 дней |
| 11 | [edge-history-names](11-edge-history-names.md) | Второй ключ рёбер по истории, подпись, состояние «ссылка потеряна» | `kernel/cpp/model.cpp`, `feature.rs`, `eval.rs`, `describe.rs` | 2–3 недели |
| 12 | [extrude-upto-patterns](12-extrude-upto-patterns.md) | Extrude `next` и `to_body`; массивы по точкам и вдоль кривой | `feature.rs`, `spec.rs` | 1 неделя |
| 13 | [hole-threads](13-hole-threads.md) | ISO крупная и мелкая, UNC/UNF, G в `threads.rs` | `threads.rs` (новый), `feature.rs` (hole) | 2 дня |
| 14 | [drawing-balloons-centerlines](14-drawing-balloons-centerlines.md) | Позиции со связью с BOM, таблица BOM, осевые и центровые | `draw.rs`, `tools/inspect.rs`, `tools/assembly.rs` | 3–5 дней |
| 15 | [sketch-intersection-external](15-sketch-intersection-external.md) | Сечение тела плоскостью эскиза как внешняя геометрия | `sketch.rs`, ядро (сечение) | 3–4 дня |
| 16 | [live-measurements](16-live-measurements.md) | Измерения как объекты документа, доступные из выражений | `tools/inspect.rs`, `crates/doc`, `panels.tsx` | 3–5 дней |
| 17 | [expressions-rename-sketch-dims](17-expressions-rename-sketch-dims.md) | Переписывание выражений при переименовании; `s1.width` | `crates/doc/src/expr.rs`, правки имён в `crates/core` | 3–4 дня |
| 18 | [viewport-pivot-selection-filter](18-viewport-pivot-selection-filter.md) | Вращение вокруг точки под курсором; фильтр выделения по `spec.rs` | `viewport.ts`, `panels.tsx` | 2–3 дня |
| 19 | [datum-attach-modes](19-datum-attach-modes.md) | Недостающие способы задать плоскость, ось, точку | `spec.rs`, `feature.rs` | 2–3 дня |
| 20 | [modeled-conical-threads](20-modeled-conical-threads.md) | NPT/BSPT (конические) и моделируемая винтовая резьба: `hole {modeled}`, операция `thread` | `threads.rs`, `feature.rs`, `spec.rs`, `draw.rs` | 1–1.5 недели |

## Порядок и параллельность

Три независимых потока плюс одиночные задачи. Внутри потока промпты трогают одни и те же файлы, поэтому идут **по очереди**: следующий
запускается от `main`, в который влит предыдущий.

```
Поток A, эскиз и решатель (solver.rs, sketch.rs, tools/model.rs):
  01 ──► 02 ─┐
         03 ─┴─► 04 ──► 06 ──► 08 ──► 09 ──► 10
                                            └──► 15   (15 и 10 можно параллельно: 10 в solver.rs, 15 в sketch.rs и ядре)
Поток B, операции и имена (feature.rs, spec.rs, model.cpp):
  11 ──► 12 ──► 19
Поток C, окно эскиза:      05            (параллельно с потоком A; мелкие конфликты в sketcher.tsx)
Поток D, резьбы:          13 ──► 20
Одиночные, в любой момент: 07, 14, 16, 17, 18
```

Рекомендуемые волны (не больше 5–6 агентов одновременно):

| Волна | Запустить | Условие |
|---|---|---|
| 1 | **01, 05, 07, 11, 13, 14** | сразу; 07 лучше влить до 08 |
| 2 | **02, 03, 17, 18, 20** | после слияния 01 (для 02 и 03); 20 после 13; 17, 18 независимы |
| 3 | **04, 12, 16** | 04 после 02 и 03; 12 после 11; 16 лучше после 11 |
| 4 | **06, 19** | 06 после 04; 19 после 12 |
| 5 | **08** | после 06 (и 07) |
| 6 | **09** | после 08 |
| 7 | **10, 15** | после 09, параллельно |

## Пересечения по файлам (что сливать аккуратно)

| Файл | Промпты |
|---|---|
| `crates/core/src/solver.rs` | 01, 02, 08, 09, 10 — строго по очереди |
| `crates/core/src/sketch.rs` | 01, 02 (мало), 03, 04, 06, 08, 09, 15 — по очереди; 02 ∥ 03 допустимо |
| `crates/core/src/tools/model.rs` | 01, 03, 04, 06 |
| `crates/core/src/feature.rs` | 03 (одна ошибка), 11, 12, 13 (только hole), 19, 20 (hole, новая `thread`) |
| `crates/core/src/spec.rs` | 12, 13, 19, 20 |
| `crates/core/src/threads.rs` | 13, 20 — строго по очереди |
| `crates/core/src/draw.rs` | 13 (выноски), 14, 20 (выноски) |
| `crates/core/src/import_freecad.rs` | 04, 07, 08, 09, 12 (мало) |
| `crates/core/src/tools/inspect.rs` | 14, 16 (разные функции) |
| `ui/src/sketcher.tsx` | 01, 03, 04, 05, 06 |
| `ui/src/panels.tsx` | 01, 03, 16, 18 |
| `ui/src/i18n.ts` | почти все: конфликты только в добавленных строках, решаются объединением |
| `decisions/README.md` | все, кто пишет записи: при слиянии объединить строки таблицы, номера перенумеровать |

## Что сознательно не делаем

Список и причины — в [`decisions/0011`](../decisions/0011-what-not-to-copy.md): гипербола и парабола, закон Снеллиуса, carbon copy, MultiTransform,
Spreadsheet, сварочные знаки, штриховка PAT, двухуровневый SQP, OndselSolver, «верстаки», Body/Tip,
модальные диалоги, настройки решателя в окне. Список случаев DXF из FreeCAD берём по мере ошибок, без отдельного промпта.

## Ответы человека (2026-12-07)

Открытых вопросов нет. Ответы:

1. **Слияние.** Агенты могут вливать в `main` сами после зелёных проверок; под оркестратором вливает только оркестратор, push иногда, без
   force ([`decisions/0012`](../decisions/0012-agents-merge-after-green-tests.md)).
2. **Ветка `tenon/sketch-shapes`.** Её работа уже в `main` (слияние `caf7d62`; дерево ветки совпадает с влитым коммитом `447893a`). Сама ветка
   осталась на старой истории до переписывания авторов (общего предка с `main` нет), поэтому повторно её не вливаем; поток A начинается сразу.
3. **Резьбы.** Конические NPT/BSPT и моделируемая резьба — в объёме: промпт [20](20-modeled-conical-threads.md),
   [`decisions/0013`](../decisions/0013-thread-scope-conical-modeled.md).
4. **Размер бинарника.** +~2 МБ от `faer` допустимо, без cargo-фичи ([`decisions/0014`](../decisions/0014-faer-binary-size-accepted.md)).
5. **Язык записей решений.** Остаётся русский.
