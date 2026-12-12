# CLAUDE.md — форк WestPlay с Remote Screen

Контекст для сессий Claude Code в этом репозитории (`Gelzy788/WestPlayTablet`).

## Что это за форк

- Основа — **WestPlay 2.4.1** (тег `v2.4.1`), последняя версия с открытым кодом под **GPL-3.0-or-later**.
  Начиная с 3.0.0-beta.1 upstream (`enes-less/WestPlay`) удалил исходники и перешёл на закрытую лицензию,
  которая запрещает изменять и дизассемблировать программу. Ничего не брать из бинарников 3.x.
- **Цель форка — фича Remote Screen.** Тот же экран WestPlay, что показывается в игре, транслируется по
  локальной сети на веб-страницу на Android-планшете: Huawei MatePad T8, 1280×800, слабое железо,
  Huawei Browser. Касания на планшете возвращаются обратно и работают как клики в **тот же экземпляр UI**.
  Экран один, зрителей два: приборка в игре и планшет.

## Правила

- **Минимально трогать существующий код**, чтобы правки upstream было легко переносить. Новое — в отдельных
  модулях или крейтах. В существующих файлах — только точки подключения (несколько строк).
- **Фича выключаемая.** По умолчанию выключена и не меняет обычную работу WestPlay (игра, компаньон, плагин).
- **После каждого изменения проект должен собираться**: `cargo build --workspace` и `npm run build --prefix ui`.
  Тесты (`cargo test --workspace`, `npm test --prefix ui`) не должны ломаться.
- **Лицензия GPL-3.0-or-later сохраняется**: `LICENSE` не трогать, новые файлы под той же лицензией.
- Переименование (идентификатор `app.westplay`, имя `westplay.dll`, папки) **пока не делаем**.
- Коммиты небольшие, по одному на логический шаг. Пуш в `upstream` запрещён (`DISABLED`).
- **Никогда не сливать `upstream/main`**: там нет кода, такое слияние удалит весь репозиторий.
  Upstream нужен только чтобы следить за тегами и README (`git fetch upstream --tags`).

## Где что лежит (для Remote Screen)

- `crates/host` (`westplay-host`) — рендерит экран кабины (`ui/cabin.html`) в offscreen WebView2.
  - `capture.rs`: Windows Graphics Capture → общая D3D11-текстура, не чаще `MAX_FPS`. WGC отдаёт кадры
    только при изменениях. Курсор дорисовывает `cursor.rs`.
  - `pointer.rs`: ввод мышью из bridge → `webview.send_mouse(...)` (`webview.rs`, `SendMouseInput`).
    Сюда же логично подключать касания с планшета.
  - `lib.rs`: `run()` — STA-поток хоста, цикл сообщений, публикация кадров.
- `crates/shared` — протокол bridge между приложением и плагином: кадр в общей текстуре с keyed mutex
  и общая память `Bridge` (атомики и SeqLock).
- `crates/plugin` (`westplay.dll`) — SCS SDK плагин в игре: хуки D3D11 (`d3d.rs`, `frame.rs`),
  перехват DirectInput (`input.rs`), клавиатура (`keyboard.rs`).
- `app/` — компаньон на Tauri 2. `app/src/update.rs`: автообновление **выключено** (`UPDATES = false`).
- `ui/` — React + Vite: `index.html` (компаньон), `cabin.html` (экран кабины), `dev-map.html`.

## Сборка и запуск

Требования: Rust stable (edition 2024, ≥ 1.85), Node.js 24, VS Build Tools 2022 (C++ и Windows SDK),
WebView2 Runtime. Всё ставится и запускается в PowerShell из корня репозитория.

```powershell
npm ci                                   # корень + ui (postinstall); если правит ui/package-lock.json, откатить
npm run build --prefix ui                # UI → ui/dist (нужен для сборки app)
cargo build --workspace                  # debug: target\debug\westplay.exe, westplay-host.exe, ...
cargo build --release -p westplay-plugin -p westplay-probe -p westplay-maps   # плагин для игры
npm run dev                              # компаньон (debug) + Vite на :5173 с HMR
```

- Debug-компаньон берёт плагин **только** из `target\release\westplay.dll` (`app/src/setup.rs`, `plugin_file`).
  После правок в `crates/plugin` пересобрать release-плагин при закрытой игре и переустановить через компаньон.
