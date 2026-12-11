# Qwen Code OAuth для CLIProxyAPI

[English](README.md)

Нативный плагин подключает аккаунт **Qwen Plus или Pro** с `chat.qwen.ai` к CLIProxyAPI. Вход подтверждается в браузере. Плагин запрашивает доступные аккаунту модели, а ядро отправляет запросы через свой OpenAI-совместимый обработчик. Проверен с CLIProxyAPI **8.1.18**. [Авторизация Qwen Code](https://github.com/QwenLM/qwen-code/blob/main/docs/users/configuration/auth.md)

Архивы релиза доступны для macOS (`darwin`), Linux (`linux`) и Windows (`windows`) на `amd64` и `arm64`. Выберите ОС и архитектуру исполняемого файла CLIProxyAPI. В архиве для macOS лежит `qwen-code-oauth.dylib`, для Linux — `qwen-code-oauth.so`, для Windows — `qwen-code-oauth.dll`.

## Установка в EasyCLIProxyAPI на Windows x64

1. Скачайте Windows x64 ZIP и `checksums.txt` со страницы релиза или воспользуйтесь командой GitHub CLI ниже. [Последний релиз](https://github.com/xsharov/cpa-plugin-qwen-code-oauth/releases/latest)

   ```powershell
   gh release download v0.1.1 --repo xsharov/cpa-plugin-qwen-code-oauth --pattern 'qwen-code-oauth_0.1.1_windows_amd64.zip' --pattern 'checksums.txt'
   ```

2. Сверьте SHA-256 архива с `checksums.txt`. Распакуйте ZIP и выберите **Плагины → Установить локальный плагин**. Укажите файл `qwen-code-oauth.dll`. Включите поддержку плагинов и сам **Qwen Code**. Если интерфейс запросит перезапуск ядра, выполните его.
3. В разделе **OAuth** откройте карточку **Qwen Code**, нажмите **Войти** и подтвердите доступ в браузере. Вернитесь в приложение. Ядро опросит статус входа и сохранит учётную запись.
4. Выберите модель, которую вернул аккаунт. Для проверки отправьте обычный или потоковый запрос на существующий адрес CPA, используя клиентский API-ключ CPA.

Если кнопки **Установить локальный плагин** нет, распакуйте DLL в `cpa-core/plugins/windows/amd64/` относительно папки с `EasyCLIProxyAPI.exe`. При необходимости создайте папки. Если в конфигурации задан свой `plugins.dir`, используйте его подпапку `windows/amd64/`. После копирования DLL запустите или перезапустите ядро.

В экспериментальной сборке EasyCLIProxyAPI отключите встроенный `ecpa-qwen-oauth` перед включением этого плагина. Оба регистрируют провайдера `qwen-code`. В этой сборке начинайте вход кнопкой **Вход в аккаунт** в строке установленного плагина на странице **Плагины**. Отдельная встроенная карточка Qwen Code может повторно включить экспериментальный плагин.

## Установка в самостоятельное ядро

Поместите библиотеку в каталог `plugins/<GOOS>/<GOARCH>/` используемого ядра, например в `plugins/windows/amd64/`. Добавьте настройки в существующий блок `plugins` файла конфигурации.

```yaml
plugins:
  enabled: true
  configs:
    qwen-code-oauth:
      enabled: true
```

Идентификатор плагина для установки — `qwen-code-oauth`. Идентификатор для OAuth API — `qwen-code`. В API управления v8 вход начинается через `GET /v8/management/oauth/auth-url?provider=qwen-code`. Откройте возвращённый `url` и опрашивайте `GET /v8/management/oauth/status?state=…` с ключом управления CPA. После статуса `ok` доступные модели появятся в `GET /v1/models`.

Чтобы использовать этот репозиторий как источник магазина CPA, добавьте ссылку на его открытый реестр в `plugins.store-sources`. [Реестр плагина](https://raw.githubusercontent.com/xsharov/cpa-plugin-qwen-code-oauth/main/registry.json) [Формат плагинов и релизов CPA](https://help.router-for.me/ru/plugin/development.html)

## Учётные данные

OAuth использует device flow Qwen Code. Плагин проверяет тип подписки перед сохранением аккаунта, обновляет токены и получает каталог у шлюза подписки. Адреса сервисов Qwen заданы в коде. OAuth-запросы используют HTTPS, а запросы на перенаправление отклоняются. Пара токенов хранится в стандартных файлах учётных данных CPA. Защитите каталог учётных данных и его резервные копии как секреты.

## Сборка и тесты

Требуются Rust с компилятором и линковщиком целевой платформы и Python 3.11+ для упаковки и интеграционного теста. Для Windows используйте Rust MSVC и Visual Studio C++ Build Tools.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python scripts/package.py
python tests/kernel_contract.py --core /path/to/cli-proxy-api --release-zip dist/qwen-code-oauth_0.1.1_windows_amd64.zip
```

Скрипт упаковки формирует архив под текущую платформу и `checksums.txt` в `dist/`. Для другой платформы можно использовать соответствующий Rust toolchain и `--target`. Имя архива в команде теста замените на имя своей сборки.

Интеграционный тест загружает релизную библиотеку в изолированное штатное ядро. Затем отдельная тестовая сборка проходит вход, отказ в доступе, отмену, получение каталога, чат, SSE, ротацию токенов и перезапуск на локальном имитаторе Qwen. Проверка реальной подписки выполняется через браузер владельца аккаунта.

Для подготовки релиза запустите **Build release archives** на коммите релиза. На каждой платформе выполняются модульные тесты и проверка со штатным ядром. Итоговый артефакт `release-assets` содержит шесть ZIP и общий `checksums.txt` для публикации в GitHub Releases.
