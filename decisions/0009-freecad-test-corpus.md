# 0009. Тестовые файлы FreeCAD скачиваются, а не хранятся в репозитории

- Дата: 2026-12-07
- Статус: accepted
- Кто: Vladislav Glazunov, агент Claude

## Контекст

Импорт FCStd (`crates/core/src/import_freecad.rs`) проверен на небольшом числе файлов. В репозитории FreeCAD около 60 `.FCStd`
(`data/tests/*.fcstd`: PadTest, PocketTest, Crank и др.) и тесты эскиза (`src/Mod/Sketcher/SketcherTests/*.py`). Эти файлы под LGPL;
положить их в MIT-репозиторий можно только с оговорками ([0002](0002-freecad-ideas-not-code.md)).

## Решение

- Скрипт `scripts/fetch-freecad-corpus.sh` скачивает нужные файлы по закреплённому коммиту FreeCAD (sparse checkout или raw-ссылки GitHub)
  в кеш вне репозитория: `$TENON_BUILD_CACHE/freecad-corpus` (по умолчанию `~/Library/Caches/tenon-build/freecad-corpus` или
  `~/.cache/tenon-build/freecad-corpus`) и пишет туда `SOURCE.md` с лицензией и коммитом.
- Тест `crates/core/tests/freecad_corpus.rs` ищет кеш; если его нет, печатает, как скачать, и пропускается (не падает).
- CI вызывает скрипт перед `cargo test` и кеширует папку.
- Список файлов и ожидания (сколько операций восстановлено, какие шаги заменены исходной геометрией) — в самом тесте, своими словами.

## Альтернативы

- Положить файлы в `tests/data/freecad/` с их лицензией: смешанные лицензии в репозитории, лишний вес.
- Git-подмодуль FreeCAD: огромный, медленный.

## Последствия

- Локально без сети корпусные тесты пропускаются; CI их гоняет всегда.
- Коммит FreeCAD обновляется вручную и отдельной записью в `SOURCE.md`.