- `npm run dev` перед стартом запускает `tools/dev/sweep.ps1`: тот закрывает оставшиеся `westplay*.exe` из
  `target\` и Vite этого репозитория на порту 5173.
- Только UI в браузере, без игры: `npm run dev --prefix ui`, затем `http://localhost:5173/` и `/cabin.html`.
- Тесты: `cargo test --workspace`, `npm test --prefix ui`.
- Плагин ставится в `<ETS2>\bin\win_x64\plugins\` (`westplay.dll` + `westplay-probe.exe`).
  У пользователя ETS2 лежит в `D:\SteamLibrary\steamapps\common\Euro Truck Simulator 2`.
- Логи: `Documents\WestPlay\logs\app.log`, `plugin.log`.

## Подводные камни

- Одновременно работает **только один WestPlay** (mutex `Local\WestPlay.Instance`). Если запущен другой,
  дев-сборка сразу молча выходит. Официальный 3.0.0 удалён 2026-12-11, его данные сохранены в
  `*.backup-2026-12-11` рядом с оригиналами (`Documents\WestPlay`, `%LOCALAPPDATA%\app.westplay`,
  `%APPDATA%\app.westplay`), плагин — в `Documents\WestPlay-plugin-backup-2026-12-11`.
- Данные общие с официальной версией (`%LOCALAPPDATA%\app.westplay`: профили WebView2 и карты). 2.4.1 при
  первом запуске удалила карту от 3.0.0 `europe-6b256e9c9da2ffa0`; её копия есть в бэкапе.
- Предупреждение cargo «output filename collision … westplay.pdb» досталось от оригинала и ни на что не влияет.
- В `crates/host/Cargo.toml` неиспользуемая зависимость `base64` (предупреждение, тоже из оригинала).

## Статус

Обновлять в конце каждого этапа.

- [x] **Этап 0 — подготовка (2026-12-11).** `main` = `v2.4.1` + `tools/dev/sweep.ps1` + отключённое
  автообновление + пометка о форке в README + этот файл. Ветка `feature/remote-screen` создана от `main`.
  Проект собирается, дев-компаньон запускается. Плагин в игру ещё не установлен (мастер настройки
  компаньона, шаг «установка»).
- [x] Этап 1 — Remote Screen: план и архитектура (`docs/REMOTE_PLAN.md`, выбран вариант A).
- [x] **Этап 2 — сервер и поток кадров (2026-12-13).** Крейт `crates/remote_screen` (`westplay-remote-screen`):
  axum на своём tokio-рантайме в отдельном потоке, `0.0.0.0:port`, страница `/` и `/ws` вшиты в бинарник, hello
  `{type,width,height,version}`, кадры — бинарные JPEG, только последний (`watch`). Хост (`crates/host/src/remote.rs`)
  читает `clean` из `capture.rs` через staging + `DO_NOT_WAIT` и только при подключённых клиентах; масштаб и JPEG —
  в потоке кодировщика. Настройки `remoteScreen` в `settings.json` (выкл., порт 8765, 1024 px, q70, 30 к/с).
  Без касаний, без кадрирования по `page_place`, без переключателя в компаньоне (пока правка `settings.json`).
  Без игры: `cargo run -p westplay-remote-screen --example serve` — тестовые кадры.
- [x] **Этап 3 — веб-клиент для планшета (2026-12-13).** `crates/remote_screen/client/`: `index.html` + `app.js`
  (ES5, без сборки), `manifest.json`, `icon-256/512.png`, `nosleep.webm` (беззвучное видео 64×36, 2,8 с,
  записано MediaRecorder'ом) — всё вшито через `include_str!/include_bytes!` в `server.rs`. Canvas, letterbox
  считает `fitFrame()` (+ `toFrame()` для касаний на этапе 4, `window.WestPlayRemote`); декодируется только
  новейший кадр (`createImageBitmap` → `close()`, иначе `<img>` + `revokeObjectURL`), рисуется в rAF.
  Переподключение 1→2→4→8→10 с, плашка «Подключение к WestPlay…». По касанию — fullscreen + видео (Wake Lock
  только на https). Тройное касание в левый верхний угол — отладка. Проверено в Chromium 1280×800 и на планшете (тестовый сервер `serve`).
