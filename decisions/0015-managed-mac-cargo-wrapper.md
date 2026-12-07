# 0015. На управляемом Mac cargo запускается через `scripts/cargo.sh` с `OBJC2_PATCHED=1`

- Дата: 2026-12-07
- Статус: accepted
- Кто: Vladislav Glazunov, агент Claude

## Контекст

Школьный Mac человека убивает любой процесс, в командной строке которого есть запрещённое слово (название браузера Op-era). Оно есть
в именах фич `objc2-foundation` и `objc2-app-kit` (`NSOp…eration`, `NSPrintOp…eration`), а cargo передаёт фичи компилятору через `--cfg`
и `--check-cfg`, поэтому сборка окна падает с SIGKILL. Коммит `6d5d9b2` добавил `scripts/objc2-patched.toml` (копии крейтов
с переименованными фичами из `github.com/c1paa/objc2-patched`) и `OBJC2_PATCHED=1 scripts/package-mac.sh`. Но `OBJC2_PATCHED=1 cargo test`
сам по себе ничего не меняет: переменную читает только скрипт.

## Решение

- `scripts/cargo.sh` — обёртка над cargo: без `OBJC2_PATCHED` просто `cargo "$@"`; с ним — `cargo --config scripts/objc2-patched.toml "$@"`,
  а `Cargo.lock` после запуска возвращается к состоянию до сборки (сначала `cargo metadata` записывает в него намеренно добавленные зависимости).
- На этом Mac все сборки и тесты Rust (и людей, и агентов): `OBJC2_PATCHED=1 scripts/cargo.sh test --workspace` и т. п. Правило записано
  в `AGENTS.md`. CI и обычные машины ничего не меняют.

## Альтернативы

- Постоянный `[patch]` в `Cargo.toml`: все сборки зависели бы от форка на GitHub.
- `NO_WINDOW=1`: тесты окна не собирались бы вовсе.

## Последствия

- Нужна сеть при первой сборке (git-зависимости). Если форк недоступен — сообщить человеку, не менять `Cargo.toml`.
