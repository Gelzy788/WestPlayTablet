# Remote Screen — план и архитектура (этап 1)

Фича: тот же экран WestPlay, что в игре, транслируется по локальной сети на веб-страницу на планшете
(Huawei MatePad T8, 1280×800, Huawei Browser). Касания на планшете работают как клики в **тот же экземпляр UI**.

Документ — результат исследования кода `v2.4.1` (ветка `feature/remote-screen`, код не менялся).

---

## 1. Карта кода

### 1.1 Приложение-компаньон и WebView2

| Что | Где |
|---|---|
| Компаньон (Tauri 2, окно с `ui/index.html`) | `app/src/main.rs` — `main()`, `start_host()` (стр. ~332) |
| Хост экрана кабины (библиотека) | `crates/host` (`westplay-host`), вызывается из `start_host` → `westplay_host::run(config, stop)` (`app/src/main.rs:388`) в **отдельном потоке процесса компаньона**, не отдельным процессом |
| Отдельный дев-хост | `crates/host/src/main.rs` (`westplay-host.exe [url] [--size WxH]`) |
| Протокол приложение ↔ плагин | `crates/shared` (`westplay-shared`) |
| Плагин в игре | `crates/plugin` (`westplay.dll`, SCS SDK) |
| Прочее | `crates/setup` (установка мода/плагина), `crates/mapdata`, `crates/maps`, `crates/probe` |
| UI | `ui/` (React + Vite): `index.html` — компаньон, `cabin.html` — экран кабины |

**Режим WebView2 — composition (offscreen).** `crates/host/src/webview.rs`:

- `Stage::new` (стр. 146) — `DispatcherQueueController` + `Windows.UI.Composition.Compositor`; корневой
  `ContainerVisual` 1280×720 (кадр) и вложенный `page` (страница, растянутая/сжатая по `set_page_place`).
- `OffscreenWebView::hosted` (стр. 254) — `CreateCoreWebView2CompositionController` на скрытом окне
  `STATIC` в (−32000, −32000), **окно отключено** (`EnableWindow(host, false)`, стр. 292): реальная мышь
  в страницу не попадает, ввод только программный. `SetRootVisualTarget(root)`, `SetRasterizationScale(1.0)`,
  прозрачный фон, `SetBounds(width×height)`.
- На одном `Stage` несколько WebView: страница кабины сверху (`lib.rs:266`, `stage.add(&webview, true)`),
  под ней — YouTube, YouTube Music, Spotify, Apple Music, плеер папки, вкладки Safari
  (`stage.add(&view, false)` в `youtube.rs:705`, `safari.rs:1136`, `spotify.rs:456` и т.д.).
  **Кадр — это композиция всех этих WebView**, а не одна страница.
- Всё живёт в одном STA-потоке хоста: `lib.rs::run()` (стр. 245), цикл `while !stop` (стр. 474),
  `pump_messages()` + `sleep(1 мс)` на каждом обороте.

### 1.2 Кадр UI

- `crates/host/src/capture.rs`:
  - `Capture::start` (стр. 88): `GraphicsCaptureItem::CreateFromVisual(stage.visual())` — **Windows Graphics
    Capture с визуала композиции**; пул `Direct3D11CaptureFramePool::CreateFreeThreaded`,
    `B8G8R8A8UIntNormalized`, 3 кадра, размер = размер `Stage` = **1280×720** (`SCREEN_WIDTH/HEIGHT`,
    `crates/shared/src/lib.rs:37`).
  - WGC отдаёт кадры **только при изменениях**; `FrameArrived` кладёт новейший в `Mailbox`.
  - `Capture::flush` (стр. 178), вызывается каждый оборот цикла (`lib.rs:488`): не чаще `MAX_FPS = 60`
    (стр. 42). `publish` (стр. 241) копирует кадр в свою текстуру **`clean`** (кадр как есть, без курсора и
    затемнения), `compose` (стр. 263) — в общую текстуру с затемнением (`brightness.rs`) и курсором
    (`cursor.rs`, Direct2D).
  - Формат: **BGRA8 UNORM в GPU-текстуре D3D11**, без сжатия, без PNG/JPEG. (PNG только для скриншотов:
    `webview.rs::capture_png`, через CDP/`CapturePreview` — не в пути кадров.)
