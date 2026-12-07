# Журнал оркестратора

Ведёт агент-оркестратор по [`ORCHESTRATOR.md`](ORCHESTRATOR.md). Источник правды для продолжения после перезапуска: эта таблица плюс
`git log --merges main`. Человек может заглядывать сюда в любой момент.

Статусы: `pending` — не начат · `running` — субагент работает · `verifying` — оркестратор проверяет · `fixing` — субагент исправляет
после красных проверок (попытка k/3) · `merged` — влит в `main` · `blocked` — не влит, причина в колонке · `skipped` — зависит от blocked.

## Задачи

| № | Промпт | Ветка | Зависит от | Статус | Попыток | Merge-коммит | Тесты (cargo / ui / i18n) | Заметки, блокеры |
|---|---|---|---|---|---|---|---|---|
| 2026-12-07 23:14 | 618fa87 | ok (b6e74d5..618fa87): 05, 01, 11 |
| 01 | sketch-conflict-groups | tenon/sketch-conflict-groups | — | merged | 1 | 83b10c9 | 134 ok / ok / ok | decisions 0017 (перенумерована из 0016) |
| 02 | solver-fallback-validation | tenon/solver-fallback | 01 | running | 1 |  |  |  |
| 03 | sketch-analysis | tenon/sketch-analysis | 01 | running | 1 |  |  | отчёт DONE (7af36b7), decisions 0023; ждёт проверки |
| 04 | constraint-active-block | | 02, 03 | pending | 0 | | | |
| 05 | sketch-autoconstraints | tenon/sketch-autoconstraints | — | merged | 1 | 6bb9f72 | 129 ok / ok / ok | decisions 0016; arc midpoint gives only coincident (core midpoint is lines only) |
| 06 | sketch-split-rotate-scale | | 04 | pending | 0 | | | |
| 07 | freecad-test-corpus | tenon/freecad-corpus | — | merged | 1 | 2d3e6d2 | 144 ok / ok / ok | decisions 0018 (перенумерована из 0016); 42 файла, непочиненное — в таблице теста |
| 08 | solver-curves-ellipse | | 06, 07 | pending | 0 | | | |
| 09 | bspline-poles | | 08 | pending | 0 | | | |
| 10 | solver-sparse-large | | 09 | pending | 0 | | | |
| 11 | edge-history-names | tenon/edge-history-names | — | merged | 1 | e901121 | 143 ok / ok / ok | decisions 0019; скругления пока не дают ключи своим рёбрам |
| 12 | extrude-upto-patterns | | 11 | pending | 0 | | | |
| 13 | hole-threads | tenon/hole-threads | — | verifying | 1 |  |  | отчёт DONE (ca274b0), decisions 0020 |
| 14 | drawing-balloons-centerlines | tenon/drawing-balloons | — | running | 1 |  |  | отчёт DONE (d6550cf), decisions 0021; ждёт проверки после 13 (draw.rs) |
| 15 | sketch-intersection-external | | 09 | pending | 0 | | | |
| 16 | live-measurements | tenon/live-measurements | 11 | running | 1 |  |  |  |
| 17 | expressions-rename-sketch-dims | tenon/expr-rename | — | running | 1 |  |  |  |
| 18 | viewport-pivot-selection-filter | tenon/viewport-pivot | — | running | 1 |  |  |  |
| 19 | datum-attach-modes | | 12 | pending | 0 | | | |
| 20 | modeled-conical-threads | | 13 | pending | 0 | | | |

## Пуши в origin

| Когда | Коммит main | Результат |
|---|---|---|

## Вопросы к человеку

(оркестратор пишет сюда то, что не смог решить сам; работа при этом не останавливается)

## Хронология

(одна строка на событие: время, что случилось)

- 2026-12-07 18:43 — 01: запущен субагент t01
- 2026-12-07 18:43 — 05: запущен субагент t05
- 2026-12-07 18:43 — 07: запущен субагент t07
- 2026-12-07 18:43 — 11: запущен субагент t11
- 2026-12-07 19:03 — 13: запущен субагент t13
- 2026-12-07 19:03 — 05: отчёт DONE (6753796), начата проверка; запись decisions 0016
- 2026-12-07 19:14 — 05: проверки зелёные, влит в main (6bb9f72)
- 2026-12-07 19:14 — Оркестратор остановлен: исчерпан лимит использования. В работе остались 01, 07, 11, 13 (субагенты; их ветки и worktree в .claude/worktrees/). Продолжить — перезапуском промпта ORCHESTRATOR.md (раздел 7).
- 2026-12-07 23:02 — 01: отчёт DONE (14537a8); в ветку влит main, запись decisions перенумерована 0016→0017; начата проверка
- 2026-12-07 23:02 — 11: отчёт DONE (d1d3996), ждёт проверки после 01
- 2026-12-07 23:02 — 07, 13: субагенты оборваны лимитом API; отправлено продолжение (попытка та же)
- 2026-12-07 23:02 — 14: запущен субагент t14
- 2026-12-07 23:02 — Найдено: общий CARGO_TARGET_DIR отдаёт устаревшие артефакты крейтов рабочего пространства из чужого worktree. Проверки оркестратора теперь начинаются с cargo clean -p <крейты рабочего пространства> в target-verify; субагентам сказано делать так же при расхождениях
- 2026-12-07 23:04 — 01: проверки зелёные, влит в main (83b10c9)
- 2026-12-07 23:05 — 02: запущен субагент t02
- 2026-12-07 23:05 — 11: начата проверка
- 2026-12-07 23:13 — 07: отчёт DONE (295c5b0), ждёт проверки
- 2026-12-07 23:14 — 11: проверки зелёные, влит в main (e901121)
- 2026-12-07 23:14 — 03: запущен субагент t03
- 2026-12-07 23:14 — 07: начата проверка
- 2026-12-07 23:14 — Пуш main в origin: 618fa87
- 2026-12-07 23:24 — 07: проверки зелёные, влит в main (2d3e6d2)
- 2026-12-07 23:25 — Диск 12 ГБ (<15): target-verify очищен; t13 собирает в свой target-t13 (2.8 ГБ), удалю после него
- 2026-12-07 23:26 — 13: отчёт DONE (ca274b0); влит main, начата проверка
- 2026-12-07 23:26 — 17: запущен субагент t17
- 2026-12-07 23:27 — 14: отчёт DONE (d6550cf), ждёт проверки
- 2026-12-07 23:27 — 18: запущен субагент t18
- 2026-12-07 23:37 — 03: отчёт DONE (7af36b7), ждёт проверки
- 2026-12-07 23:38 — 16: запущен субагент t16
