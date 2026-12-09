# gmsv_libgit2

A server-side Garry's Mod binary module (`gmsv`) for working with Git from Lua via [libgit2](https://libgit2.org/).

- Язык/стек: Rust + [gmod-rs](https://github.com/WilliamVenner/gmod-rs) + [git2-rs](https://github.com/rust-lang/git2-rs) (биндинги libgit2).
- No external `git` and no system `.so/.dll` dependencies: libgit2 and OpenSSL are vendored and statically linked into the module.
- Blocking operations (`clone`, `fetch`, `push`, `pull`, `rebase`, etc.) run **non-blockingly**: they return a `Task` and execute in a worker thread.
- The module is intended for **server-side** use (GMod server / `x86-64` branch).

Документация GMod по бинарным модулям: <https://wiki.facepunch.com/gmod/Creating_Binary_Modules> (страница Rust: <https://wiki.facepunch.com/gmod/Creating_Binary_Modules:_Rust>).

## Contents

- [Установка](#установка)
- [Сборка](#сборка)
- [Модель работы](#модель-работы)
- [Покрытие API](#покрытие-api)
- [Lua API: глобальный модуль](#lua-api-глобальный-модуль)
- [Lua API: Task](#lua-api-task)
- [Lua API: Repository](#lua-api-repository)
- [Примеры для GMod-сервера](#примеры-для-gmod-сервера)
- [Ограничения и безопасность](#ограничения-и-безопасность)

## Installation

1. Соберите модуль под нужную платформу (см. [Сборка](#сборка)).
2. Переименуйте файл по правилам именования бинарных модулей GMod.
3. Положите файл в `garrysmod/lua/bin/`.
4. Загрузите в Lua: `require("libgit2")`.

| Platform | Build target | Build artifact | Имя в `garrysmod/lua/bin/` |
|---|---|---|---|
| Linux x64 (`x86-64` branch) | `x86_64-unknown-linux-gnu` | `libgmsv_libgit2.so` | `gmsv_libgit2_linux64.dll` |
| Linux x86 (main) | `i686-unknown-linux-gnu` | `libgmsv_libgit2.so` | `gmsv_libgit2_linux.dll` |
| Windows x64 (`x86-64` branch) | `x86_64-pc-windows-msvc` | `gmsv_libgit2.dll` | `gmsv_libgit2_win64.dll` |
| Windows x86 (main) | `i686-pc-windows-msvc` | `gmsv_libgit2.dll` | `gmsv_libgit2_win32.dll` |

> Important: по соглашению GMod на Linux/macOS модуль тоже кладётся с расширением `.dll` (фактически это `.so`). См. <https://wiki.facepunch.com/gmod/Creating_Binary_Modules:_CMake#naminglocation>.

Check after installation:

```lua
-- lua/autorun/server/git_check.lua
require("libgit2")

print("[libgit2] version:", util.TableToJSON(libgit2.version()))
print("[libgit2] features:", util.TableToJSON(libgit2.features()))
```

## Build

Requirements:
- Rust nightly (gmod-rs uses a nightly feature).
- Target toolchain for the selected platform.

Commands:

```bash
# Linux x64
cargo build --release --target x86_64-unknown-linux-gnu

# Linux x86
cargo build --release --target i686-unknown-linux-gnu

# Windows x64
cargo build --release --target x86_64-pc-windows-msvc

# Windows x86
cargo build --release --target i686-pc-windows-msvc
```

Build notes:
- `git2` используется с features `vendored-libgit2`, `vendored-openssl`, `https`, `ssh` — сторонние git/libgit2/openssl runtime не нужны.
- На Linux системный `glibc` остаётся системной зависимостью среды запуска (это нормально для бинарного модуля GMod).
- `rust-toolchain.toml` фиксирует nightly.

## How it works

### Asynchronous (non-blocking)

Все потенциально блокирующие операции выполняются в Rust worker-пуле и возвращают объект `Task` сразу.

```lua
-- Клонируем удалённый репозиторий
require("libgit2")

local task = libgit2.clone("https://github.com/facepunch/garrysmod.git", "garrysmod/data/gm")

hook.Add("Think", "my_git_poll", function()
    local status, value = task:poll()
    if status == "pending" then return end

    hook.Remove("Think", "my_git_poll")

    if status == "ok" then
        print("Готово:", tostring(value))
    else
        print("Ошибка:", istable(value) and value.message or tostring(value))
    end
end)
```

You can also pass a callback: the module registers a `Think` hook (`gmsv_libgit2_drain`) and calls the callback on the main thread.

```lua
-- Открываем существующий репозиторий
libgit2.open("garrysmod/data/repo", function(repo, err)
    if err then
        ErrorNoHalt("[git] " .. err.message .. "\n")
        return
    end

    print("Открыт репозиторий:", repo:path())
end)
```

### Linear code: `async` + `await`

`libgit2.async` runs a function in a coroutine. `libgit2.await` accepts a function which receives one `done` callback; it returns the callback arguments unchanged. LibGit2 async operations call `done(value, nil)` or `done(nil, err)`.

```lua
libgit2.async(function()
    local repo, err = libgit2.await(function(done)
        return libgit2.open("garrysmod/data/repo", done)
    end)
    assert(not err, err and err.message or "open failed")

    local _ok, fetch_err = libgit2.await(function(done)
        return repo:fetch("origin", {}, done)
    end)
    assert(not fetch_err, fetch_err and fetch_err.message or "fetch failed")

    local _ok2, push_err = libgit2.await(function(done)
        return repo:push("origin", { refspec = "refs/heads/main" }, done)
    end)
    assert(not push_err, push_err and push_err.message or "push failed")

    repo:free()
end)
```

No nested callback ladder is required. `await` returns `nil, err` when an async operation reports an error; check it and return/roll back explicitly. Runtime errors inside the coroutine are rethrown.

### Возврат ошибок

- Синхронные ошибки аргументов: обычно `nil, err`.
- Ошибки async-операций: приходят как второй аргумент callback’а или как результат `task:poll()` со статусом `"error"`.
- Ошибка — таблица вида `{ code = "...", class = "...", message = "..." }`.

```lua
-- Проверяем, является ли путь git-репозиторием
local repo, err = libgit2.is_repo("garrysmod/data/nope")
if err then
    print(err.code, err.class, err.message)
end
-- is_repo возвращает bool, но для других sync-функций используйте nil,err проверку
```

### Учётные данные (приватные репозитории)

Для `clone/fetch/push/pull/ls_remote/submodule_update` можно передать `cred`:

```lua
-- Клонируем удалённый репозиторий
local opts = {
    cred = {
        username = "token",
        token = "ghp_xxx" -- HTTPS PAT
    }
}

libgit2.clone("https://github.com/private/repo.git", "garrysmod/data/repo", opts, function(repo, err)
    if err then print(err.message) return end
    print("ok")
end)
```

Поддерживаемые поля `cred`:
- HTTPS: `username`, `password`, `token`
- SSH: `username`, `private_key_path`, `public_key_path` (опц.), `private_key` (ключ в памяти), `passphrase`, `use_agent`

### Пути

Ограничений по путям нет (по требованию): можно работать с любым путём, доступным процессу сервера.

## API coverage

| Область | Реализовано | Не реализовано / примечания |
|---|---|---|
| Загрузка модуля | `gmod13_open/close`, глобальная таблица `libgit2`, auto-drain Think hook | — |
| Async | Worker-пул, `Task` (`poll/cancel/is_done/progress/id`), callback на main thread | Потоковый progress в Lua (сейчас API progress есть у Task, но события прогресса не стримятся детально) |
| Repo lifecycle | `open/init/clone/discover/is_repo`, `path/workdir/is_bare/is_empty/is_shallow/state/head/set_head/free/id` | `open_ext/init_ext` со всеми флагами libgit2 |
| Auth/сеть | HTTPS token/password, SSH key path/memory/passphrase/agent; `fetch/push/pull/ls_remote` | Кастомные транспортные backends |
| Refs/reflog/revparse | `refs/ref_create/ref_delete/reference_symbolic_create/reference_name_to_id/reference_glob/revparse/reflog/reflog_append/reflog_delete` | Пошаговый ref iterator object |
| Commits/objects/ODB | `log/commit/commit_lookup/object_lookup/blob/blob_create/tree/odb_read/odb_write/odb_exists/odb_hash/odb_foreach/pack` | Custom ODB backend |
| Index/workdir | `status/status_file/is_path_ignored/add_path/add_all/remove_path/index_entries/index_conflicts/index_write_tree/index_read_tree/checkout/checkout_index/reset/reset_default` | Построчные patch callbacks |
| Branch/tag | `branches/create/delete/move/set_upstream/upstream`, `tags/create_lightweight/create_annotated/delete/lookup` | — (основной набор покрыт) |
| Diff/merge/rebase/apply | `diff_workdir/diff_index/diff_tree/diff_patch`, `merge_base/merge_analysis/merge/merge_commits`, `cherry_pick/revert/rebase/apply_to_tree/apply/ahead_behind/graph_descendant_of/cherrypick_commit/revert_commit` | Пошаговый rebase object |
| Stash/inspect/notes | `stash_*`, `blame/describe`, `notes/note_create/note_read/note_delete` | — (основной набор покрыт) |
| Submodules/worktrees | `submodules/submodule_init/sync/update/add`, `worktrees/worktree_add/prune/lock/unlock` | open/worktree object lifecycle |
| Низкоуровневые C-хуки | — | Custom ODB/refdb/transport registration, refdb transactions, packbuilder stepwise object, stateful revwalk/rebase handles (требуют отдельного Lua-контракта владения/потоков) |

## Lua API: глобальный модуль

Загрузка:

```lua
-- Пример использования
require("libgit2")
```

После `require("libgit2")` в глобальном пространстве доступна таблица `libgit2`.

### `libgit2.version()`

**Описание:** Возвращает версию libgit2, с которой собран модуль. Полезно для диагностики и логов при старте сервера.

Возвращает таблицу с версией libgit2.

**Returns:** `{ major = number, minor = number, rev = number, string = "x.y.z", crate = "..." }`

```lua
-- Получаем версию libgit2, с которой собран модуль
local v = libgit2.version()
print("libgit2:", v.string)
```

```lua
-- Проверяем версию перед использованием
local v = libgit2.version()
if v.major < 1 then
    print("Старая версия libgit2")
end
```

### `libgit2.features()`

**Описание:** Показывает, с какими возможностями собрана libgit2 (HTTPS/SSH/NSEC). Нужно, чтобы заранее понять, доступны ли сетевые протоколы.

Возвращает поддерживаемые возможности сборки.

**Returns:** `{ https = bool, ssh = bool, nsec = bool }`

```lua
-- Смотрим, собран ли модуль с поддержкой HTTPS/SSH
local f = libgit2.features()
print("HTTPS:", f.https, "SSH:", f.ssh)
```

```lua
-- Если SSH не поддерживается, заранее выводим понятную ошибку
if not libgit2.features().ssh then
    ErrorNoHalt("Модуль собран без SSH\n")
end
```

### `libgit2.open(path)`

**Описание:** Открывает существующий Git-репозиторий по пути (обычная рабочая папка или `.git`). Используется, когда репозиторий уже есть на диске.

Открывает существующий репозиторий.

**Parameters:**
- `path` (`string`) — путь к репозиторию (рабочая директория или `.git`).

**Returns:** `Task` (результат `ok` — `Repository`).

```lua
-- Открываем существующий репозиторий по пути
libgit2.open("garrysmod/data/myrepo", function(repo, err)
    -- err != nil, если путь не репозиторий или нет доступа
    if err then print(err.message) return end

    -- repo — объект Repository, можно вызывать методы
    print(repo:path())
end)
```

```lua
-- Запускаем открытие репозитория без callback
local t = libgit2.open("/srv/gmod/data/configs")
-- Позже проверяем результат через t:poll() в Think/таймере
```

### `libgit2.init(path, bare?)`

**Описание:** Создаёт новый Git-репозиторий по указанному пути. В режиме `bare=true` создаётся bare-репозиторий без рабочей директории (обычно для серверного хранения).

Создаёт новый репозиторий.

**Parameters:**
- `path` (`string`) — путь.
- `bare` (`boolean`, опц.) — bare-репозиторий (по умолчанию `false`).

**Returns:** `Task` (результат `ok` — `Repository`).

```lua
-- Создаём обычный репозиторий (с рабочей папкой)
libgit2.init("garrysmod/data/newrepo", false, function(repo, err)
    if err then print(err.message) return end

    -- workdir() вернёт путь к рабочей папке
    print("Создан:", repo:workdir())
end)
```

```lua
-- Создаём bare-репозиторий (без рабочей папки, только git-данные)
libgit2.init("garrysmod/data/newrepo.git", true, function(repo, err)
    if err then return end
    print("Bare:", repo:is_bare())
end)
```

### `libgit2.clone(url, path, opts?)`

**Описание:** Клонирует удалённый репозиторий в локальный путь. Поддерживает выбор ветки и учётные данные (HTTPS token/password, SSH key/agent).

Клонирует репозиторий.

**Parameters:**
- `url` (`string`) — URL удалённого репозитория.
- `path` (`string`) — локальный путь назначения.
- `opts` (`table`, опц.):
  - `branch` (`string`) — ветка.
  - `bare` (`boolean`) — bare clone.
  - `cred` (`table`) — учётные данные.

**Returns:** `Task` (результат `ok` — `Repository`).

```lua
-- Клонируем удалённый репозиторий
libgit2.clone("https://github.com/Facepunch/garrysmod.git", "garrysmod/data/gm_src", {
    branch = "master"
}, function(repo, err)
    if err then print("Clone failed:", err.message) return end
    print("Clone OK:", repo:path())
end)
```

```lua
-- Клонируем удалённый репозиторий
libgit2.clone("git@github.com:org/private.git", "garrysmod/data/private", {
    cred = {
        username = "git",
        private_key_path = "/home/gmod/.ssh/id_ed25519",
        passphrase = ""
    }
}, function(repo, err)
    if err then ErrorNoHalt(err.message .. "\n") return end
end)
```

### `libgit2.discover(path)`

**Описание:** Ищет корень git-репозитория, поднимаясь вверх от указанного пути. Удобно, когда известен только путь внутри репозитория.

Ищет корень репозитория, начиная с `path`.

**Parameters:**
- `path` (`string`).

**Returns:** `Task` (результат `ok` — строка пути).

```lua
-- Ищем корень git-репозитория от указанного пути
libgit2.discover("garrysmod/data/myrepo/lua", function(path, err)
    if err then print("Не репозиторий") return end
    print("Найден .git:", path)
end)
```

```lua
-- Ищем корень git-репозитория от указанного пути
libgit2.discover(game.GetIPAddress() and "garrysmod" or ".", function(path)
    print(path)
end)
```

### `libgit2.is_repo(path)`

**Описание:** Быстрая синхронная проверка: является ли путь git-репозиторием. Ничего не открывает как handle и не возвращает Task.

Проверяет, является ли путь git-репозиторием (синхронно).

**Parameters:**
- `path` (`string`).

**Returns:** `boolean`.

```lua
-- Проверяем, является ли путь git-репозиторием
if libgit2.is_repo("garrysmod/data/configs") then
    print("Это git-репозиторий")
end
```

```lua
-- Проверяем, является ли путь git-репозиторием
local ok = libgit2.is_repo("garrysmod/addons/my_addon")
print(ok and "repo" or "not repo")
```

### `libgit2._drain()`

**Описание:** Внутренняя функция модуля: забирает завершённые async-задачи и вызывает их Lua-callback’и. Обычно вызывать не нужно — модуль сам ставит `Think` хук.

Внутренняя функция. Вызывается автоматически хуком `Think` (`gmsv_libgit2_drain`). Можно вызвать вручную, если вы управляете циклом сами.

```lua
-- Вручную обрабатываем завершённые async-задачи
hook.Add("Think", "gmsv_libgit2_drain", function()
    libgit2._drain()
end)
```

```lua
-- ручной drain (например, в своём таймере)
timer.Create("git_drain", 0.1, 0, function()
    libgit2._drain()
end)
```

## Lua API: Task

Любая async-операция возвращает `Task`.

### `task:poll()`

**Описание:** Проверяет текущее состояние async-задачи без блокировки. Используйте в `Think`/таймере, если не передавали callback.

Проверяет состояние задачи (неблокирующе).

**Returns:**
- `"pending"` — ещё выполняется.
- `"ok", result` — завершено успешно.
- `"error", err` — ошибка (`err` — таблица `{code,class,message}`).
- `"cancelled", err` — отменено.
- `"gone"` — состояние задачи не найдено.

```lua
-- Открываем существующий репозиторий
local t = libgit2.open("garrysmod/data/repo")

timer.Create("poll_git", 0.1, 0, function()
    local status, res = t:poll()
    if status == "pending" then return end
    timer.Remove("poll_git")

    if status == "ok" then print("repo:", res:path())
    else print("err:", res.message) end
end)
```

```lua
-- Проверяем состояние задачи без блокировки сервера
local status, result = task:poll()
if status == "ok" then
    -- result может быть Repository, string, table, bool
    PrintTable(istable(result) and result or { result = result })
end
```

### `task:cancel()`

**Описание:** Запрашивает отмену задачи. Отмена кооперативная: задача помечается отменённой, а сетевые/долгие операции остановятся в безопасной точке.

Запрашивает отмену задачи.

**Returns:** `boolean` (удалось ли пометить как отменённую).

```lua
-- Клонируем удалённый репозиторий
local t = libgit2.clone(url, path)
t:cancel()
```

```lua
-- Пример использования
if not t:is_done() then
    print("cancel:", t:cancel())
end
```

### `task:is_done()`

**Описание:** Возвращает `true`, если задача уже завершилась (успех, ошибка или отмена).

Проверяет, завершена ли задача (успех/ошибка/отмена).

**Returns:** `boolean`.

```lua
-- Проверяем, завершилась ли задача
print(task:is_done())
```

```lua
-- Проверяем, завершилась ли задача
if task:is_done() then
    local _, res = task:poll()
    print(res)
end
```

### `task:progress()`

**Описание:** Возвращает накопленные события прогресса задачи и очищает внутренний буфер. Сейчас это базовый канал прогресса (детальный стриминг сетевого прогресса может быть расширен).

Возвращает накопленные события прогресса (массив) и очищает буфер.

**Returns:** `table` (массив).

```lua
-- Забираем события прогресса задачи
local events = task:progress()
for _, e in ipairs(events) do PrintTable(e) end
```

```lua
-- Забираем события прогресса задачи
timer.Create("prog", 0.5, 0, function()
    local p = task:progress()
    if #p > 0 then print("progress events:", #p) end
end)
```

### `task:id()`

**Описание:** Возвращает номер задачи. Удобно, если хотите различать задачи в логах.

Возвращает числовой ID задачи.

**Returns:** `number`.

```lua
-- Получаем ID задачи для логов
print("task id:", task:id())
```

```lua
-- Забираем изменения с remote
local t = libgit2.fetch(repo, "origin")
MsgN("started task #" .. t:id())
```

## Lua API: Repository

Объект `Repository` возвращается в успешном результате `libgit2.open/init/clone`.

Все методы, возвращающие `Task`, можно вызывать:
- с callback последним аргументом: `repo:status(function(res, err) end)`
- или без callback и опрашивать `task:poll()`.

### Базовые

#### `repo:free()`

Освобождает handle репозитория.

**Returns:** `true` или `nil, err`.

```lua
-- Освобождаем репозиторий
repo:free()
```

```lua
-- Освобождаем репозиторий
local ok, err = repo:free()
if not ok then print(err.message) end
```

#### `repo:id()`

Внутренний ID handle.

**Returns:** `number`.

```lua
-- Получаем ID задачи для логов
print(repo:id())
```

```lua
-- Получаем ID задачи для логов
local id = repo:id()
MsgN("repo handle #" .. id)
```

#### `repo:path()`

Путь к `.git` директории.

**Returns:** `string`.

```lua
-- Получаем путь к .git
print(repo:path())
```

```lua
-- Получаем путь к .git
file.Write("last_repo.txt", repo:path())
```

#### `repo:workdir()`

Рабочая директория (или `nil` для bare).

**Returns:** `string|nil`.

```lua
-- Получаем путь к рабочей папке
print(repo:workdir())
```

```lua
-- Получаем путь к рабочей папке
local wd = repo:workdir()
if wd then print("workdir:", wd) else print("bare repo") end
```

#### `repo:is_bare()`

**Returns:** `boolean`.

```lua
-- Проверяем, bare-репозиторий или обычный
print(repo:is_bare())
```

```lua
-- Проверяем, bare-репозиторий или обычный
if repo:is_bare() then return end
```

#### `repo:is_empty()`

**Returns:** `boolean`.

```lua
-- Проверяем, есть ли уже коммиты
if repo:is_empty() then print("Пустой репозиторий") end
```

```lua
-- Проверяем, есть ли уже коммиты
local empty = repo:is_empty()
```

#### `repo:is_shallow()`

**Returns:** `boolean`.

```lua
-- Проверяем, неполная ли история
print("shallow:", repo:is_shallow())
```

```lua
-- Проверяем, неполная ли история
if repo:is_shallow() then print("Неполная история") end
```

#### `repo:state()`

Состояние репозитория (`clean`, `merge`, `rebase`, `cherry_pick` и т.д.).

**Returns:** `string`.

```lua
-- Смотрим текущее состояние репозитория
print(repo:state())
```

```lua
-- Смотрим текущее состояние репозитория
if repo:state() ~= "clean" then
    print("Репозиторий в состоянии:", repo:state())
end
```

#### `repo:head()`

Информация о HEAD.

**Returns:** `table` (`name`, `shorthand`, `is_branch`, `oid` и т.д.) или `nil, err`.

```lua
-- Смотрим, куда указывает HEAD
local h = repo:head()
print(h.shorthand, h.oid)
```

```lua
-- Смотрим, куда указывает HEAD
local h = repo:head()
if h and h.is_branch then
    print("Текущая ветка:", h.shorthand)
end
```

#### `repo:set_head(name)`

Устанавливает HEAD.

**Parameters:** `name` (`string`) — refname, например `refs/heads/main`.

**Returns:** `Task<bool>`.

```lua
-- Переключаем HEAD на другую ссылку
repo:set_head("refs/heads/main", function(ok, err)
    if err then print(err.message) end
end)
```

```lua
-- Переключаем HEAD на другую ссылку
local t = repo:set_head("refs/heads/develop")
```

#### `repo:state_cleanup()`

Очищает состояние репозитория (MERGE/CHERRY_PICK/rebase state).

**Returns:** `Task<bool>`.

```lua
-- Сбрасываем незавершённое состояние репозитория
repo:state_cleanup(function(ok, err) print(ok, err and err.message) end)
```

```lua
-- Сбрасываем незавершённое состояние репозитория
repo:state_cleanup()
```

#### `repo:message()` / `repo:remove_message()`

Читает/очищает сообщение репозитория (например MERGE_MSG).

**Returns:** `Task<string|bool>`.

```lua
-- Читаем служебное сообщение Git
repo:message(function(msg, err)
    if not err then print(msg) end
end)
```

```lua
-- Удаляем служебное сообщение Git
repo:remove_message(function(ok) print("cleaned:", ok) end)
```

### Конфиг

#### `repo:config_get(key)`

**Parameters:** `key` (`string`).

**Returns:** `Task<string|number|bool|nil>`.

```lua
-- Читаем значение из git config
repo:config_get("user.name", function(v, err)
    print("user.name =", v)
end)
```

```lua
-- Читаем значение из git config
repo:config_get("remote.origin.url", function(url)
    print(url)
end)
```

#### `repo:config_set(key, value)`

**Parameters:** `key` (`string`), `value` (`string`).

**Returns:** `Task<bool>`.

```lua
-- Записываем значение в git config
repo:config_set("user.name", "GMod Server", function(ok) end)
repo:config_set("user.email", "server@example.com", function(ok) end)
```

```lua
-- Записываем значение в git config
repo:config_set("core.autocrlf", "false")
```

#### `repo:config_delete(key)`

**Parameters:** `key` (`string`).

**Returns:** `Task<bool>`.

```lua
-- Удаляем ключ из git config
repo:config_delete("user.name", function(ok, err) end)
```

```lua
-- Удаляем ключ из git config
repo:config_delete("old.key")
```

### Ссылки / revparse / reflog

#### `repo:refs()`

Список ссылок.

**Returns:** `Task<table[]>` (элементы: `name`, `shorthand`, `oid`).

```lua
-- Получаем список ссылок
repo:refs(function(refs)
    for _, r in ipairs(refs) do print(r.name, r.oid) end
end)
```

```lua
-- Получаем список ссылок
repo:refs(function(refs)
    PrintTable(refs)
end)
```

#### `repo:ref_create(name, target, force?)`

Создаёт прямую ссылку.

**Parameters:** `name` (`string`), `target` (`string` revspec), `force` (`bool`, опц.).

**Returns:** `Task<string>` (имя ссылки).

```lua
-- Создаём ссылку
repo:ref_create("refs/heads/backup", "HEAD", false, function(name, err) end)
```

```lua
-- Создаём ссылку
repo:ref_create("refs/tags/marker", "HEAD", true)
```

#### `repo:ref_delete(name)`

**Parameters:** `name` (`string`).

**Returns:** `Task<bool>`.

```lua
-- Удаляем ссылку
repo:ref_delete("refs/heads/old-branch", function(ok) end)
```

```lua
-- Удаляем ссылку
repo:ref_delete("refs/tags/tmp")
```

#### `repo:reference_symbolic_create(name, target, force?)`

Создаёт символическую ссылку.

**Parameters:** `name`, `target` (refname), `force`.

**Returns:** `Task<string>`.

```lua
-- Создаём символическую ссылку
repo:reference_symbolic_create("HEAD", "refs/heads/main", true)
```

```lua
-- Создаём символическую ссылку
repo:reference_symbolic_create("refs/heads/alias", "refs/heads/master", false)
```

#### `repo:reference_name_to_id(name)`

**Parameters:** `name` (`string`).

**Returns:** `Task<string>` (OID).

```lua
-- Получаем OID по имени ссылки
repo:reference_name_to_id("HEAD", function(oid) print(oid) end)
```

```lua
-- Получаем OID по имени ссылки
repo:reference_name_to_id("refs/heads/main", function(oid) end)
```

#### `repo:reference_glob(glob)`

**Parameters:** `glob` (`string`), например `"refs/heads/*"`.

**Returns:** `Task<string[]>`.

```lua
-- Ищем ссылки по маске
repo:reference_glob("refs/heads/*", function(names)
    PrintTable(names)
end)
```

```lua
-- Ищем ссылки по маске
repo:reference_glob("refs/remotes/origin/*", function(names) end)
```

#### `repo:revparse(spec)`

**Parameters:** `spec` (`string`) — например `HEAD~1`, `main`, `abc123`.

**Returns:** `Task<table>` (`oid`, `kind`).

```lua
-- Разбираем revspec в объект
repo:revparse("HEAD~3", function(obj, err)
    if not err then print(obj.oid, obj.kind) end
end)
```

```lua
-- Разбираем revspec в объект
repo:revparse("origin/main", function(obj) print(obj.oid) end)
```

#### `repo:revwalk(opts?)`

Обходит историю (revwalk) и возвращает массив OID.

**Параметры opts:** `push` (revspec), `push_head` (bool, default true), `hide` (revspec), `topo`, `time`, `reverse`, `limit`.

**Returns:** `Task<string[]>`.

```lua
-- Обходим историю коммитов
repo:revwalk({ push = "HEAD", limit = 20 }, function(oids)
    for _, oid in ipairs(oids) do print(oid) end
end)
```

```lua
-- Обходим историю коммитов
repo:revwalk({ push = "main", hide = "v1.0.0", limit = 100 }, function(oids) end)
```

#### `repo:reflog(name?)`

**Parameters:** `name` (`string`, по умолчанию `"HEAD"`).

**Returns:** `Task<table[]>` (`new_oid`, `old_oid`, `message`, `committer`).

```lua
-- Читаем журнал изменений ссылки
repo:reflog("HEAD", function(entries)
    for _, e in ipairs(entries) do print(e.message, e.new_oid) end
end)
```

```lua
-- Читаем журнал изменений ссылки
repo:reflog("refs/heads/main", function(entries) PrintTable(entries) end)
```

#### `repo:reflog_append(name, oid, message?)`

**Returns:** `Task<bool>`.

```lua
-- Добавляем запись в reflog
repo:reflog_append("HEAD", "0000000000000000000000000000000000000000", "manual")
```

```lua
-- Добавляем запись в reflog
repo:reflog_append("refs/heads/main", someOid, "deploy marker")
```

#### `repo:reflog_delete(name)`

**Returns:** `Task<bool>`.

```lua
-- Удаляем reflog ссылки
repo:reflog_delete("refs/heads/old")
```

```lua
-- Удаляем reflog ссылки
repo:reflog_delete("HEAD", function(ok) end)
```

### Статус / индекс / рабочая директория

#### `repo:status(opts?)`

**Параметры opts:** `include_untracked` (bool), `recurse_untracked` (bool), `include_ignored` (bool), `pathspec` (string).

**Returns:** `Task<table[]>` (элементы: `path`, `flags`).

```lua
-- Получаем статус файлов (git status)
repo:status(function(list, err)
    if err then return end
    for _, it in ipairs(list) do
        print(it.path, table.concat(it.flags, ","))
    end
end)
```

```lua
-- Получаем статус файлов (git status)
repo:status({ include_ignored = true, pathspec = "lua/" }, function(list) PrintTable(list) end)
```

#### `repo:status_file(path)`

Статус одного файла.

**Returns:** `Task<string[]>` (флаги).

```lua
-- Получаем статус одного файла
repo:status_file("addons/myaddon/lua/autorun/init.lua", function(flags)
    PrintTable(flags)
end)
```

```lua
-- Получаем статус одного файла
repo:status_file("garrysmod.cfg", function(flags) end)
```

#### `repo:is_path_ignored(path)`

**Returns:** `Task<bool>`.

```lua
-- Проверяем, игнорируется ли путь
repo:is_path_ignored("data/cache.bin", function(ignored)
    print("ignored:", ignored)
end)
```

```lua
-- Проверяем, игнорируется ли путь
repo:is_path_ignored("logs/server.log")
```

#### `repo:add_path(path)`

Добавляет файл в индекс (как `git add <path>`).

**Returns:** `Task<bool>`.

```lua
-- Добавляем файл в индекс (staging)
repo:add_path("lua/autorun/server/test.lua", function(ok, err) end)
```

```lua
-- Добавляем файл в индекс (staging)
repo:add_path("gamemodes/mymode/gamemode/init.lua")
```

#### `repo:add_all(pathspec?)`

Добавляет/обновляет файлы (`*`).

**Returns:** `Task<bool>`.

```lua
-- Добавляем все изменения в индекс
repo:add_all(function(ok, err)
    print("staged:", ok, err and err.message)
end)
```

```lua
-- Добавляем все изменения в индекс
repo:add_all("lua")
```

#### `repo:remove_path(path)`

Удаляет путь из индекса.

**Returns:** `Task<bool>`.

```lua
-- Убираем файл из индекса
repo:remove_path("old_file.txt", function(ok) end)
```

```lua
-- Убираем файл из индекса
repo:remove_path("addons/old/init.lua")
```

#### `repo:index_entries()`

Список записей индекса.

**Returns:** `Task<table[]>` (`path`, `oid`, `file_size`, `mode`).

```lua
-- Смотрим записи индекса
repo:index_entries(function(entries)
    print("index entries:", #entries)
end)
```

```lua
-- Смотрим записи индекса
repo:index_entries(function(entries)
    for _, e in ipairs(entries) do print(e.mode, e.path) end
end)
```

#### `repo:index_conflicts()`

Список конфликтов индекса.

**Returns:** `Task<table[]>` (`ancestor`, `our`, `their`).

```lua
-- Проверяем конфликты в индексе
repo:index_conflicts(function(conflicts)
    if #conflicts > 0 then PrintTable(conflicts) end
end)
```

```lua
-- Проверяем конфликты в индексе
repo:index_conflicts(function(c) print("conflicts:", #c) end)
```

#### `repo:index_write_tree()`

Пишет индекс в tree-объект.

**Returns:** `Task<string>` (tree OID).

```lua
-- Записываем индекс в tree-объект
repo:index_write_tree(function(oid) print("tree:", oid) end)
```

```lua
-- Записываем индекс в tree-объект
local t = repo:index_write_tree()
```

#### `repo:index_read_tree(rev)`

Читает tree в индекс.

**Returns:** `Task<bool>`.

```lua
-- Загружаем tree в индекс
repo:index_read_tree("HEAD^{tree}", function(ok) end)
```

```lua
-- Загружаем tree в индекс
repo:index_read_tree("main")
```

#### `repo:checkout(opts?)`

Checkout (по умолчанию HEAD / safe).

**Параметры opts:** `rev`, `force`, `path`, `set_head`, `all`.

**Returns:** `Task<bool>`.

```lua
-- Восстанавливаем файлы/переключаем состояние
repo:checkout({ rev = "origin/main", force = true }, function(ok, err) end)
```

```lua
-- Восстанавливаем файлы/переключаем состояние
repo:checkout({ path = "lua/autorun/server/config.lua", force = true })
```

#### `repo:checkout_index(opts?)`

Checkout из индекса.

**Параметры opts:** `force`, `path`.

**Returns:** `Task<bool>`.

```lua
-- Восстанавливаем файлы из индекса
repo:checkout_index({ force = true })
```

```lua
-- Восстанавливаем файлы из индекса
repo:checkout_index({ path = "README.txt" }, function(ok) end)
```

#### `repo:reset(rev, opts?)`

Reset на ревизию.

**Parameters:** `rev` (`string`), `opts.mode` (`"soft"|"mixed"|"hard"`, default mixed).

**Returns:** `Task<bool>`.

```lua
-- Делаем git reset на нужную ревизию
repo:reset("HEAD~1", { mode = "soft" }, function(ok) end)
```

```lua
-- Делаем git reset на нужную ревизию
repo:reset("origin/main", { mode = "hard" })
```

#### `repo:reset_default(rev_or_nil, path)`

Снимает файл со stage (как `git reset -- <path>`).

**Parameters:** `rev` (`string|nil`), `path` (`string`).

**Returns:** `Task<bool>`.

```lua
-- Убираем файл из staging (unstage)
repo:reset_default(nil, "lua/secret.lua", function(ok) end)
```

```lua
-- Убираем файл из staging (unstage)
repo:reset_default("HEAD", "config.txt")
```

### Коммиты / объекты

#### `repo:commit(message, opts?)`

Создаёт коммит из текущего индекса.

**Parameters:** `message` (`string`), opts: `name`, `email`, `update_ref`.

**Returns:** `Task<string>` (OID коммита).

```lua
-- Создаём коммит из индекса
repo:commit("Update server config", {
    name = "GMod Server",
    email = "server@local"
}, function(oid, err)
    if err then print(err.message) return end
    print("commit:", oid)
end)
```

```lua
-- Создаём коммит из индекса
repo:commit("Auto save", { name = "Auto", email = "auto@local" })
```

#### `repo:commit_lookup(rev)`

Информация о коммите.

**Returns:** `Task<table>` (`oid`, `summary`, `message`, `author`, `committer`, `time`, `parents`).

```lua
-- Получаем информацию о коммите
repo:commit_lookup("HEAD", function(c)
    print(c.summary, c.author.name)
end)
```

```lua
-- Получаем информацию о коммите
repo:commit_lookup("abc123", function(c) PrintTable(c.parents) end)
```

#### `repo:log(opts?)`

Список коммитов.

**Параметры opts:** `rev`, `limit`, `topo`, `time`, `reverse`.

**Returns:** `Task<table[]>`.

```lua
-- Получаем историю коммитов
repo:log({ limit = 10 }, function(commits)
    for _, c in ipairs(commits) do
        print(string.sub(c.oid, 1, 8), c.summary)
    end
end)
```

```lua
-- Получаем историю коммитов
repo:log({ rev = "origin/main", limit = 50, reverse = false }, function(commits) end)
```

#### `repo:object_lookup(rev)`

**Returns:** `Task<table>` (`oid`, `kind`).

```lua
-- Находим git-объект по revspec
repo:object_lookup("HEAD^{tree}", function(o) print(o.kind, o.oid) end)
```

```lua
-- Находим git-объект по revspec
repo:object_lookup("v1.0.0")
```

#### `repo:blob(rev_or_spec)`

Читает blob (содержимое файла по ревизии).

**Returns:** `Task<table>` (`oid`, `size`, `is_binary`, `content`).

```lua
-- Читаем содержимое файла из git
repo:blob("HEAD:README.md", function(b, err)
    if not err then print(b.content) end
end)
```

```lua
-- Читаем содержимое файла из git
repo:blob("main:lua/autorun/server/init.lua", function(b)
    if b and not b.is_binary then print(b.content) end
end)
```

#### `repo:blob_create(content)`

Создаёт blob в ODB.

**Parameters:** `content` (`string`).

**Returns:** `Task<string>` (OID).

```lua
-- Создаём blob-объект из данных
repo:blob_create("hello from gmod", function(oid) print(oid) end)
```

```lua
-- Создаём blob-объект из данных
repo:blob_create(util.TableToJSON({ ok = true }))
```

#### `repo:tree(rev_or_spec?)`

Листинг tree (по умолчанию `HEAD^{tree}`).

**Returns:** `Task<table[]>` (`name`, `oid`, `kind`, `filemode`).

```lua
-- Получаем список файлов/папок в tree
repo:tree("HEAD^{tree}", function(entries)
    for _, e in ipairs(entries) do print(e.kind, e.name) end
end)
```

```lua
-- Получаем список файлов/папок в tree
repo:tree("main:lua", function(entries) PrintTable(entries) end)
```

#### `repo:odb_read(oid)`

Читает сырой объект из ODB.

**Returns:** `Task<table>` (`oid`, `size`, `kind`, `data`).

```lua
-- Читаем сырой объект из ODB
repo:odb_read(someOid, function(obj)
    print(obj.kind, obj.size)
end)
```

```lua
-- Читаем сырой объект из ODB
repo:odb_read(oid, function(obj) file.Write("obj.bin", obj.data) end)
```

#### `repo:odb_write(kind, data)`

Пишет сырой объект в ODB (`blob|tree|commit|tag`).

**Returns:** `Task<string>` (OID).

```lua
-- Записываем сырой объект в ODB
repo:odb_write("blob", "test", function(oid) print(oid) end)
```

```lua
-- Записываем сырой объект в ODB
repo:odb_write("blob", file.Read("data/x.bin", "GAME") or "")
```

#### `repo:odb_exists(oid)`

**Returns:** `Task<bool>`.

```lua
-- Проверяем, есть ли объект в ODB
repo:odb_exists(oid, function(exists) print(exists) end)
```

```lua
-- Проверяем, есть ли объект в ODB
repo:odb_exists("deadbeef")
```

#### `repo:odb_hash(data, kind?)`

Хеширует объект без записи (sync).

**Parameters:** `data` (`string`), `kind` (`string`, default `"blob"`).

**Returns:** `string` OID или `nil, err`.

```lua
-- Считаем OID для данных без записи
local oid = repo:odb_hash("hello")
print(oid)
```

```lua
-- Считаем OID для данных без записи
local oid = repo:odb_hash("tree content", "tree")
```

#### `repo:odb_foreach(limit?)`

Перебирает OID объектов в ODB.

**Returns:** `Task<string[]>`.

```lua
-- Перебираем объекты в ODB
repo:odb_foreach(100, function(oids)
    print("objects:", #oids)
end)
```

```lua
-- Перебираем объекты в ODB
repo:odb_foreach()
```

#### `repo:pack(opts?)`

Собирает pack (низкоуровневый).

**Параметры opts:** `revs` (table-array revspecs) — если не задано, пакуются объекты от HEAD.

**Returns:** `Task<table>` (`written`, `added`, `hash`, `size`, `data`).

```lua
-- Собираем pack-файл
repo:pack({ revs = { "HEAD" } }, function(p)
    print("pack bytes:", p.size, "hash:", p.hash)
end)
```

```lua
-- Собираем pack-файл
repo:pack({}, function(p) file.Write("repo.pack", p.data) end)
```

### Ветки и теги

#### `repo:branches(opts?)`

**Параметры opts:** `type` = `"local" | "remote" | nil`.

**Returns:** `Task<table[]>` (`name`, `is_head`, `type`, `oid`).

```lua
-- Получаем список веток
repo:branches({ type = "local" }, function(list)
    for _, b in ipairs(list) do print(b.name, b.is_head and "(HEAD)" or "") end
end)
```

```lua
-- Получаем список веток
repo:branches()
```

#### `repo:create_branch(name, opts?)`

**Parameters:** `name` (`string`), opts: `target` (revspec, default HEAD), `force`.

**Returns:** `Task<string>` (refname).

```lua
-- Создаём ветку
repo:create_branch("feature/x", { target = "HEAD" }, function(ref, err) end)
```

```lua
-- Создаём ветку
repo:create_branch("hotfix", { target = "origin/main", force = true })
```

#### `repo:branch_delete(name, opts?)`

**Parameters:** `name`, opts: `type` (`"local"|"remote"`).

**Returns:** `Task<bool>`.

```lua
-- Удаляем ветку
repo:branch_delete("old-branch")
```

```lua
-- Удаляем ветку
repo:branch_delete("origin/old", { type = "remote" })
```

#### `repo:branch_move(old_name, new_name, force?)`

**Returns:** `Task<string>`.

```lua
-- Переименовываем ветку
repo:branch_move("master", "main", false)
```

```lua
-- Переименовываем ветку
repo:branch_move("dev", "develop", true)
```

#### `repo:branch_set_upstream(name, upstream_or_nil)`

**Parameters:** `name` (`string`), `upstream` (`string|nil`).

**Returns:** `Task<bool>`.

```lua
-- Настраиваем upstream для ветки
repo:branch_set_upstream("main", "origin/main")
```

```lua
-- Настраиваем upstream для ветки
repo:branch_set_upstream("main", nil) -- убрать upstream
```

#### `repo:branch_upstream(name)`

**Returns:** `Task<string|nil>`.

```lua
-- Смотрим upstream ветки
repo:branch_upstream("main", function(up) print(up) end)
```

```lua
-- Смотрим upstream ветки
repo:branch_upstream("develop")
```

#### `repo:tags()`

Список тегов.

**Returns:** `Task<table[]>` (`name`, `oid`).

```lua
-- Получаем список тегов
repo:tags(function(tags)
    for _, t in ipairs(tags) do print(t.name, t.oid) end
end)
```

```lua
-- Получаем список тегов
repo:tags(PrintTable)
```

#### `repo:tag_create_lightweight(name, target?, force?)`

**Returns:** `Task<string>` (OID).

```lua
-- Создаём lightweight-тег
repo:tag_create_lightweight("v1.0.0", "HEAD", false)
```

```lua
-- Создаём lightweight-тег
repo:tag_create_lightweight("deploy-latest", "origin/main", true)
```

#### `repo:tag_create_annotated(name, target, message, opts?)`

**Параметры opts:** `force`, `name`, `email` (подпись).

**Returns:** `Task<string>` (OID).

```lua
-- Создаём annotated-тег
repo:tag_create_annotated("v1.0.0", "HEAD", "Release 1.0.0", {
    name = "Server",
    email = "server@local",
    force = false
})
```

```lua
-- Создаём annotated-тег
repo:tag_create_annotated("nightly", "HEAD", "Nightly build", {})
```

#### `repo:tag_delete(name)`

**Returns:** `Task<bool>`.

```lua
-- Удаляем тег
repo:tag_delete("old-tag")
```

```lua
-- Удаляем тег
repo:tag_delete("v0.1.0", function(ok) end)
```

#### `repo:tag_lookup(name_or_rev)`

**Returns:** `Task<table>` (`oid`, `name`, `message`, `target_oid`, `tagger`, `commit_oid`).

```lua
-- Получаем подробную информацию о теге
repo:tag_lookup("v1.0.0", function(t)
    PrintTable(t)
end)
```

```lua
-- Получаем подробную информацию о теге
repo:tag_lookup("refs/tags/v1.0.0")
```

### Remotes / сеть

Для сетевых методов можно передать `opts.cred` (см. раздел [Модель работы](#модель-работы)).

#### `repo:remotes()`

**Returns:** `Task<table[]>` (`name`, `url`, `pushurl`).

```lua
-- Получаем список remote-ов
repo:remotes(function(list)
    for _, r in ipairs(list) do print(r.name, r.url) end
end)
```

```lua
-- Получаем список remote-ов
repo:remotes(PrintTable)
```

#### `repo:remote_add(name, url)`

**Returns:** `Task<bool>`.

```lua
-- Добавляем remote
repo:remote_add("origin", "https://github.com/org/repo.git")
```

```lua
-- Добавляем remote
repo:remote_add("backup", "git@github.com:org/backup.git")
```

#### `repo:remote_delete(name)`

**Returns:** `Task<bool>`.

```lua
-- Удаляем remote
repo:remote_delete("backup")
```

```lua
-- Удаляем remote
repo:remote_delete("origin", function(ok, err) end)
```

#### `repo:remote_set_url(name, url)`

**Returns:** `Task<bool>`.

```lua
-- Меняем URL remote
repo:remote_set_url("origin", "https://github.com/org/new.git")
```

```lua
-- Меняем URL remote
repo:remote_set_url("origin", "git@github.com:org/new.git")
```

#### `repo:remote_set_pushurl(name, url)`

**Returns:** `Task<bool>`.

```lua
-- Меняем push URL remote
repo:remote_set_pushurl("origin", "git@github.com:org/repo.git")
```

```lua
-- Меняем push URL remote
repo:remote_set_pushurl("origin", "https://github.com/org/repo.git")
```

#### `repo:remote_rename(old, new)`

**Returns:** `Task<string[]>` (проблемные refspecs, если есть).

```lua
-- Переименовываем remote
repo:remote_rename("origin", "upstream")
```

```lua
-- Переименовываем remote
repo:remote_rename("old", "new", function(problems) PrintTable(problems) end)
```

#### `repo:remote_refspecs(name)`

**Returns:** `Task<table[]>` (`str`, `is_force`, `direction`, `src`, `dst`).

```lua
-- Смотрим refspec-ы remote
repo:remote_refspecs("origin", function(specs)
    PrintTable(specs)
end)
```

```lua
-- Смотрим refspec-ы remote
repo:remote_refspecs("origin")
```

#### `repo:remote_prune(name)`

**Returns:** `Task<bool>`.

```lua
-- Чистим устаревшие remote-tracking ссылки
repo:remote_prune("origin")
```

```lua
-- Чистим устаревшие remote-tracking ссылки
repo:remote_prune("origin", function(ok, err) end)
```

#### `repo:ls_remote(name, opts?)`

Получает список refs удалённого репозитория.

**Returns:** `Task<table[]>` (`name`, `oid`, `loid`, `is_local`).

```lua
-- Смотрим refs на удалённом сервере
repo:ls_remote("origin", { cred = { token = "ghp_xxx" } }, function(heads)
    for _, h in ipairs(heads) do print(h.name, h.oid) end
end)
```

```lua
-- Смотрим refs на удалённом сервере
repo:ls_remote("origin")
```

#### `repo:fetch(remote?, opts?)`

**Parameters:** `remote` (`string`, default `"origin"`), `opts.cred`.

**Returns:** `Task<bool>`.

```lua
-- Забираем изменения с remote
repo:fetch("origin", { cred = { token = token } }, function(ok, err)
    if err then print(err.message) end
end)
```

```lua
-- Забираем изменения с remote
repo:fetch() -- origin
```

#### `repo:push(remote?, opts?)`

**Parameters:** `remote` (default `"origin"`), opts: `refspec`/`refspecs`, `cred`.

**Returns:** `Task<bool>`.

```lua
-- Отправляем изменения на remote
repo:push("origin", {
    refspecs = { "refs/heads/main:refs/heads/main" },
    cred = { username = "token", token = "ghp_xxx" }
}, function(ok, err)
    print(ok, err and err.message)
end)
```

```lua
-- Отправляем изменения на remote
repo:push("origin", { refspec = "refs/heads/main" })
```

#### `repo:pull(remote?, opts?)`

Fetch + fast-forward/merge.

**Returns:** `Task<string>` — `"up_to_date"`, `"fast_forward"`, `"merged"`, `"conflicts"`.

```lua
-- Забираем и объединяем изменения
repo:pull("origin", { cred = { token = token } }, function(result, err)
    if err then print(err.message) return end
    print("pull:", result)
end)
```

```lua
-- Забираем и объединяем изменения
repo:pull() -- origin, без auth
```

### Diff / merge / rebase / apply

#### `repo:diff_workdir()`

Diff index -> workdir.

**Returns:** `Task<table>` (`files_changed`, `insertions`, `deletions`, `files[]`).

```lua
-- Смотрим локальные изменения
repo:diff_workdir(function(d)
    print("changed:", d.files_changed, "+", d.insertions, "-", d.deletions)
end)
```

```lua
-- Смотрим локальные изменения
repo:diff_workdir(function(d)
    for _, f in ipairs(d.files) do print(f.status, f.path) end
end)
```

#### `repo:diff_index()`

Diff HEAD -> workdir (включая index).

**Returns:** `Task<table>`.

```lua
-- Сравниваем HEAD и рабочую директорию
repo:diff_index(function(d) PrintTable(d) end)
```

```lua
-- Сравниваем HEAD и рабочую директорию
repo:diff_index()
```

#### `repo:diff_tree(a, b)`

Diff между двумя tree/revspec.

**Returns:** `Task<table>`.

```lua
-- Сравниваем две ревизии
repo:diff_tree("HEAD~1", "HEAD", function(d)
    print(d.files_changed)
end)
```

```lua
-- Сравниваем две ревизии
repo:diff_tree("v1.0.0", "v1.1.0", function(d) PrintTable(d.files) end)
```

#### `repo:diff_patch(from, to)`

Unified patch (текст).

**Returns:** `Task<string>`.

```lua
-- Получаем patch в текстовом виде
repo:diff_patch("HEAD~1", "HEAD", function(patch)
    print(patch)
end)
```

```lua
-- Получаем patch в текстовом виде
repo:diff_patch("main", "feature/x", function(patch)
    file.Write("diff.patch", patch)
end)
```

#### `repo:merge_base(a, b)`

**Returns:** `Task<string>` (OID).

```lua
-- Ищем общего предка двух веток/коммитов
repo:merge_base("main", "feature/x", function(oid) print(oid) end)
```

```lua
-- Ищем общего предка двух веток/коммитов
repo:merge_base("HEAD", "origin/main")
```

#### `repo:merge_analysis(their_rev)`

**Returns:** `Task<table>` (`analysis[]`, `preference_fastforward_only`, `preference_no_fast_forward`).

```lua
-- Проверяем, какой merge возможен
repo:merge_analysis("origin/main", function(r)
    PrintTable(r.analysis)
end)
```

```lua
-- Проверяем, какой merge возможен
repo:merge_analysis("feature/x")
```

#### `repo:merge(their_rev)`

Выполняет merge в рабочее дерево/индекс (без auto-commit).

**Returns:** `Task<bool>` (`true` если нет конфликтов).

```lua
-- Выполняем merge
repo:merge("origin/main", function(ok, err)
    if err then print(err.message) return end
    print("no conflicts:", ok)
end)
```

```lua
-- Выполняем merge
repo:merge("feature/x")
```

#### `repo:merge_commits(our_rev, their_rev)`

Merge двух коммитов в индекс (без изменения workdir).

**Returns:** `Task<table>` (`conflicts`, `tree_oid` при успехе).

```lua
-- Мержим два коммита в памяти
repo:merge_commits("main", "feature/x", function(r)
    PrintTable(r)
end)
```

```lua
-- Мержим два коммита в памяти
repo:merge_commits("HEAD", "origin/main")
```

#### `repo:cherry_pick(rev)`

Применяет cherry-pick в workdir/index.

**Returns:** `Task<bool>`.

```lua
-- Применяем выбранный коммит
repo:cherry_pick("abc123", function(ok, err) end)
```

```lua
-- Применяем выбранный коммит
repo:cherry_pick("origin/main")
```

#### `repo:cherrypick_commit(cherrypick_rev, our_rev, mainline?)`

Cherry-pick в памяти (возвращает индекс/конфликты).

**Returns:** `Task<table>` (`conflicts`, `tree_oid`).

```lua
-- Cherry-pick в памяти (без изменения workdir)
repo:cherrypick_commit("abc123", "HEAD", 1, function(r) PrintTable(r) end)
```

```lua
-- Cherry-pick в памяти (без изменения workdir)
repo:cherrypick_commit("feature", "main")
```

#### `repo:revert(rev)`

Revert коммита в workdir/index.

**Returns:** `Task<bool>`.

```lua
-- Откатываем коммит обратными изменениями
repo:revert("HEAD", function(ok) end)
```

```lua
-- Откатываем коммит обратными изменениями
repo:revert("abc123")
```

#### `repo:revert_commit(revert_rev, our_rev, mainline?)`

Revert в памяти.

**Returns:** `Task<table>` (`conflicts`, `tree_oid`).

```lua
-- Revert в памяти (без изменения workdir)
repo:revert_commit("HEAD", "HEAD", 1, function(r) PrintTable(r) end)
```

```lua
-- Revert в памяти (без изменения workdir)
repo:revert_commit("badcommit", "main")
```

#### `repo:rebase(branch?, upstream?, onto?, opts?)`

Выполняет rebase (полный цикл) в async-задаче.

**Parameters:** revspec-строки (`nil` допустим), opts: `name`, `email`.

**Returns:** `Task<table>` (`finished`, `applied[]`) или таблица с ошибкой/конфликтом.

```lua
-- Выполняем rebase
repo:rebase(nil, "origin/main", nil, {}, function(r, err)
    if err then print(err.message) return end
    PrintTable(r)
end)
```

```lua
-- Выполняем rebase
repo:rebase("feature/x", "main", "main")
```

#### `repo:apply_to_tree(tree_rev, diff_from, diff_to)`

Применяет diff к tree и возвращает новый tree OID.

**Returns:** `Task<string>`.

```lua
-- Применяем diff к tree в памяти
repo:apply_to_tree("HEAD^{tree}", "HEAD~1", "HEAD", function(treeOid)
    print(treeOid)
end)
```

```lua
-- Применяем diff к tree в памяти
repo:apply_to_tree("main^{tree}", "v1", "v2")
```

#### `repo:apply(diff_from, diff_to, location?)`

Применяет diff к рабочей директории/индексу.

**Parameters:** `location` = `"workdir"|"index"|"both"`.

**Returns:** `Task<bool>`.

```lua
-- Применяем diff к workdir/index
repo:apply("HEAD~1", "HEAD", "workdir", function(ok, err) end)
```

```lua
-- Применяем diff к workdir/index
repo:apply("main", "feature/x", "both")
```

#### `repo:ahead_behind(local_rev, upstream_rev)`

**Returns:** `Task<table>` (`ahead`, `behind`).

```lua
-- Считаем, насколько ветки разошлись
repo:ahead_behind("HEAD", "origin/main", function(r)
    print("ahead", r.ahead, "behind", r.behind)
end)
```

```lua
-- Считаем, насколько ветки разошлись
repo:ahead_behind("main", "upstream/main")
```

#### `repo:graph_descendant_of(a, b)`

**Returns:** `Task<bool>`.

```lua
-- Проверяем, является ли коммит потомком
repo:graph_descendant_of("HEAD", "v1.0.0", function(yes)
    print(yes)
end)
```

```lua
-- Проверяем, является ли коммит потомком
repo:graph_descendant_of("feature", "main")
```

### Stash

#### `repo:stash_save(message?)`

**Returns:** `Task<string>` (OID).

```lua
-- Сохраняем локальные изменения в stash
repo:stash_save("WIP before deploy", function(oid) print(oid) end)
```

```lua
-- Сохраняем локальные изменения в stash
repo:stash_save()
```

#### `repo:stash_list()`

**Returns:** `Task<table[]>` (`index`, `message`, `oid`).

```lua
-- Смотрим список stash-записей
repo:stash_list(function(items)
    for _, s in ipairs(items) do print(s.index, s.message) end
end)
```

```lua
-- Смотрим список stash-записей
repo:stash_list(PrintTable)
```

#### `repo:stash_apply(index?)`

**Returns:** `Task<bool>`.

```lua
-- Применяем stash без удаления
repo:stash_apply(0)
```

```lua
-- Применяем stash без удаления
repo:stash_apply(2, function(ok, err) end)
```

#### `repo:stash_pop(index?)`

**Returns:** `Task<bool>`.

```lua
-- Применяем stash и удаляем его
repo:stash_pop(0)
```

```lua
-- Применяем stash и удаляем его
repo:stash_pop()
```

#### `repo:stash_drop(index?)`

**Returns:** `Task<bool>`.

```lua
-- Удаляем stash-запись
repo:stash_drop(0)
```

```lua
-- Удаляем stash-запись
repo:stash_drop(1)
```

### Inspect / notes / submodules / worktrees

#### `repo:blame(path)`

**Returns:** `Task<table[]>` (`final_commit_id`, `final_start_line`, `lines_in_hunk`, `orig_path`, `final_signature`).

```lua
-- Смотрим, кто менял строки файла
repo:blame("lua/autorun/server/init.lua", function(hunks)
    for _, h in ipairs(hunks) do
        print(h.final_commit_id, h.final_start_line, h.lines_in_hunk)
    end
end)
```

```lua
-- Смотрим, кто менял строки файла
repo:blame("README.md")
```

#### `repo:describe(opts?)`

**Параметры opts:** `all`, `tags`.

**Returns:** `Task<string>`.

```lua
-- Получаем имя ревизии по ближайшему тегу
repo:describe({ tags = true }, function(s) print(s) end)
```

```lua
-- Получаем имя ревизии по ближайшему тегу
repo:describe({ all = true })
```

#### `repo:notes(notes_ref?)`

**Returns:** `Task<table[]>` (`note_oid`, `annotated_oid`).

```lua
-- Смотрим git notes
repo:notes(nil, function(list) PrintTable(list) end)
```

```lua
-- Смотрим git notes
repo:notes("refs/notes/commits")
```

#### `repo:note_read(rev, notes_ref?)`

**Returns:** `Task<table>` (`id`, `message`).

```lua
-- Читаем note
repo:note_read("HEAD", nil, function(note)
    print(note.message)
end)
```

```lua
-- Читаем note
repo:note_read("HEAD", "refs/notes/commits")
```

#### `repo:note_create(rev, message, opts?)`

**Параметры opts:** `notes_ref`, `force`, `name`, `email`.

**Returns:** `Task<string>` (note OID).

```lua
-- Создаём note
repo:note_create("HEAD", "deployed by gmod", { force = true })
```

```lua
-- Создаём note
repo:note_create("HEAD", "ok", { notes_ref = "refs/notes/build" })
```

#### `repo:note_delete(rev, opts?)`

**Returns:** `Task<bool>`.

```lua
-- Удаляем note
repo:note_delete("HEAD", { notes_ref = "refs/notes/build" })
```

```lua
-- Удаляем note
repo:note_delete("HEAD")
```

#### `repo:submodules()`

**Returns:** `Task<table[]>` (`name`, `path`, `url`, `head_id`).

```lua
-- Смотрим submodule-ы
repo:submodules(function(list) PrintTable(list) end)
```

```lua
-- Смотрим submodule-ы
repo:submodules()
```

#### `repo:submodule_init(name, overwrite?)`

**Returns:** `Task<bool>`.

```lua
-- Инициализируем submodule
repo:submodule_init("libs/mylib", false)
```

```lua
-- Инициализируем submodule
repo:submodule_init("libs/mylib", true)
```

#### `repo:submodule_sync(name)`

**Returns:** `Task<bool>`.

```lua
-- Синхронизируем URL submodule
repo:submodule_sync("libs/mylib")
```

```lua
-- Синхронизируем URL submodule
repo:submodule_sync("libs/mylib", function(ok) end)
```

#### `repo:submodule_update(name, opts?)`

**Параметры opts:** `init` (bool), `cred`.

**Returns:** `Task<bool>`.

```lua
-- Обновляем submodule
repo:submodule_update("libs/mylib", { init = true }, function(ok, err) end)
```

```lua
-- Обновляем submodule
repo:submodule_update("libs/mylib", {
    init = true,
    cred = { token = "ghp_xxx" }
})
```

#### `repo:submodule_add(url, path, use_gitlink?)`

**Returns:** `Task<table>` (`name`, `path`).

```lua
-- Добавляем submodule
repo:submodule_add("https://github.com/org/lib.git", "libs/lib", true)
```

```lua
-- Добавляем submodule
repo:submodule_add("git@github.com:org/lib.git", "external/lib")
```

#### `repo:worktrees()`

**Returns:** `Task<string[]>`.

```lua
-- Смотрим worktree-ы
repo:worktrees(function(list) PrintTable(list) end)
```

```lua
-- Смотрим worktree-ы
repo:worktrees()
```

#### `repo:worktree_add(name, path)`

**Returns:** `Task<string>` (path).

```lua
-- Создаём worktree
repo:worktree_add("hotfix", "/srv/gmod_hotfix")
```

```lua
-- Создаём worktree
repo:worktree_add("test", "garrysmod/data/wt_test")
```

#### `repo:worktree_prune(name)`

**Returns:** `Task<bool>`.

```lua
-- Чистим worktree
repo:worktree_prune("hotfix")
```

```lua
-- Чистим worktree
repo:worktree_prune("test")
```

#### `repo:worktree_lock(name, reason?)`

**Returns:** `Task<bool>`.

```lua
-- Блокируем worktree
repo:worktree_lock("hotfix", "deploy")
```

```lua
-- Блокируем worktree
repo:worktree_lock("hotfix")
```

#### `repo:worktree_unlock(name)`

**Returns:** `Task<bool>`.

```lua
-- Разблокируем worktree
repo:worktree_unlock("hotfix")
```

```lua
-- Разблокируем worktree
repo:worktree_unlock("test")
```

## GMod server examples

### Авто-обновление конфигов при старте сервера

```lua
-- lua/autorun/server/git_sync.lua
require("libgit2")

local REPO_URL = "https://github.com/myorg/gmod-config.git"
local REPO_PATH = "garrysmod/data/server_config"
local TOKEN = file.Read("git_token.txt", "DATA") -- храните токен в data/

local function sync()
    local function after_open(repo)
        repo:pull("origin", {
            cred = { username = "token", token = TOKEN }
        }, function(result, err)
            if err then
                ErrorNoHalt("[git_sync] pull: " .. err.message .. "\n")
                return
            end

            MsgN("[git_sync] pull result: " .. tostring(result))
            repo:log({ limit = 1 }, function(commits)
                if commits and commits[1] then
                    MsgN("[git_sync] head: " .. commits[1].summary)
                end
            end)
        end)
    end

    if libgit2.is_repo(REPO_PATH) then
        libgit2.open(REPO_PATH, function(repo, err)
            if err then ErrorNoHalt(err.message .. "\n") return end
            after_open(repo)
        end)
    else
        libgit2.clone(REPO_URL, REPO_PATH, {
            branch = "main",
            cred = { username = "token", token = TOKEN }
        }, function(repo, err)
            if err then ErrorNoHalt(err.message .. "\n") return end
            MsgN("[git_sync] cloned")
            after_open(repo)
        end)
    end
end

hook.Add("Initialize", "GitConfigSync", sync)
```

### Команда в консоли для статуса репозитория

```lua
-- lua/autorun/server/git_status_cmd.lua
require("libgit2")

concommand.Add("git_status", function(ply)
    if IsValid(ply) and not ply:IsSuperAdmin() then return end

    libgit2.open("garrysmod/addons/myaddon", function(repo, err)
        if err then print(err.message) return end

        repo:status(function(list, e2)
            if e2 then print(e2.message) return end
            if #list == 0 then print("clean") return end
            for _, it in ipairs(list) do
                print(table.concat(it.flags, ","), it.path)
            end
        end)
    end)
end)
```

### Коммит и push по SSH

```lua
-- Открываем существующий репозиторий
require("libgit2")

local function push_changes()
    libgit2.open("garrysmod/data/server_config", function(repo, err)
        if err then return end

        repo:add_all(function(_, e1)
            if e1 then print(e1.message) return end

            repo:commit("Auto update from " .. game.GetMap(), {
                name = "GMod Server",
                email = "gmod@" .. game.GetIPAddress()
            }, function(_, e2)
                if e2 then print(e2.message) return end

                repo:push("origin", {
                    refspec = "refs/heads/main:refs/heads/main",
                    cred = {
                        username = "git",
                        private_key_path = "/home/gmod/.ssh/id_ed25519"
                    }
                }, function(ok, e3)
                    if e3 then print(e3.message) return end
                    print("push ok:", ok)
                end)
            end)
        end)
    end)
end

concommand.Add("git_push_config", function(ply)
    if IsValid(ply) and not ply:IsSuperAdmin() then return end
    push_changes()
end)
```

## Limitations and safety

- **Привилегии:** модуль имеет доступ к файловой системе процесса сервера и может работать с любым путём (ограничение путей намеренно не включено). Используйте только доверенный серверный код.
- **Секреты:** не логируйте `token/password/private_key/passphrase`. Храните токены в защищённых файлах (`data/` или вне `garrysmod`) с корректными правами.
- **Блокировки:** операции выполняются в worker-потоке, но тяжёлые репозитории/сеть всё равно нагружают CPU/диск/сеть сервера.
- **Состояние репозитория:** merge/rebase/cherry-pick/revert могут оставить репозиторий в состоянии конфликтов; проверяйте `repo:state()` и `repo:index_conflicts()`.
- **Платформы:** целевые платформы — win/linux x86/x64. Сборка проверялась на уровне `cargo check`; для релиза собирайте под каждый target на соответствующем toolchain/CI.
- **Непокрытые низкоуровневые libgit2 C-хуки:** custom ODB/refdb/transport backends, refdb transactions, пошаговые stateful revwalk/rebase handle-объекты, packbuilder stepwise handle, построчные patch-callbacks в Lua. Это не обычные git-операции и требует отдельного Lua-контракта.

## License

MIT (см. `LICENSE`).
