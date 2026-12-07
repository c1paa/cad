# Журнал оркестратора

Ведёт агент-оркестратор по [`ORCHESTRATOR.md`](ORCHESTRATOR.md). Источник правды для продолжения после перезапуска: эта таблица плюс
`git log --merges main`. Человек может заглядывать сюда в любой момент.

Статусы: `pending` — не начат · `running` — субагент работает · `verifying` — оркестратор проверяет · `fixing` — субагент исправляет
после красных проверок (попытка k/3) · `merged` — влит в `main` · `blocked` — не влит, причина в колонке · `skipped` — зависит от blocked.

## Задачи

| № | Промпт | Ветка | Зависит от | Статус | Попыток | Merge-коммит | Тесты (cargo / ui / i18n) | Заметки, блокеры |
|---|---|---|---|---|---|---|---|---|
| 01 | sketch-conflict-groups | | — | pending | 0 | | | |
| 02 | solver-fallback-validation | | 01 | pending | 0 | | | |
| 03 | sketch-analysis | | 01 | pending | 0 | | | |
| 04 | constraint-active-block | | 02, 03 | pending | 0 | | | |
| 05 | sketch-autoconstraints | | — | pending | 0 | | | |
| 06 | sketch-split-rotate-scale | | 04 | pending | 0 | | | |
| 07 | freecad-test-corpus | | — | pending | 0 | | | |
| 08 | solver-curves-ellipse | | 06, 07 | pending | 0 | | | |
| 09 | bspline-poles | | 08 | pending | 0 | | | |
| 10 | solver-sparse-large | | 09 | pending | 0 | | | |
| 11 | edge-history-names | | — | pending | 0 | | | |
| 12 | extrude-upto-patterns | | 11 | pending | 0 | | | |
| 13 | hole-threads | | — | pending | 0 | | | |
| 14 | drawing-balloons-centerlines | | — | pending | 0 | | | |
| 15 | sketch-intersection-external | | 09 | pending | 0 | | | |
| 16 | live-measurements | | 11 | pending | 0 | | | |
| 17 | expressions-rename-sketch-dims | | — | pending | 0 | | | |
| 18 | viewport-pivot-selection-filter | | — | pending | 0 | | | |
| 19 | datum-attach-modes | | 12 | pending | 0 | | | |
| 20 | modeled-conical-threads | | 13 | pending | 0 | | | |

## Пуши в origin

| Когда | Коммит main | Результат |
|---|---|---|

## Вопросы к человеку

(оркестратор пишет сюда то, что не смог решить сам; работа при этом не останавливается)

## Хронология

(одна строка на событие: время, что случилось)