- Pipeline строится и без игры (`lib.rs:627`, лог «capturing (game not seen yet)»), на GPU игры, если она
  известна (LUID из bridge).

### 1.3 Кадр → плагин

- **Общая D3D11-текстура по имени**: `gpu.rs::SharedFrame` (стр. 67/82) — `MISC_SHARED_NTHANDLE |
  SHARED_KEYEDMUTEX`, имя `Local\WestPlay.Frame.v8.{generation}` (`shared::frame_texture_name`, стр. 345).
  Keyed mutex как простой замок, `try_lock` с нулевым таймаутом с обеих сторон.
- **Общая память `Bridge`** (`Local\WestPlay.Bridge.v29`, `shared/src/lib.rs:350`): `HostBlock`
  (стр. 505: `frame_generation`, `frame_width/height`, `frame_seq` — счётчик кадров, `screen_enabled`,
  клавиша взаимодействия), `PluginBlock` (heartbeat, LUID GPU, `screen_layout`, `pointer`, телеметрия и т.д.).
  Атомики + `SeqLock`, без сообщений/очередей (кроме `KeyQueue`).
- Плагин: `crates/plugin/src/frame.rs::FrameSource::update` (стр. 39) открывает текстуру по имени, при
  изменении `frame_seq` копирует в локальную; `d3d.rs` подставляет её в текстуры экранов.

### 1.4 Ввод сейчас

1. **Кто ловит мышь:** плагин, `crates/plugin/src/input.rs` — хуки DirectInput8 (`GetDeviceState`,
   `GetDeviceData`). Пока зажата (или переключена) клавиша взаимодействия, игра мышь не видит, а
   относительные `dx/dy`, колесо и кнопки складываются в `Bridge.plugin.pointer` (`PointerBlock`,
   `shared/src/lib.rs:485`).
2. **Координаты:** хост, `crates/host/src/pointer.rs::Pointer::update` (стр. 158), вызывается каждый
   оборот (`lib.rs:758`). Мышь **относительная**: курсор хоста живёт в пикселях страницы (ширина × высота
   *раскладки* страницы, `Pointer::set_size`, стр. 143), с ускорением и «tap slop». Абсолютных координат
   нет вовсе.
3. **Доставка:**
   - в страницу кабины — `OffscreenWebView::send_mouse` → `ICoreWebView2CompositionController::SendMouseInput`
     (`webview.rs:698`);
   - в вкладку Safari, если курсор над ней (`pointer::WebArea`, стр. 90) — **CDP**
     `Input.dispatchMouseEvent` (`pointer.rs::web_event`, стр. 349), чтобы зажатый Alt/Ctrl не
     превращал клики в модифицированные.
4. Курсор рисует хост поверх кадра (`cursor.rs`), страница своего не рисует.
5. UI кабины слушает **pointer events** и сам делает drag-to-scroll (`ui/src/cabin/shell/dragScroll.ts`,
   `pointerdown` без фильтра по `pointerType`) — рассчитан на мышь, touch-событий не обрабатывает.

### 1.5 CDP и асинхронный рантайм

- **CDP есть:** `OffscreenWebView::devtools` (без ожидания ответа, `webview.rs:843`) и `devtools_answer`
  (с ожиданием, стр. 851) через `CallDevToolsProtocolMethod`. Уже используются `Input.dispatchMouseEvent`,
  `Input.dispatchKeyEvent`, `Input.insertText`, `Emulation.*`, `Runtime.evaluate` (`safari.rs`,
  `pointer.rs`). **Подписки на события CDP** (`GetDevToolsProtocolEventReceiver`) в коде нет — для
  `Page.screencastFrame` её пришлось бы добавить.
- **tokio** в `westplay-host` не используется. Есть только транзитивно через Tauri (`tauri::async_runtime`) и
  updater. Хост — синхронный STA-цикл, фоновая работа — `std::thread` + `mpsc` (`worker.rs`, `customize`,
  `maps`). HTTP/WebSocket-сервера в проекте нет.

### 1.6 Режимы экрана

**Кадр всегда один и того же размера — 1280×720 BGRA.** Меняется *раскладка* страницы внутри кадра:

- `shared::page_place(index, truck_id)` (`shared/src/lib.rs:113`) → `PagePlace { left, top, width, rows,
  height }`: страница раскладывается в `width × height` и сжимается по вертикали в `rows` строк кадра
  (`Stage::set_page_place`, `webview.rs:196`); игра растягивает обратно на стекло экрана.
- Применяется в `lib.rs::place_page` (стр. 2288) при смене `screen_layout` из плагина или грузовика;
  лог: `the page laid out WxH, shown in the frame's WxR from (L, T)`.
- Высоты раскладки (`page_height`, ширина 1280), т.е. реальное соотношение сторон на экране:

| layout | раскладка | соотношение |
|---|---|---|
| generic (Scania S/R 7") | 1280×793 | 1.614 |
| daf-2021, renault-t-2024 | 1280×720 | 1.778 (16:9) |
| scania-2025 | 1280×784 | 1.633 |
| scania-2025-advanced | 1280×711 | 1.800 |
| iveco-sway | 1280×717 | 1.785 |
| volvo-fh | 1280×731 | 1.751 |
| **tablet (планшет WestPlay)** | 1280×898 | 1.425 |
| scania-touring | 1280×730 | 1.753 |
| man-lions-24 | 1280×784 | 1.633 |
| ob-gps (моды автобусов) | только часть кадра (`glass`), своя на автобус | ≈1.61–1.80 |

Планшет MatePad T8 — 1280×800 (1.6), т.е. почти всегда будут небольшие поля (letterbox/pillarbox).

### 1.7 Настройки

- `crates/host/src/settings.rs`: `struct Settings` (стр. 23) — группы `interaction`, `keybinds`, `screen`,
  `look`, `graphics`, `sound`, `map`, `language`; JSON `settings.json` в `app_config_dir`
  (`%APPDATA%\app.westplay`), `SETTINGS_VERSION = 2`. Каждое поле `#[serde(deserialize_with = "lenient")]`
  + `default` → **новая группа не требует миграции**.
- Живое применение: `SharedSettings` + `generation()`; в цикле хоста блок
  `if applied_settings != Some(config.settings.generation())` (`lib.rs:723`).
- Компаньон: Tauri-команды `get_settings` / `update_settings` (`app/src/main.rs:175/182`), TS-тип
  `ui/src/companion/useSettings.ts` (`interface Settings`, стр. 7), страницы `ui/src/companion/pages/*`
  (`ScreenPage.tsx`, `Controls.tsx`).
- **Как добавить «Remote Screen»:** новая группа `remote: RemoteSettings { enabled: bool (false), port: u16
  (8765), … }` в `Settings`, зеркальное поле в `useSettings.ts`, переключатель + порт + адрес для планшета в
  `ScreenPage.tsx`; хост в блоке применения настроек запускает/останавливает сервер.

---

## 2. Сравнение вариантов

### A) Кадры из существующего пути «кадр → плагин», касания — через тот же механизм, что мышь

**Кадры:** в `Capture::publish` уже есть `clean` — кадр после всей композиции (страница + YouTube + Safari +
плееры), без курсора и затемнения. Раз в N мс копируем `clean` (или его прямоугольник `page_place`) в
staging-текстуру, читаем с `D3D11_MAP_FLAG_DO_NOT_WAIT` на следующем обороте (без простоя GPU), байты BGRA
отдаём рабочему потоку → JPEG → WebSocket.
**Ввод:** касание → абсолютная точка в пикселях раскладки страницы → `SendMouseInput` (как `Pointer`), а над
вкладкой Safari — CDP `Input.dispatchMouseEvent` (как `pointer.rs` уже делает).

- Файлы: новые `crates/host/src/remote.rs` (readback, ввод), новый крейт `crates/remote` (сервер, JPEG,
  страница для планшета); точки подключения в `capture.rs`, `lib.rs`, `pointer.rs`, `settings.rs`,
  `useSettings.ts`, `ScreenPage.tsx`, `Cargo.toml`.
- Задержка: WGC ≤16 мс + readback 1 оборот (~1–17 мс) + JPEG 1280×720 q≈70 ~8–20 мс (release) + Wi-Fi
  5–20 мс + декодирование на слабом планшете 10–30 мс → **≈50–100 мс**. Ввод: ~10–20 мс по сети + ≤1 мс до
  `SendMouseInput`.
- Нагрузка на ПК: копия 3,6 МБ на GPU (пренебрежимо), memcpy ~1 мс на потоке хоста, кодирование JPEG
  15–30 к/с — ~0,3–0,6 ядра в отдельном потоке; без клиентов — ноль (ничего не читается). Игру не трогает:
  плагин и bridge не меняются.
- Риски:
  - **Конфликт с вводом из игры** — оба источника шлют в одну страницу. Решается арбитражем в хосте (пока
    палец на планшете — мышь игры не доставляется и наоборот; после касания `LEAVE`, чтобы не залипал hover).
  - **DRM** — WGC снимает то же, что видит игра; защищённое видео (если есть) будет чёрным и в игре, и на
    планшете. Поведение одинаковое, нового риска нет.
  - **Фокус** — `SendMouseInput` работает при отключённом скрытом окне (так уже работает игра), фокус ОС не
    нужен.
  - Прозрачные области кадра (полоса OEM грузовика) в JPEG станут чёрными — приемлемо.
  - Нужно протащить `page_place` в remote, чтобы планшет показал страницу в правильной пропорции.

### B) CDP: `Page.startScreencast` + `Input.dispatchMouseEvent` / `Input.dispatchTouchEvent`

- Файлы: `webview.rs` (подписка `GetDevToolsProtocolEventReceiver("Page.screencastFrame")` +
  `Page.screencastFrameAck`), `lib.rs`, новый крейт сервера, настройки — примерно столько же.
- **Главная проблема — снимается только страница кабины.** YouTube, YouTube Music, Spotify, Apple Music,
  плеер и Safari — отдельные WebView *под* страницей на `Stage`; в скринкасте на их месте будет прозрачная
  дыра. Чтобы показать их, пришлось бы скринкастить каждый WebView и компоновать самим — по сути
  пересобирать то, что уже делает WGC.
- Задержка: Chromium сам кодирует JPEG, ack-протокол; на практике 30–100 мс, но поведение скринкаста для
  offscreen composition-WebView не проверено (риск троттлинга/пустых кадров).
- Нагрузка: кадры приходят **base64-строкой событием на STA-поток хоста** — том же, что публикует кадры
  игре; 30 к/с × ~150 КБ base64 → разбор и декодирование на этом потоке добавят джиттер экрану в игре.
  Плюс второе JPEG-кодирование в процессе браузера.
- Ввод: `dispatchTouchEvent` даёт `pointerType = touch`, а UI кабины рассчитан на мышь (свой drag-scroll,
  `touch-action` не настроен) → двойная прокрутка/жесты браузера. `dispatchMouseEvent` годится, но идёт
  асинхронно параллельно `SendMouseInput` из игры — возможен беспорядок событий.
- DRM: то же, что и A. Фокус: CDP-ввод фокус не требует.

### Рекомендация: **вариант A**

1. Показывает **ровно то, что в игре** (вся композиция `Stage`, включая видео и Safari) — это и есть
   требование «экран один, зрителей два». B этого не может без собственной композиции.
2. Не нагружает STA-поток хоста (тяжёлое — в рабочих потоках), не трогает плагин, bridge и игру.
3. Ввод идёт тем же путём, что мышь игры (`SendMouseInput` + CDP для Safari) — UI получает привычные
   mouse/pointer-события, drag-to-scroll работает как есть.
4. Изменения в существующих файлах — несколько строк точек подключения; основное — в новых модулях.

Из B берём только идею ack-протокола (backpressure) для WebSocket.

---

## 3. Архитектура выбранного варианта

```
STA-поток хоста (lib.rs::run)
  Capture::publish ──(clean)──> remote.rs: CopyResource → staging[2] ──Map(DO_NOT_WAIT)──> BGRA Vec
                                                                                        │ latest-wins slot
  pointer.update(...)  <── арбитраж ── remote.rs: input queue (mpsc) <──┐               ▼
                                                                        │   westplay-remote: поток-кодировщик
                                                                        │     BGRA → crop(page_place) → JPEG
                                                                        │               ▼
                                                                        └── westplay-remote: сервер
                                                                             TcpListener 0.0.0.0:port
                                                                             GET /  → страница планшета
                                                                             GET /ws → WebSocket (поток на клиента)
```

- **`crates/remote` (`westplay-remote`, новый, без `windows`)**: `std::net` + синхронный `tungstenite`
  (без tokio — согласуется с остальным хостом); JPEG через `image` (уже в дереве, feature `jpeg`) или
  `jpeg-encoder` (быстрее) — выбрать замером на этапе 3. Страница планшета — `crates/remote/client/`
  (vanilla HTML/JS, `include_str!`), без React: Huawei Browser и слабое железо.
- **`crates/host/src/remote.rs`**: владеет `westplay_remote::Server`, staging-текстурами, переводом касаний в
  `SendMouseInput`/CDP; включается настройкой.
- Частота: не чаще `remote.max_fps` (по умолчанию 20), только когда пришёл новый кадр WGC **и** клиент
  подтвердил предыдущий (`ack`) — медленный планшет не копит очередь. Последний JPEG хранится и сразу
  отдаётся новому клиенту (при статичном UI WGC кадров не шлёт).
- Обрезка: на планшет уходит прямоугольник `page_place` (`left, top, width, rows`), плюс размер раскладки
  `width × height` — планшет растягивает его по вертикали в правильную пропорцию.

---

## 4. Протокол WebSocket

Один WebSocket `ws://<ПК>:<port>/ws`. Текстовые сообщения — JSON с полем `t`; кадры — бинарные.

### ПК → планшет

| Сообщение | Содержание |
|---|---|
| `{"t":"hello","v":1,"server":"westplay-remote/2.4.1"}` | сразу после подключения |
| `{"t":"layout","frameW":1280,"frameH":720,"cropX":0,"cropY":0,"cropW":1280,"cropH":720,"pageW":1280,"pageH":793,"layout":"generic"}` | при подключении и при каждой смене `page_place`; `pageW×pageH` — пропорция показа, по ней же нормируются касания |
| **binary**: `[0]=0x01 тип "frame"`, `[1..5)` seq u32 LE, `[5..9)` cropW u16 + cropH u16 LE, далее JPEG | кадр; ширина/высота JPEG = `cropW×cropH` (сжатые строки, растягиваются на клиенте до `pageH`) |
| `{"t":"state","game":true,"screen":true}` | игра запущена / WestPlay открыт на экране (для заглушки «нет игры») |
| `{"t":"pong","id":N}` | ответ на `ping` (замер RTT) |
| `{"t":"bye","reason":"disabled"}` | сервер выключается настройкой |

### Планшет → ПК

| Сообщение | Содержание |
|---|---|
| `{"t":"hello","v":1,"w":1280,"h":800,"dpr":1}` | при подключении |
| `{"t":"ack","seq":N}` | кадр N отрисован — можно слать следующий |
| `{"t":"down","x":0.512,"y":0.330}` | палец опущен; x, y — доли 0..1 от области страницы (`pageW×pageH`) |
| `{"t":"move","x":…,"y":…}` | движение пальца (не чаще rAF, только при нажатом) |
| `{"t":"up","x":…,"y":…}` | палец поднят |
| `{"t":"cancel"}` | касание отменено (второй палец, уход со страницы) → `LEFT_BUTTON_UP` + `LEAVE` |
| `{"t":"wheel","dy":-120}` | (опц.) двухпальцевый скролл как колесо |
| `{"t":"ping","id":N}` | замер задержки |

Хост переводит касание в мышь: `down` → `MOVE` + `LEFT_BUTTON_DOWN`, `move` → `MOVE` (с ключом левой
кнопки), `up` → `MOVE` + `LEFT_BUTTON_UP` + `LEAVE`. Точка: `x × pageW`, `y × pageH` в пикселях раскладки
страницы — те же, что у `Pointer`. Над видимой вкладкой Safari (`WebArea`) — CDP `Input.dispatchMouseEvent`
с её зумом, как в `pointer.rs`. Мультитач не поддерживается (одна «мышь»).

Арбитраж: пока на планшете палец опущен (и 300 мс после `up`), `Pointer` не шлёт события игры; если клавиша
взаимодействия зажата в игре, касания с планшета игнорируются до её отпускания (первым пришёл — первым
обслужен).

---

## 5. Новые и изменяемые файлы

**Новые**

| Файл | Назначение |
|---|---|
| `crates/remote/Cargo.toml`, `src/lib.rs` | крейт `westplay-remote`: `Server::start(port)`, `stop()`, `publish_frame(bgra, layout)`, `take_input()` |
| `crates/remote/src/http.rs` | `GET /` (страница), `GET /ws` (upgrade), всё остальное 404 |
| `crates/remote/src/ws.rs` | клиенты, ack/backpressure, широковещание |
| `crates/remote/src/encode.rs` | BGRA → crop → JPEG, поток-кодировщик, latest-wins |
| `crates/remote/src/protocol.rs` | типы сообщений (serde), разбор/валидация, тесты |
| `crates/remote/client/index.html`, `client.js` | страница планшета: canvas/img, касания, переподключение, полноэкранный режим |
| `crates/host/src/remote.rs` | readback из `clean`, перевод касаний в `SendMouseInput`/CDP, жизненный цикл по настройке |
| `docs/REMOTE_PLAN.md` | этот документ |

**Изменяемые (только точки подключения)**

| Файл | Изменение |
|---|---|
| `Cargo.toml` (workspace) | `members += "crates/remote"` |
| `crates/host/Cargo.toml` | зависимость `westplay-remote` |
| `crates/host/src/lib.rs` | `mod remote;`; создать `Remote` до цикла; в блоке применения настроек — `remote.apply(&settings.remote)`; каждый оборот — `remote.turn(...)` (кадр + ввод); в `place_page` — сообщить `page_place` |
| `crates/host/src/capture.rs` | доступ к `clean` + счётчик кадров страницы (`pub fn page_frame(&self) -> Option<(&ID3D11Texture2D, u64)>`) |
| `crates/host/src/pointer.rs` | `pub(crate)` вход для абсолютной точки (переиспользует `web_event`/`WebArea`) и флаг «подавить ввод игры» |
| `crates/host/src/settings.rs` | `pub remote: RemoteSettings { enabled, port, max_fps, quality }` + корректировка значений |
| `ui/src/companion/useSettings.ts` | поле `remote` в `Settings` |
| `ui/src/companion/pages/ScreenPage.tsx` | переключатель Remote Screen, порт, адрес `http://<IP>:<port>/` для планшета |
| `CHANGELOG.md`, `CLAUDE.md` | статус этапов |

Плагин (`crates/plugin`), `crates/shared` и `ui/cabin` **не меняются**.

---

## 6. План по этапам

> В `CLAUDE.md` этапы 2–6 ещё не расписаны (там только 0 и 1). Предлагаю такую разбивку; после согласования
> её нужно перенести в раздел «Статус» `CLAUDE.md`.

**Этап 2 — настройка и каркас сервера.**
`RemoteSettings` (выкл. по умолчанию) + TS-тип + переключатель и порт в компаньоне. Крейт `westplay-remote`:
`TcpListener`, отдача заглушки `GET /`, WebSocket `hello`/`ping`. Хост запускает/останавливает сервер по
настройке. Проверка: с выключенной фичей поведение не меняется; с включённой — планшет открывает страницу и
видит `hello`. Тесты на `protocol.rs` и корректировку настроек.

**Этап 3 — кадры.**
`capture.rs`: доступ к `clean`. `host/remote.rs`: staging ×2, `DO_NOT_WAIT`, только при наличии клиентов.
Кодировщик JPEG в отдельном потоке, crop по `page_place`, сообщение `layout`, бинарные кадры, `ack`,
последний кадр новому клиенту. Страница планшета рисует кадр в правильной пропорции. Замер: к/с, задержка,
CPU (лог раз в минуту рядом с `performance.rs`).

**Этап 4 — касания.**
`down/move/up/cancel` → `SendMouseInput` (страница) / CDP (Safari). Арбитраж с мышью из игры, `LEAVE` после
касания. На клиенте: нормировка координат по области кадра, `touch-action: none`, подавление
жестов/контекстного меню браузера. Тесты перевода координат и арбитража (как `pointer.rs` тестирует `step`).

**Этап 5 — клиент для Huawei MatePad T8.**
Полноэкранный режим, Wake Lock (или заглушка-видео), автопереподключение, заглушка «игра не запущена»,
адаптивные качество/частота (по RTT и ack), проверка в Huawei Browser и Chrome. Опционально — показ адреса QR-кодом в компаньоне.

**Этап 6 — защита и выпуск.**
Токен доступа (случайный, в URL, показывается в компаньоне), слушать только при включённой фиче, правило
брандмауэра/подсказка, логирование (`log!`), README-раздел, CHANGELOG, обновление `CLAUDE.md`, полный прогон
`cargo build/test --workspace` и `npm run build/test --prefix ui`.

---

## 7. Неясности, которые можно проверить только запуском игры

1. **Нагрузка в игре:** падает ли FPS игры при включённом Remote Screen (JPEG 20 к/с) — на этапе 3 сравнить
   FPS и лог `performance.rs` с фичей и без.
2. **Какие layout реально у ваших грузовиков:** строка лога `the page laid out WxH, shown in the frame's WxR
   from (L, T)` в `Documents\WestPlay\logs\app.log` для каждого грузовика и для планшета WestPlay.
3. **Брандмауэр Windows:** появится ли запрос на входящие подключения для `westplay.exe` и какой профиль сети
   (частная/общедоступная) у вашего Wi-Fi.
4. **Без игры:** pipeline строится и без игры — проверить, что планшет показывает UI, когда ETS2 не запущен,
   и как ведёт себя страница (заглушка «игра остановлена»).
5. **WestPlay «закрыт» на экране грузовика** (`screen_enabled`/кнопка открыть-закрыть): что должен видеть
   планшет — тот же экран или заглушку.
6. **Видео и DRM:** видно ли в игре видео YouTube / обложки Spotify и Apple Music; если в игре чёрное — на
   планшете будет так же.
7. **Курсор в игре:** не «прыгает» ли курсор/hover на экране в кабине после касаний планшета, и удобен ли
   выбранный арбитраж, когда одновременно держат клавишу взаимодействия.
8. **Safari-вкладка:** клики с планшета по сайтам во вкладке Safari (маршрутизация через CDP).
9. **Ввод текста:** нужна ли клавиатура планшета для полей (поиск в Maps/Safari) — сейчас текст идёт с
   клавиатуры ПК через плагин (`typing.rs`); если нужно — отдельный этап.
10. **Huawei Browser:** бинарные WebSocket, `createImageBitmap`, полноэкранный режим, Wake Lock на MatePad T8.
