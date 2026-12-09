# 网页应用 (清单, 浏览器接口)

网页存储见 `docs/agents/web/storage.md`, 应用后端和请求路由见 `docs/agents/web/backend.md`.

工程、构建和 `acdev dev` 是 acdev 仓库的事 (`acdev new / check / build / install / dev`，包括 TS 编译、模板和打包)。
本仓库维护 SDK `@acde/api`。运行时读取构建包的 `package.json`、页面资源和独立的 ACDE 后端资源。

**校验只有一份**: acde-api `src/validate.ts` 的 `Manifest`: `Manifest.app` 是 Broker 用的, `Manifest.check` 另加工具才查的 (资源目录、entry 和图片
落不落在 assets 下、id 重复、不认识的 capability 和 icon).

- **入口**: `entry` 是 HTML (当文档加载, 应用目录 (entry 所在的资源目录, 不是 entry 自己的子目录) 同时挂在 `/`; 地址是 entry 在应用目录里的位置, `index.html` 写成它的目录: 在应用目录根上是 `http://acde.local/`, 在子目录里如 `http://acde.local/editor/`, 别的文件名照写; `PageSource.rooted` / `pageUrl`, #36; 资源路径里不提供点开头的段, 应用目录下自带前缀的点目录 (如 acdev 给 Electron Forge 产物的 `/app/<id>/.webpack/`) 跟着挂到 `/.webpack/`, 不占根目录本来能提供的路径), 或以 `/` 结尾 (后端渲染: 装好后端传输后
  `fetch(init.url)` 取 HTML; `page.ts` `PageSource.served`). `backend: {entry, port?}` (默认 3000).
  HTML 入口的窗口按地址找文档 (`PageSource.located`, 和静态服务器一样): 地址是包里的 HTML 文件就是它; 以 `/` 结尾的目录地址是那个目录的
  `index.html` (没有再找 `index.htm`, 地址不变, 相对地址按目录解析); 不带 `/` 的目录地址 (`/docs`, 目录里有首页) 在预加载和页面脚本之前
  `history.replaceState` 到 `/docs/` 再载首页 (静态服务器回 301 到带斜杠的地址), 查询串和片段留着. 这一步先于下面问后端: 包里有的页面不再交给后端
  (jellyfin-web 整页重载时的 `/web/` 以前被当成非资源地址, 后端回了它自带的页面). 都不是时用清单的 `fallback` (包里的一个 HTML 文件, 写法同 `entry`;
  单页应用的路由写入口, 静态站点写 `404.html`), 没写就是入口 (`PageSource.htmlFor` / `fallback`). 文档是 fallback 时页面地址不变, 自己的地址读成 fallback 文件
  (`worker.ts` 的 `readAsset` 回退). `fallback` 只给 HTML 入口, 后端渲染的应用写了清单就不收. 没写 `fallback` 时仍回入口 (旧包和 acdev 生成的
  应用都靠它刷新单页应用的路由); 要不要改成不写就没有回退 (像静态服务器回 404) 还没定.
  HTML 入口的窗口导航到同源、不是资源文件也不是包里目录的地址 (根 `/` 除外) 时, 有后端就先问后端 (`PageSource.fromBackend` / `backendPage`): 回 2xx 且是 HTML
  (`text/html`、`application/xhtml+xml`) 就用它当文档, 否则 (404、别的类型、连不上) 照旧用 fallback (单页应用的路由刷新). 文档是后端给的时, 页面自己的地址不再当入口读 (`readAsset` 的那条回退只在文档是入口时有, 否则 `fetch(location.href)` 会拿到入口). Electron 应用自己的 scheme
  (`vscode-file:` 的 workbench.html) 就靠这个由主进程供页面; 以前一律回入口 (启动页).
  后端对这个请求 (这里的, 和后端渲染的入口取 HTML 的那个) 回重定向时 (取的是 `fetch`, 照常跟), 文档的地址是落到的那个 (浏览器里文档的地址就是响应的地址):
  落在应用的源上就在预加载和页面脚本之前 `history.replaceState` 到它 (`location`、基准地址、重载都按它); 落到别的源时不载这个文档
  (`served` 换成说明原因的错误页, `backendPage` 回 null 照常用 fallback), 别的源的 HTML 不会顶着应用的地址、拿到应用的存储和资源. 这两个请求带 `acde-document: 1` (`PageSource.DOCUMENT_HEADER`), 后端据此知道运行时会照落到的地址建文档, 不带的 (更早的运行时)
  不该被重定向. Electron 应用的窗口靠这个直接开在主进程给的第一个地址上: 入口是后端渲染的 `/`, hub 等到 `BrowserWindow` 有了地址再重定向过去, 不再先载启动页再跳.
- **脚本**: classic `<script>` (含 `src`, 先读本地资源, 没有再经后端取; 非 async 的按文档顺序在 DOMContentLoaded 前执行)、`type="module"`、
  `type="importmap"` (`modules.rs` 解析说明符时用: `imports` / `scopes`, 精确或 `/` 结尾前缀匹配, 多个合并先到先得).
  模块图也是先读本地资源; 页面同源的模块没有本地文件时 (`WebLoader.load` 报不是本地文件), `modules/v8.rs` `served_source` 问这个 realm 的模块源函数
  (`setModuleBytes`, 即 `core/net` 的 `moduleBytes`, 原来只答 blob: / data:): 它经后端阻塞地 GET (`exchangeSync`, 页面只能这样问自己应用的后端),
  非 2xx 或不是 JavaScript 的 MIME 类型抛 TypeError, 别的主机答 null (照旧报运行时自己的错). Electron 应用自己的 scheme 下的模块 (VS Code 的 workbench.js 及其依赖) 靠这个.
  源码一路是字节, 不在 JS 里解码: `requestSync` 把回应的各块在 Rust 里接成一块 (`one_body`), `exchangeSync` 只有一块时原样交回, `moduleBytes` 交回这个
  `Uint8Array`, `modules/v8.rs` 就地读它 (去掉 UTF-8 BOM), 经 `String::new_from_utf8` (ASCII 只拷一次, 别的用 simdutf 转) 建成 V8 字符串; dev 模式的尾巴
  (`inspector::module_text`) 也拼在字节上, 行数只给运行时自己的包数. `moduleSource` 是解码成文字的版本, 给只收文字的引擎 (`setModuleSource`).
  **应用自己的 scheme** (`acde:window` `serveScheme(name, {standard})`; 登记在运行时的表里, Rust `src/host/schemes.rs`, 按线程, 页面和它的隔离世界共用,
  JS 经 `host.addAppScheme` / `appSchemes` 读写, acde-dom `core/schemes.ts`; V8 在 `host/v8.rs` 装这组原生方法, j8 在 `j8web/natives.rs` `install_tables`; j8 的模块只读本地文件,
  所以 j8 上 scheme 地址的模块脚本载不了, 同它经后端供的模块): 窗口的这个 scheme 的地址都是应用的, 所有载入 (文档、模块、`fetch`、XHR、
  样式表、图片、字体、Worker) 都经后端 (`core/backend.ts` `backendTarget`: 只给应用自己的文档, 即源是 `http://acde.local` 或已登记的 scheme 的; 目标
  的 `path` 是整个地址). 原生层 (`src/host/backend.rs` `scheme_request` → `schemes::backend_request`) 把它拆成路径 + `Host: <地址的主机>`, 加上
  `acde-scheme: <名字>`; 页面自己写的 `acde-scheme` 一律去掉 (同 `acde-window`), 没登记的 scheme 的地址拒绝, 所以后端可以信这个头. 标准的 scheme
  (`standard: true`, 同 Electron 的 `registerSchemesAsPrivileged` standard) 的地址有自己的源 `<scheme>://<主机>[:端口]` (`url_fields` 的 `origin`,
  也算 `blob:<这个源>/…`), 别的是不透明源. 文档可以就在标准 scheme 带主机的地址上 (`appSchemes.documentUrl`; 不是标准的、没有主机的 (`app:///x`) 没有源, 页面不跟过去, 打一行 warn): `acde:window` `load('app://obsidian.md/index.html')` (或页面自己导航过去,
  `WebAppPage.#navigate` 和启动器 `#reload` 只认 `http://acde.local/` 和这个窗口登记过的 scheme 的地址), 新文档从后端取 (`PageSource.served`, 后端答什么
  就显示什么, 不回退到 entry), `location`、`document.URL`、`origin`、相对地址和 `/` 开头的地址都按它. 登记随窗口: 页面经 `window.serveScheme` 告诉启动器,
  之后的文档 `init.schemes` 带着它在解析地址之前登记; Worker 随 `WorkerEnv.schemes`.
  源之间的隔离: 应用的各个源 (`http://acde.local` 和各个标准 scheme 的) 之间的请求是跨源的 (`core/backend.ts` `crossApp`): 带 `Origin`、非简单请求先预检、
  回答要允许这个源 (CORS, 同对网络), `Origin` 是发请求的文档的源 (WebSocket 也是, `originHeader`), 不带 cookie; cookie 罐只是 `http://acde.local` 的
  (scheme 的文档 `document.cookie` 是空的, 写入不存; 发往 scheme 的请求不带也不存). 应用包里的文件 (`http://acde.local` 的资源) 对 scheme 的文档也是
  别的源的: `route` 给它们标 `crossOrigin`, CORS 模式的读 (`fetch`、XHR、字体、带 `crossorigin` 的样式表、模块脚本经 `moduleSource`) 失败, no-cors 的
  (`<img>`、样式表、经典脚本、`fetch` 的 `no-cors`) 照取, 结果不透明 (渲染器对这样的文档不再直接读盘: `LocalNet.foreign`, 建文档时和文档地址一变 (`setBaseUrl`) 由 `Engine::document_at` 设; realm 的源不是应用的 (`host::dom::abroad`, Rust 里查) 时总是 foreign, 页面把地址说成应用的也改不回来, 包里的文件改经页面的 `loadResource`, 样式表因此是不透明的, 字体要 CORS 而失败); 重定向到它上面的也一样 (no-cors 的答复是不透明的, 没有状态、头、地址和内容). 移植层要读包里的文件时由应用自己的后端供 (Electron 的 hub 在每个源上答
  `/__acde_electron/app/…`). 别的站点的文档 (`<iframe>` 里的远程页面) 碰不到应用的 scheme. 还没有: 网页存储 (`localStorage`、IndexedDB、
  Cache) 仍按应用分区, 不按源, 同一应用的几个源共用一份; `import` 包里的模块 (`modules.rs` 直接读盘的那条路) 不查源, 预加载模块靠它载入.
  **地址别名** (`acde:window` `alias(from, to)`, 已过时, 改用 `serveScheme`): `from` 是 `<scheme>://…` 前缀 (不能是 http(s)、ws(s)、file、data、blob、javascript、acde), `to` 是本页同源的路径;
  之后以 `from` 开头的地址都从 `ORIGIN + to + 余下部分` 取: 模块 (`modules.rs` `mapped` 解析完再换, `import` 的入口也换; 表在线程里, 页面和它的隔离世界共用) 和
  `core/net` `route` (fetch、XHR、样式表、图片、字体都经它). 同一个 `from` 再设就换掉旧的; 最长前缀优先. 表按线程: 页面开 Worker 时把当时的别名随 `WorkerEnv.aliases` 交给它 (`urlAliases`), Worker 线程里照设一遍; 脚本地址本身是别名地址的也先换掉.
- **代码缓存** (src/host `code_cache.rs` 存取, 和引擎无关; `modules/v8.rs` 的 `lookup` / `settled` / `produce_owed` 是 V8 这边; j8 没有代码缓存, 不调这些, 照旧从源码编译), 同 Chromium 给 V8 的
  `CachedData`: 页面从地址取来的模块 (本地文件或后端供的) 和 classic `<script src>` (`host.runScriptBytes`, 没有它的引擎照旧 `runScript` 文字),
  源码至少 1 KiB 的, 第一次编译后把 V8 的代码缓存写到盘上, 下次同样的源码直接反序列化, 不再解析. 内联脚本、内联模块、`blob:` / `data:`、Worker 不缓存.
  - 放哪: 每个应用一个目录 `<根>/<存储分区>` (分区同网页存储的 `app-<id>`; 只给有存储目录的分区, 内存分区如登录页不落盘), 根是 `$ACDE_CODE_CACHE_DIR`
    (绝对路径), 否则 `$XDG_CACHE_HOME/acde/code`, 再否则 `~/.cache/acde/code`; `ACDE_CODE_CACHE=off` 整个关掉. 每个目录上限 128 MiB, 每写一条后
    按修改时间删最旧的 (命中时改修改时间, 所以是 LRU), 比上限还大的不写.
  - 只给本用户: 缓存的代码看得出应用的源码, 别人能写的话还能塞进代码. 根和应用目录建成 0700 (`private_dir`, 每次写前也查), 已有的放宽了的收紧到 0700, 应用目录里的条目 (32 位十六进制的文件名和它们的临时文件) 删掉 (可能是别人放的; 别的文件不动, 根目录里什么也不删; 清旧条目也只认这种名字),
    不是本用户的普通目录 (别人的、符号链接) 就不用这个缓存 (`warn`); 文件以 0600 新建 (`create_new`).
  - 键: 文件名是 (种类 module / classic、引擎标记、URL) 的 SHA-256 前 16 字节, 同一地址的新源码覆盖旧的; 引擎标记是 V8 版本加
    `CachedDataVersionTag` (V8 版本和标志的哈希). 开发模式的模块代码含热编辑入口，源码哈希跟正式运行分开。
    文件头记种类、引擎标记、URL、源码的 SHA-256、载荷长度和 CRC32, 头补齐到 8 字节 (载荷对齐, V8 不再拷).
  - 校验在 V8 之前: V8 自己只比版本、标志和源码长度 (同长度的改动它照收), 正式版也不校验载荷, 所以源码的哈希、长度和 CRC32 由我们先对上;
    对不上的 (改过的源码) 算没命中, 写坏、写一半的文件删掉 (`warn`). V8 仍拒绝的 (`rejected`) 删掉重做. 都只是没命中, 页面照常从源码编译.
  - 命中时载荷不另拷给 V8: `CachedData` 借用读进来的缓冲区, 编译完读过 `rejected` 才放掉.
  - 写: 没命中的脚本跑完之后, 在下一个任务里 `CreateCodeCache` (这时顶层跑过时编译的函数也在里面, 下次少编译), 交给 `acde-code-cache` 线程写临时文件
    再改名 (两个窗口同时写同一条也不会读到半个文件); 进程退出时 (`host::exit`) 等它写完. 热重载换源码 (`liveEdit`) 之前先把欠着的缓存做掉, 缓存里只有
    和键里源码一致的代码.
  - 看命中: `RUST_LOG=perf=debug,code_cache=debug`, `perf::script` 每次编译一行 `cache=hit|miss|rejected|off`、读缓存和编译的毫秒数, 写的一行 `cached`.
  - 测试: `cargo test --lib host::code_cache host::modules` (第二次载入命中、改源码、写坏、半个文件、V8 拒绝、classic、内联不缓存、上限).
  内联脚本照浏览器以页面地址为名、位置按 HTML 算: 解析器记下每个 `<script>` 开始标签结束的那一行 (`render/parse.rs` 的 `set_current_line`,
  dom 原生方法 `scriptLine`; 不是解析器建的是 0), `dom/page.ts` 的 `inlineSource` 在源码前补这么多换行、首行再补到列 (内容跨行时用这行末尾的
  那段算, 单行时找 `>内容</`), 末尾加 `//# sourceURL=<页面地址>` (作者自己写了就不加). 两个引擎都不另给行列偏移的接口, 补位是共用的做法.
  脚本自己的键是 `<页面地址>#inline-<n>` (模块表按它区分, 两个内联模块不会撞), j8 给模块起名不看 `sourceURL`, 所以 j8 上内联模块的栈里是这个键,
  行列仍对.
  脚本总是开着: 解析器按开着脚本解析 (`render/parse.rs` 的 `scripting_enabled`, `<noscript>` 的内容是文本), render 的 UA 样式补一条
  `noscript { display: none !important }` (blitz 的 `default.css` 写在 `@media (scripting)` 里, stylo 的 servo 模式不认这个媒体特性,
  所以那条不生效). 还没有: 页面自己的 `@media (scripting)` / `matchMedia('(scripting)')`.
- **预加载模块** (清单 `window.preload`, `manifest/index.ts` `Manifest.preload`; `js/page/src/worker.ts`): 包里一个 `.js` / `.mjs` 的路径 (写法同 `entry`, 如 `/app/<id>/preload.js`,
  `Manifest.check` 查它在资源目录里). 应用的每个窗口每载入一个文档 (含 `location` 导航和 `reload()` 后的新文档), 运行时先把它当模块脚本载入并求值
  (`host.importModule`, 地址按资源前缀换成页面地址 `PageSource.assetUrl`, 和页面自己的脚本同一个全局), 等它连同顶层 `await` 做完, 才解析文档、跑文档里的脚本.
  所以它装的全局 (`window.x = …`)、事件监听 (`DOMContentLoaded`) 在页面脚本之前就在, 它可以 `await import('acde:…')` 拿到应用能用的模块.
  它抛错时报到控制台, 文档照常载入. 只给应用窗口, 桌面页和 `<iframe>` 的子文档不跑. 用途: 给移植来的程序 (如 Electron 应用的 preload) 先铺好环境.
  `window.world: 'isolated'` 时它跑在这个文档的隔离世界里 (自己的全局和内建, 经膜操作页面的 DOM, 用 `acde:world` 的 `exposeInMainWorld` 给页面接口),
  见 `docs/agents/runtime/realms.md`「隔离世界」.
- **相对地址**: 都按文档的地址解析, 和浏览器一样: acde-dom 的 `env.url` 一变 (加载、`pushState` / `replaceState`、前进后退) 就经 DomNative
  `setBaseUrl` 交给 render (blitz `set_base_url`), 所以 HTML 里写的、JS 设的属性 (`link.href`、`img.src`、`insertAdjacentHTML`)、内联样式和样式表里的
  `url()` / `@import` 都对 (样式表里的相对文档时按样式表自己的地址). 页面源码原样交给解析器, `getAttribute` 读到的是写的原文, 不改写成绝对路径. 还没有: `<base href>`.
- **新窗口** (`window.open`、带 `target` 的链接; acde-dom `dom/window.ts` `openWindow` / `openAuxiliary`, `dom/opened.ts`; 照 HTML 的 window open steps, libacde#50):
  - `window.open(url?, target?, features?)`: `url` 按文档地址解析, 解析不了抛 `SyntaxError` (DOMException, 不是 TypeError); `target` 空是 `_blank`;
    `features` 按规范的分词 (`tokenizeFeatures`: 分隔符、`=` 两边空白、`screenx` → `left` 这类旧名、小写) 只看 `noopener` / `noreferrer` (`yes` / `true` / 空 / 非零整数为真).
    `_self` / `_parent` / `_top` 和窗口自己的 `name` 导航当前窗口, 回当前 `window`; 这个页面开过、还没关的同名窗口再用 (有 `url` 就导航它); 否则经 `env.open(url, noopener)`
    开新窗口. `noopener` / `noreferrer` 时照常开, 但回 null. 开不了新窗口的环境 (`env.open` 回 null) 在当前窗口打开这个地址 (同以前), 回 null (规范是选当前窗口时回它): 不回当前 `window` 当新窗口, 否则页面对它 `close()` / `document.write()` 就关掉或改写应用自己.
  - 回的是跨 agent cluster 的 `WindowProxy` (`OpenedWindow`, 继承 iframe 的 `RemoteWindow`): `closed`、`close()`、`focus()`、`blur()`、`window` / `self` / `frames`、
    `parent` / `top` 是它自己、`opener` 是开它的窗口、`location` 只能写 (`href` 赋值、`assign`、`replace`, 按开它的页面的文档地址解析, 不合法抛 `SyntaxError`),
    读 `location.href` 抛 `SecurityError` (Chrome 对跨 agent cluster 一样). 新窗口在另一个线程和 isolate, 同源也不能同步访问它的 DOM.
  - 链接 (`<a>` / `<area>`) 的 `target` 不是当前窗口时同样走 `openAuxiliary`: `_blank` 默认 noopener, `rel=opener` 才不是; `rel` 有 `noopener` / `noreferrer` 一律是.
  - 窗口的页面 (`page/src/webapp.ts` `WebAppPage.#open`): 应用源上的页 (`http://acde.local/…`) 在会话给了 `WebInit.opens` 时经 rpc `window.open [url]` 开应用自己的新窗口
    (会话怎么开见 `docs/agents/runtime/layout.md`「单应用会话」), 句柄的 `close` / `focus` / `location` 经 `window.opened [window, op, …]` 交给会话 (窗口号回来之前的先排着);
    会话推 `openedclosed` 时句柄变成 `closed`; 被开的页面收 `navigate` 就照页面自己设 `location` 那样导航. `window.open('')` / `about:blank` 先给一个还没开的句柄,
    开它的页面给它设了地址才真开 (常见的「先开空窗口再写地址」不会留下一个空白窗口); 没设就关掉的什么都不开. 别的 http(s) 地址交系统浏览器 (`window.openUrl`),
    回一个已经 `closed` 的句柄 (同 COOP 断开的 `WindowProxy`: 打开了, 但拿不到它). 没有 `opens` 时 (应用不是 `multiple`, 或 acdes 会话) 应用源上的页和应用 scheme 的文档
    `env.open` 回 null, 按上面的规矩在当前窗口打开, `window.open` 回 null, 并在页面控制台 `console.warn` 一次原因 (`WebInit.opens` 是 `'needs-multiple'` 时提示在
    `acde.config.jsonc` 加 `"multiple": true`, 是 `'not-here'` 时说这个会话还不给页面开新窗口). `<iframe>` 里的页面开新窗口交给父页面 (`postParent('open')`, 父页面以 noopener 开), 它自己拿到断开的句柄.
  - 还没有: 开的窗口和开它的窗口之间的 `postMessage` (发出去丢掉, `opener.postMessage` 也没有) 和被开的页面里的 `window.opener` (是 null);
    新窗口的 `name` (同名再用只认这个页面开过的); `features` 里的 `popup` / `width` / `height` / `left` / `top` (新窗口用清单的 `size`); 应用 scheme 的文档开新窗口
    (在当前窗口打开); 表单的 `target` / `formtarget` (提交仍在当前窗口); acdes 会话里开新窗口 (见 `docs/agents/runtime/desktop.md`「还没有的」).
- **会话历史和 Navigation API** (acde-dom `dom/navigation.ts`, 照 HTML 规范的 navigate / 「触发 navigate 事件」/ 遍历算法, 行为对 Chromium):
  - 会话历史是窗口的: 每条记 URL、Navigation API 的 key / id、所属文档、`history.pushState` 的状态和 `navigation` 的状态 (都是存储用的序列化字节)、离开时的滚动位置.
    文档内的 (锚点、`pushState`、`intercept()` 过的导航) 在页面里改; 跨文档的 (`location`、链接、`navigation.navigate()` 没被拦、`reload`、遍历到别的文档的条目)
    把整份历史连同这次的类型 (`push` / `replace` / `reload` / `traverse`) 和离开的那条随 `env.navigate` / `env.reload` 交出去: 窗口的页面经 `window.reload(url, history)`
    交给启动器, 启动器 (`page/src/history.ts` `SessionHistory.kept` 查形状, 最多 50 条, 多了丢最早的) 放进下一个文档的 `init.history`, 新文档以它开始
    (`startSession`): `history.length`、`navigation.entries()` (只列和当前条目连着的同源条目)、`back()` 跨文档、`navigation.activation` (`from` 只在同源时有) 都接得上.
  - `navigate` 事件: 页面发起的导航 (`location`、链接、`history.*`、`navigation.*`) 先派它, 在 `beforeunload` (`WebAppPage.#leave`) 之前; `preventDefault()` 就不走
    (派 `navigateerror` (AbortError), `navigation.navigate()` 的两个 promise 拒绝). 规则照规范: 同源、URL 的 scheme 是 fetch scheme (或应用自己的标准 scheme) 才派;
    `canIntercept` 照「文档能不能把 URL 改成它」(http(s) 和应用的标准 scheme 只看 scheme / 主机 / 端口); 跨文档的遍历不可取消也不可拦; `hashChange` 按片段 (含空片段)
    变没变. `intercept({handler, precommitHandler, focusReset, scroll})`: 拦下的跨文档导航改成文档内 (先提交: 改 URL、加或换条目、`currententrychange`,
    再跑 handler, 都完成后 `navigatesuccess`, 再 resolve `finished` 和 `transition.finished`); `precommitHandler` 在提交之前跑, 可以 `redirect()` (只对 push / replace)
    和 `addHandler()`; 新的导航打断进行中的 (AbortError, `signal` 中止). 焦点: 导航期间焦点没变就交给 `[autofocus]` 或清掉; 滚动: push / replace 到片段或顶端,
    reload / traverse 回到记下的位置.
  - 用户代理发起的导航 (地址栏、Electron 的 `loadURL` / `reload`; `acde:window` 的 `load(url, {history})` / `reload()`, `WebInternals.userAgentNavigate`) 照规范的
    `browser UI` 不派 `navigate`, 页面拦不住 (`beforeunload` 照问).
  - 表单提交 (acde-dom `dom/forms.ts` `submitForm` 照 HTML 的 form submission 算法, 编码在 `dom/submission.ts`): `submit()` 不验证、不派 `submit`;
    `requestSubmit()` / 点提交按钮 / 回车 (隐式提交, 照 Chrome: 第一个可用的提交按钮被点, 禁用的默认按钮挡住文本框的回车, 没有按钮时只有一个挡隐式
    提交的字段才提交) 先验证再派 `SubmitEvent`, 派的过程中再次提交被忽略. 条目列表照「constructing the entry list」(图片按钮的坐标、`_charset_`、
    `dirname`、空文件、`formdata` 事件可以改, 构造期间 `new FormData(form)` 抛 `InvalidStateError`), 名字和值转成标量值串; 编码时换行统一成 CRLF.
    方法 / 地址 / 编码类型 / 目标先看提交按钮的 `formmethod` / `formaction` / `formenctype` / `formtarget`, 再看表单的, 目标最后看 `<base target>`.
    GET 把 `application/x-www-form-urlencoded` 串换掉地址的 query (`data:` 也是), `mailto:` 照规范拼 query 或 `body=`; POST 按
    `application/x-www-form-urlencoded` / `multipart/form-data` / `text/plain` 编出请求体. 导航放在任务里 (planned navigation), 后一次提交替换还没走的
    前一次; 文档还没 `load` 完时用 replace. POST 的请求体 (`PostResource`) 记在会话历史的条目上 (`HandedEntry.resource`, base64), 随历史交给下一个
    文档; 那个文档 (`page/src/worker.ts`) 不读入口文件, 用 POST 向后端取 (`PageSource.served`, 路径是根或包里的文件也一样), 303 和 POST 的 301 / 302
    改成不带体的 GET 并把条目上的请求体去掉 (之后刷新是 GET), 307 / 308 照带; 后端回什么 (含 4xx / 5xx) 就显示什么, 发不出去显示原因. 刷新和回到这条
    历史会再 POST (不问用户). 带请求体的导航不走「同文档片段」的捷径; `navigate` 事件的 `formData` 是这次的条目列表 (只有 POST).
    目标是这个文档里有名字的 `<iframe>` 时 (表单的 `target` / `formtarget`, 链接的 `target` 也一样, `dom/iframe/element.ts` `navigateNamedFrame`)
    GET 在那个框架里打开, 窗口不动; 别的目标交给 `env.navigate(url, target)`.
  - 还没有: 子框架 (`<iframe>`) 的历史仍是它自己一份、不进窗口的历史, 父页面拿不到 `contentWindow.navigation`; bfcache;
    `sourceElement` 只有链接和表单; `pageswap` / `pagereveal` 事件; 有名字的 `<iframe>` 只找这个文档自己的 (不找别的框架和窗口里的). 表单: 提交到
    有名字的 `<iframe>` 或别的窗口 (`target`) 的 POST 不发 (打一行日志, 框架只用 GET 取文档, 别的窗口拿不到请求体); 框架里的页面 POST 也不发; POST 到这个窗口载不了的地址
    (别的源, 不是应用自己的文档地址) 不发; 只有 UTF-8 (`accept-charset` 的旧编码不认); 刷新 POST 的结果不先问用户; 入口是 JS 的窗口应用 (不是 HTML)
    没有会话历史, 表单导航和链接一样只能回到入口.
- **样式表和别的子资源** (`<link rel=stylesheet>`、`<img>`、`@font-face`、CSS 背景图): 应用包里的文件 render 直接读盘; 读不到的 http / https /
  `blob:` 地址 render 的 `Loader` 发到页面线程, 经页面的网络栈取 (acde-dom `core/resources.ts` `loadResource`: 和 `fetch` 同一套路由、代理、
  证书、重定向, `acdev network` 里是 `image` / `stylesheet` / `font`). 规则按 destination 照浏览器: 图片和样式表 no-cors (不带 `Origin`;
  别的源的 body 不经 JS: `loadResource` 带上 `destination`, Rust 过 ORB 后把它封存, 页面拿到句柄, `loaded(id, handle)` 在 Rust 里按句柄取出 body
  并按不透明结束这次加载, canvas 的 taint 也就在 Rust 里定), 字体 cors (no-cors 的字体拿不到 body); 样式表要 2xx 的 `text/css`, 图片不看状态码; 失败在 console 报 `Failed to load resource: <url>: <原因>` (别的源的 no-cors 响应页面看不到状态码, 不报). `<link crossorigin>` 是 CORS
  请求 (空值和别的值不带凭据, `use-credentials` 带), 没过 CORS 检查算失败; 改 `crossorigin` 和改 `href` / `rel` 一样重取.
  `document.fonts` 列的是各表的 `@font-face` (acde-dom `fontFaceTexts`, 内部读 render 的规则, 跨源 (opaque) 的表也算, 像浏览器), 页面读这种表的 `cssRules` 仍是 `SecurityError`
  (Rust 里查: render 的 `sheetRule` / `sheetRuleCount` / `sheetInsertRule` / `sheetDeleteRule` 对不透明的表回 `SecurityError`; `sheetFontFaces` 对每张表
  只给 `@font-face` 的字体描述符 (family、weight、unicode-range 等), 不给 `src`, 和 `FontFace` 能看到的一样).
  `document.fonts` 里页面自己 `add` 的 `FontFace` (CSS Font Loading): 构造时给字节的当场解析 (render `fontFaceValid`, 不是字体是 `error`, `loaded` 以 `SyntaxError` 拒绝), 给 `url()` 的在 `load()` 时按顺序取到第一个是字体的; 在集合里且已加载的面交给 render (`fontFaceAdd`, 按 `family` 和 weight / style / stretch 描述符注册进文档的字体, 文字和 canvas 文字都用), `delete` / `clear` 时注销 (`fontFaceRemove`). `document.fonts.check(font, text)` / `load(font, text)` 照规范找匹配的面: `font` 按 `font` 简写解析 (render 的 `styleSet` / `styleGet`, 不是字体时抛 / 拒绝 `SyntaxError`), 族名 (不分大小写) 相同且 `unicodeRange` 盖住 `text` 里某个字 (默认一个空格) 的面; `check` 在这些面都已加载 (一个没有也算) 时为真, `load` 加载它们. 不按 weight / style 挑面; `display` 不起作用. SVG `<text>` 的字体库也有这些面 (按字体文件自己的族名, 同 `@font-face` 的面).
  - `<link>` 的 `load` / `error`: blitz fork 给每个 link 记它当前这一次取 (`SheetLoad`, 连同表里 `@import` 的表, 都答了才算完), render 的
    `take_loaded` 把取完的 link 和图片一起报, `sheetState` 说成败. 成了 (取到并进了 stylist) 派 `load`; 取不到、状态码或类型不对、`@import` 的表有
    一个没取到派 `error` (已取到的规则照样生效, 和 Chrome 一样). `href` 又变了或 link 离开了文档, 先前那次的答复丢掉, 不派事件; 换 `href` 时旧表留到新的
    答复来. 页面这边由 `deliverLoads` (`dom/media.ts`) 派: 每帧一次, 另外 link 接进文档、这三个属性变了、解析的 HTML 里有 `<link`、远程样式表答了
    之后各排一个 0 ms 定时器 (`dom/env.ts` `loads.expect`; preload 的属性和 preload 的答复也排), 不等帧 (没人看的窗口不出帧). 没有包装对象的 link 只在有 `onload` / `onerror` 属性时才建.
    `<img>` 接进文档时同样排一次: 克隆体插入时取图 (常是命中缓存, 插入当时就结束), 任务结束只提交不出帧, 不排就等不到它的 `load`.
  - `<link rel=preload>` (blitz fork `preload.rs`): 走和样式表 link 同一套记录 (`SheetLoad`、`sheetState`、`deliverLoads`), 取到派 `load`, 取不到派
    `error`, 不建表、规则不生效, 也不挡首帧和窗口 `load`. 取的时机同 HTML: link 接进文档, 或已接入时 `rel` / `href` / `crossorigin` / `as` /
    `type` / `media` 变了 (值没变不算); 离开文档或 `rel` 里没了 `preload` 时这次取作废, 不派事件. `rel` 同时有 `stylesheet` 时按样式表处理.
    `as` (不分大小写) 认 `style`、`script`、`font`、`image`、`track` 和 `fetch` (Fetch 的空 destination); 别的 (`audio`、`video`、`document`、
    没写) 不取也不派事件, 同 Chromium. `href` 空、`type` 不是这种资源能用的类型 (图片按这次构建能解码的格式, 字体 ttf / otf / sfnt / woff / woff2)、
    `media` 不匹配时也不取. 判定照 Chromium 而不是规范 (规范只在网络错误时派 `error`): 页面的加载器对 preload 不查样式表的 MIME 类型, 状态码不是
    2xx 算失败, 只有 `as=fetch` 什么状态码都派 `load` (`core/resources.ts` `bodyDespite`; 请求经 `NetHandler::preload` → `Load.preload` →
    加载器回调的第 7 个参数传过去). 本地包里的文件直接读盘, 没有就是 `error`.
    没做: 取到的内容不留给之后用它的请求 (样式表、脚本、图片会再取一次); 不解码 `as=image` 的内容 (Chromium 对不是图片的内容派 `error`, 这里是
    `load`); `rel="preload stylesheet"` 只派一次 (Chromium 两次); `modulepreload`、`imagesrcset` / `imagesizes`、`referrerpolicy`、CSP 不支持.
  - `link.sheet` / `document.styleSheets`: 取完才有 `CSSStyleSheet` (`ownerNode`、`href`、`media.mediaText`), 每次取完是新对象; 在取和失败时
    `sheet` 是 null. 响应对页面不透明的表, `cssRules` / `rules` / `insertRule` / `deleteRule` 抛 `SecurityError`. 透不透明由取这张表的那次
    请求定, 不看 link 现在的属性 (改了 `crossorigin` / `href`, 新表到之前手上还是旧表, 旧表的结论不变): `loadResource` 在响应头到的时候判,
    不是 CORS 请求而且路上到过别的源就是不透明 (Rust 的 tainting 不回 basic), 封存的 body 随 `loaded(id, handle)`、别的随 `loaded(id, bytes, opaque)`
    交给 render (`Load::finish_opaque` → `NetHandler::opaque`), blitz fork 记在这张表上 (`sheet_sources`, 连同取它的地址即 `sheet.href`, 和带来
    它的那次请求的 id). `CSSStyleSheet` 对象建的时候按这个 id (`sheetSerial`) 绑定到这一张表: `link.sheet` 在 id 变了时给新对象; 旧对象和从它
    拿走的 `cssRules` 每次读都核对 id, link 换了表之后读到的是空 (不会读到后来那张表的规则), 往里 `insertRule` 只改它自己. 包里的文件、`data:`、`blob:`、同源后端和过了 CORS 检查的可读写. `replaceSync` / `replace` 只给
    `new CSSStyleSheet()` 造的表, `<style>` / `<link>` 的表是 `NotAllowedError`.
  - `new CSSStyleSheet({media, disabled, baseURL})` 造的表 (acde-dom `dom/style.ts`) 的规则是 JS 里的文字, 按顶层规则切开, 不经 acss 解析 (`cssText` 是原文).
    `replace` / `replaceSync` 丢掉 `@import`, `insertRule` 插 `@import` 是 `SyntaxError`. 表记下造它的文档 (realm 的 `documentId`) 和 base URL
    (`baseURL` 按文档的 base 解析, 解析不了是 `NotAllowedError`; 没给就是文档当时的 base).
  - `document.adoptedStyleSheets` / `shadowRoot.adoptedStyleSheets` (`dom/adopted.ts`) 是 WebIDL 的 ObservableArray: `Proxy`, 目标是空数组 (`Array.isArray` 为真),
    每次读是同一个对象. 后备列表没有原型、用 `defineProperty` 写, `Array.prototype` 上的 setter 看不到它.
  - 下标赋值、`push` / `splice` / `reverse`、设 `length`、整个赋值 (任何可迭代对象, 先全部检查再换, 抛了就不改) 都即刻生效. 不是 `CSSStyleSheet` 是
    `TypeError`; `<style>` / `<link>` 的表、别的文档造的表是 `NotAllowedError` (影子根看宿主的 `ownerDocument`, 别的 realm 的表按 `toStringTag` 认).
  - 交给 render: 每次改动交整张列表的键 (`adoptSheets(根, 键)`; 文档的根是文档的 id, 影子根是宿主的 id). 表第一次被采用时得一个键, 文字、media、
    disabled、base URL 交给 render (`constructedSheet`); 之后 `replace` / `replaceSync` / `insertRule` / `deleteRule` / `disabled` 每改一次再交一次;
    表被回收时 `dropConstructedSheet`. `document.fonts` 也列被采用的表里的 `@font-face`; `styleSheets` 不含被采用的表.
  - render 一侧 (blitz fork `adopted.rs`): 每棵树 (文档, 或以宿主为名的影子树) 的列表里每一项是一张 acss 作者表, 同一张表被两棵树或被一棵树采用两次,
    acss 里就有两份. 被采用的表排在所有 `<style>` / `<link>` 的表之后 (后加的 `<style>` 也插在第一张被采用的表前), 同一棵树里按列表的顺序.
  - 换列表时新旧相同的开头不动, 其余从 acss 拿掉, 新的接在最后. 表的文字变了用 acss 的 `set_sheet_text` (只重算改了的规则碰到的元素), 其中的
    `@font-face` 照样取字体. 宿主释放时它那棵树的列表一起丢掉.
  - 回归测试: `tests/render/dom/adopted.rs` (层叠顺序、改表、影子树), acde-dom `test/adopted.test.ts` (ObservableArray 的各种改法、拒绝什么、改表后交给 render 的内容).
  - `<link>` / `<style>` 的 `media` 属性是表的 media list: 不匹配的表照取、照派 `load`、`sheet` 照有, 只是不生效; 改属性不重取.
  - `link.disabled` / `disabled` 属性停用 link 的表 (加载前就有属性的, 表一到就是停用的); `sheet.disabled` 读写 blitz 里那张表的 disabled 标志
    (`sheetDisabled` / `setSheetDisabled`), 不改属性.
  - `element.style`、规则的 `style` (acde-dom `dom/style.ts`): 读写交给 acss 的 `style_attr_*` (原生 `styleText` / `styleNames` / `styleGet` /
    `stylePriority` / `styleSet`, 不碰文档, 输入输出都是声明块的文字), 所以读到的是 acss 的规范写法 (`background-position: top left` 读回
    `left top`), 简写设进去是它的长写 (`length` / `item` 列长写), 读简写由长写拼回 (拼不回是空串), 无效的值什么都不改. 改了就把序列化后的文字写回
    `style` 属性 (`cssText` 也是先规范化再写); 元素的属性文字按 DOM 的改动计数缓存, 没改动不重读. Web Animations 写行内的 `animation-*` 也走这里.
  - `@counter-style` 规则是 `CSSCounterStyleRule` (`dom/counter-style.ts`): `name` 和十个描述符读规则文字 (acss 已经查过、规范化了); 设 `name` 要是
    合法而且能重定义的名字, 设 `system` 不能换算法, `alphabetic` / `numeric` 的 `symbols` 至少两个, acss 丢掉的值不改规则.
  - 没做: `window` 的 `load` 不等样式表和图片; 备用样式表 (`title`)、`CSSImportRule.styleSheet`、`MediaList` 的成员 (只有
    `mediaText` / `length`).
  - `<img>` 的取法: acdom 按 `<img>` 自己的 `crossorigin` 定 mode (`ImageHandler::cors`): 没有是 no-cors, `use-credentials` 带凭据的 CORS,
    别的值 (空值也算) 是 `anonymous` 的 CORS; CSS 的背景、遮罩图一律 no-cors. 改 `crossorigin` 和改 `src` 一样重取. acdom 按 URL 加 mode
    (`ImageKey`) 取、等、缓存, 所以同一个地址不同 mode 是两次请求、两份解码. 响应不透明时 render 先调 `NetHandler::opaque`, 解出来的图
    (`ImageData::origin_clean`, 位图和 SVG 都带) 就不是 origin-clean; render 只看这一位 (`taint.rs` `foreign_image`), 不按解码的身份猜. 结果在
    `settle` (`take_loaded` / `resolved` 前) 里分几路并行解码后交给 acdom.
  - 当图片用的 SVG 不读外面的东西 (acdom `util.rs` `image_svg_options`): `<image>` / `<feImage>` 的路径或 URL 一律不认 (usvg 默认按路径
    `std::fs::read`, 相对路径从工作目录算), `data:` 图最多解 32 MiB, 没有资源目录.
  - **canvas taint** (Rust 里定、Rust 里拒): 画过别的源的图 (`drawImage` 不透明的 `<img>`、`createPattern` 用它、画过这种图的 canvas /
    OffscreenCanvas / `ImageBitmap`) 的 canvas 记在 `Ids.foreign` / `OffscreenCanvases.foreign`, 只在 canvas 释放时清; 从此 `getImageData` /
    `toDataURL` / `toBlob` / `convertToBlob`、拿它当 WebGL `texImage2D` / `texSubImage2D` 的来源、
    `new VideoFrame(canvas)`、WebGPU `copyExternalImageToTexture` 都在 Rust 里回 `SecurityError` (`render::Error::foreign`). 不透明的 `<img>`
    本身当来源也一样. 包里的文件、`data:`、同源和过了 CORS 的图可读. `createImageBitmap` / `transferToImageBitmap` 照规范
    不拒, 给的位图带着 taint (`copyOf` 经同一套记账), 画它的 canvas 也 tainted. 限制: 结构化克隆 tainted 位图报 `SecurityError` (规范是 `DataCloneError`); `captureStream()` 调用时不报, 它的帧读不出来. `dom.capture` (拖拽图标的
    画面句柄) 不查: 它只交给宿主当拖拽图标, 页面拿不到像素.
- **别的源的经典脚本** (`<script src>` 不带 `crossorigin`、worker 的 `importScripts`): no-cors 取 (`SCRIPT_REQUEST`, destination `script`),
  Rust 过 ORB 和脚本的 MIME 检查后封存, 页面只拿到句柄, `host.runSealed(handle, url)` 在 Rust 里按响应的字符集 (BOM 优先) 解码、当经典脚本跑,
  不回任何值. 编译或运行当场抛的错一律换成新的 `Error('Script error.')`, 真错只写进 Rust 的 `js` 日志. 没做: 脚本定义的函数以后被调用时抛的错
  不静音 (浏览器会静音); 页面能用 `Function.prototype.toString` 读到脚本里函数的源码、能读它设的全局 (浏览器也一样).
- **音视频** (acde-dom `dom/media.ts` `#fetch`): `<video>` / `<audio>` 和 `<img>` 一样走 `loadResource`, destination `video` / `audio`
  (Rust `FetchDestination::Media`, 网络记录里是 Media). 没有 `crossorigin` 属性时别的源按 no-cors 取, 带 cookie 不带 `Origin`; ORB 只放
  嗅出是音视频、或 MIME 是 `audio/*` / `video/*` 的 2xx 回应 (206 要从 0 开始), HTML / JSON / 文本照拦. 页面只拿句柄, 句柄绑着发请求的元素
  (请求选项 `consumer` = 节点 id; 整份封存的媒体回应也绑, 没绑元素的媒体回应谁也兑换不了), `openMedia` / `openVideo` 用 `sealed::take_for(…, Media, 节点)` 兑换, 别的元素和别的用途拿不到.
  - 回应怎么留在 Rust (runtime `fetch/media.rs`): no-cors 的媒体请求带 `Range: bytes=0-` 和 `Accept-Encoding: identity`. 第一次回应是
    200 带 `Content-Length` 或 206 带 `bytes 0-…/总长`、没压缩, 就只读到 ORB 判完 (前 1 KiB), 封存一个 `MediaResource`
    (最终 URL、请求头、总长、MIME、`ETag` / `Last-Modified`); 读不出总长的 (分块传输、`*` 总长、压缩) 仍整份读进 Rust, 64 MiB 封顶.
    这次回应不断开 (`MediaResource::answered`): 发完 `End` 后 exchange 接着把它按块送进有界通道, 当 `Reader` 的第一路, 从头放不再另发请求.
    还没打开时这一路能存的 3 块记在页面份额里, 打开时转成 `Reader` 自己的份额; 没打开就丢掉时中止这一路、放掉连接, 打开了没人读就和别的路一样等 15 s 放掉.
    `openVideo` / `openMedia` 把它开成 `Reader` 交给播放器当 `media::Source::Ranged`: AVFoundation 的资源加载器 / GStreamer 的 `giostreamsrc` / symphonia 按偏移读,
    `Reader` 按 256 KiB 一块缓存, 最多 32 块 (8 MiB, 最久没用的先丢), 同时最多 3 路请求各管一个读位置 (音、视频交错读时不来回重连),
    每路最多 2 块在路上; 打开时在页面份额里记文件长度 (按 256 KiB 取整), 最多 (32 + 3 × 3) × 256 KiB, 短视频多的页面不会被记满. 读到缓存外、离已有一路 8 块以上的位置就另开一路 `Range: bytes=N-`.
    后来的每一路都要是同一份: 206 的起点和总长对得上 (服务器不认 Range 回 200 就从头读, 之后都从头读), `ETag` / `Last-Modified` 没变,
    不压缩, MIME 不是 HTML / JSON / XML / 文本 / 脚本 / 不嗅探的类型且是 `audio/*` / `video/*` 或和第一次一样; 不是就报错, 不交字节.
    起点为 0 的那路照样再过一遍 ORB 嗅探. 播放器释放时 `close()` 叫醒所有等着的读, 之后的读都以 `ConnectionAborted` 失败 (不用 `Interrupted`: `Source::fill_at` 会重试它).
    `<audio>` seek 时 (拿着播放器状态锁, 读线程这时还没开始重开) `interrupt()` 让等在停住的网络上的那次读马上以错误返回 (同样不是 `Interrupted`), 读线程丢掉它, 按新位置重开; 视频的后端不用它.
  - `<audio>` (src/host `audio/mod.rs` `openMedia`, src/media `sound.rs`): `Player::sound` 用 symphonia 在自己的读线程 (`acde-sound`) 里解,
    转成 48 kHz 立体声 (Hermite 重采样, 分块接着算) 进和视频一样的有界队列 (领先半秒), 混音线程只经 `VideoSound` 从队列取, 不解码、不读网络:
    网络跟不上时这个元素那几个 quantum 是静音、媒体时间停住, 混音器照常走; seek、循环、释放也不等网络. 别的源的 (`Source::Ranged`) 用
    symphonia 的粗略 seek (MP3 按字节比例跳到附近再往后找帧, 不从头扫), 没有帧数时按开头几帧的平均长度估 (MP3) 或报 NaN, 不为时长扫全文件;
    内存里的精确 seek, 没有帧数时扫一遍算时长. 只有声音的媒体放完队列就结束, 不等估出来的时长. 开好前等第一段 PCM (最多 10 s), 第一段就解不出时打开失败.
    同源的 `<audio>` 也走这条路 (以前在混音线程里从内存解). 应用包里的文件和 `<video>` 一样按地址开 (`openMedia(url)` → `host::dom::open_asset`, `Source::File`),
    边放边从盘上读, 不先整份读进 JS; 不是包里的文件时返回 `null`, 再走 `loadResource`.
  - 失败: 别的源的媒体 (句柄) 打开失败, 不管是兑换不到、份额记不下、截断、不是音视频还是第一段解不出, 一律和取不到一样: `MEDIA_ERR_NETWORK` (2)、
    `Failed to fetch`, `play()` 的拒绝文本也一样 (Rust `audio/mod.rs` `unloadable` 换成固定的 `TypeError: Failed to fetch`, acde-dom 在句柄这条路上按 `opaque`、
    在按地址开的那条路上 (应用的 scheme 窗口等别的源的文档开包里的文件) 按 `TypeError` 再换一次, 同步抛的也算);
    细节只写进 Rust 的 debug 日志 (`media` / `media::remote`). 页面自己的字节打开失败仍是 `MEDIA_ERR_SRC_NOT_SUPPORTED` 带原因.
    整份封存的媒体回应的份额跟着字节进播放器 (`Player::keeping`), 播放器释放才还; 页面自己给的字节 (同源取来的、`data:` / `blob:`) 是页面的内存, 不记份额.
  这样开的视频不干净: `Picture` 每帧带着 `foreign` 交给 `video_image`, 视频节点记进 `Ids.foreign`, 换成干净的来源或清掉画面时移除. 带 `crossorigin`
  的走 CORS, 服务器不给 `Access-Control-Allow-Origin` 就加载失败 (`MEDIA_ERR_NETWORK`). 同源地址重定向到别的源也算不干净.
  `data:`、页面自己的 `blob:`、包里的文件、同源和过了 CORS 的视频干净. 不干净的视频当来源时: `drawImage` 让 canvas tainted,
  `getImageData` / `toDataURL`、WebGL `texImage2D`、WebGPU `copyExternalImageToTexture` 报 `SecurityError`, `createImageBitmap(video)` 给
  带 taint 的位图, `new VideoFrame(video)` (和任何经 tainted 画布的 `VideoFrame`) 当场报 `SecurityError`, 所以 WebCodecs 编码器拿不到它的帧.
  `createMediaElementSource` 还没有, 音频的样本也到不了 JS. 开发工具 `route` 拦了的地址仍走 `fetch`, 当干净的字节.
- **本地资源的类型** (acde-dom `core/net/index.ts` `TYPES`): 应用包里的文件经 `fetch` / XHR 读到时按扩展名给 `Content-Type`, 只列页面加载要的类型
  (HTML、脚本、样式、JSON、wasm、字体、图片、音视频), 固定、和系统无关; 别的 (文稿、表格、压缩包、`.md` …) 是 `application/octet-stream`.
  用户文件的类型不走这张表, 走宿主系统 (`env.fileType`).
- **浏览器接口 → 窗口** (acde-host `webapp.ts` / `pagecalls.ts` / `downloads.ts`): `window.close()` / `location.reload()` 关闭 / 重启这个 web;
  桌面页也接 `location.reload()`, F5、Ctrl+R 在桌面页上也重载 (页面自己 `preventDefault` 了就不管; 只在桌面页, 应用窗口不抢这两个键, 终端要用 Ctrl+R): `WebAppPage.reloadable` 先派 `beforeunload`, 没被拦下就发 `window.reload`, 启动器按桌面重新拿面再起页面;
  `localStorage` / `sessionStorage` 见 `docs/agents/web/storage.md`「网页存储」; `alert` 画在窗口里 (`confirm` / `prompt` 返回 false / null; acdev dev 里能事先答复, 见
  `docs/agents/dev/dev-ipc.md`「acdev dev」的 `dialog`. 页面可以等用户回答的模态对话框还没有);
  外部链接交给浏览器应用 (宿主窗口里要 slots 的浏览器应用跑不了, 不打开, 见 `docs/agents/web/default-apps.md`「默认应用」), 下载 (`<a download>` 等, `pagecalls.ts` `#download`) 由页面胶水取到内容后经 rpc 发 `page.download`, 但会话和单应用宿主窗口的启动器都没接这个方法 (回 501 unsupported), 所以现在不存文件, 页面只记一行 `download of …` 日志; 桌面的 `on('download')` 事件也就收不到; 打开 / 保存文件的选择器见 `docs/agents/web/fs.md`「打开和保存文件」; 隐藏 / 显示是 `visibilitychange`;
  `screen.*` 是主输出的逻辑尺寸; `navigator.userAgent` / `platform` 在所有宿主上都报 Linux (`X11; Linux x86_64` / `Linux x86_64`, Broker 的 `UserAgent`,
  经 `WebInit.navigator`), 产品段是 `acde/<真实版本>`. 运行时对应用呈现统一的 Linux 环境: 交互语义一律照 Linux (编辑快捷键是 Ctrl;
  页面若看到 `MacIntel`, 编辑器库会把快捷键改绑到 Command, 同一窗口里就有两套规矩), 跨宿主一致.
  需要宿主系统信息的应用以后由 `acde:` 模块单独提供, 不从 `navigator` 猜.
- **`<select>`** (https://html.spec.whatwg.org/#the-select-element): 选中状态在 render (`dom/select.rs`), 每个 option 自己记 selectedness
  和 dirtiness (`Form.selected` / `dirty`, 没设过时跟 `selected` 属性), 照规范: 没有 `multiple` 时选中一个就清掉别的、插入选中的 option
  也清掉别的、两个以上留最后一个, 显示大小为 1 时一个都没选就选第一个没禁用的 (插入、删除、`selected` / `multiple` / `size` 属性变了、
  `option.selected = …` 之后); `selectedIndex = …` 不再补选; 表单 reset 回到属性. list of options 只算直接的 option 和 optgroup 里的
  (`dom.options`). option 的 `:checked` 跟 selectedness. 显示: 下拉框 (显示大小 1) 画第一个选中项的文字和箭头, 宽是最宽的选项;
  列表框 (`multiple` 或 `size` > 1) 每个 option 和 optgroup 标签一行 (组里的缩进), 高 `size` 行 (`multiple` 默认 4), 能滚,
  选中行底色 (有焦点蓝底白字, 没有灰底); 列表框的 option 有盒子 (`getBoundingClientRect` 是它那一行, `elementFromPoint` / 鼠标事件
  落在 option 上, 和 Chrome 一样), 下拉框的 option 是 0×0. 交互 (acde-dom `dom/select.ts`): 下拉框按下 (mousedown 没被取消) 打开
  选项列表, 拖到一项松开或再点一项选中、发 `input` 和 `change`, 点外面或 Esc 关掉不改; 列表打开时指针和键盘只给它 (Tab 选中当前项再
  照常移焦点), 上下 / Home / End / PageUp / PageDown 移高亮, Enter / 空格选中, 打字跳到开头相同的项. 关着有焦点时上下左右 / Home /
  End / PageUp / PageDown / 打字直接改选中项, 空格、Alt+上下、F4 打开. 列表框按下选中那行, `multiple` 时 Ctrl 切换、Shift 从锚点选到
  这行, 键盘同理 (Shift 扩展, Ctrl+上下只移光标, Ctrl+空格切换). 焦点移走、窗口失活、隐藏、改大小时关掉列表. `showPicker()`: 禁用时
  `InvalidStateError`, 下拉框打开列表 (不查 transient activation: acde-dom 还没有用户激活的模型). 选项列表由 render 画在帧的最上面 (不在
  文档里, `Engine.picker`, 每帧按 select 的位置重排: 下面放得下放下面, 否则放空间大的一边并截短、能滚), 所以出不了窗口; 滚轮在列表上
  滚列表, 在外面先关掉列表.
- **`<input type=range>`** (https://html.spec.whatwg.org/#range-state-(type=range)): 值的净化在 render (`dom/values.rs` `RangeValue`, `value` 和
  `set_value` 都过它): min 默认 0、max 默认 100 (比 min 小时取 min)、step 默认 1 (`any` 不对齐)、无效值取中点, 夹到范围里再按 step 从 min 起
  四舍五入对齐 (按 min / step 的小数位数用整数算, 和浏览器的十进制结果一样, 不出 1.8000000000000003), 超出 max 时取不超过 max 的最大一档;
  `min` / `max` / `step` 改了时重新净化已有的值. 画 (blitz-paint `draw_range`, `SpecialElementData::RangeInput(比例)`): 灰色轨道、左边一段和
  圆形滑块用文字颜色 (和复选框、单选框同一个 `accent_color`), 默认 `appearance: auto` (render 的 UA 样式表),
  `appearance: none` 时不画; 默认 129 × 16. 交互 (acde-dom `dom/rangeinput.ts`): 按下 (没被取消) 按指针位置设值并跟着拖, 每次变发 `input`, 松开时和按下时不同发 `change`;
  有焦点时 左 / 下 减一档、右 / 上 加一档、PageUp / PageDown 十分之一、Home / End 到两头, 各发 `input` 和 `change`.
- **`<input type=color>`** (https://html.spec.whatwg.org/#color-state-(type=color)): 值的净化在 render (`dom/values.rs` `simple_color` / `color_string`, `value` 和 `set_value` 都过它; acde-dom 不再自己净化): 合法的简单颜色 `#rrggbb` 转成小写, 别的一律 `#000000`. 画 (blitz-paint `draw_color_swatch`, `SpecialElementData::ColorInput(sRGB)`): 照 Chrome, UA 样式给 50 × 27 的灰底按钮 (1px `#767676` 边框、内边距 1px 2px), 内容框里左右缩 2px、上下缩 4px 是填值颜色的色块, 带 1px `#777777` 的边; `appearance: none` 也画色块 (Chrome 一样). 还没有取色器: 点它不弹窗, 只能由页面设值.
- **XML 文档和命名空间** (render `xml.rs` / `serialize.rs` 的 `XmlSerializer`, acde-dom `dom/namespaces.ts`): `DOMParser` 的 `application/xml`、
  `text/xml`、`application/xhtml+xml`、`image/svg+xml` 用自己的 XML 解析器 (XML 1.0 + Namespaces 1.0): 良构检查 (标签配对、只有一个根、属性
  不重复 (按原名和按命名空间 + 本地名)、名字字符、`--` / `]]>`、未声明的前缀、`xml` / `xmlns` 前缀的约束), 实体 (五个预定义的、字符引用、
  内部子集的一般实体 (替换文本按内容再解析, 不许递归, 展开上限 16 MB / 32 层)、外部实体不读; DOCTYPE 的公共标识是 HTML 规范列的那几个
  XHTML / MathML 的就认 HTML 的命名字符引用; 有外部子集或参数实体引用且不是 standalone 时未声明的实体跳过, 否则是错), 换行规范化, 属性值
  空白规范化. 不良构时文档只有一个 `parsererror` 元素 (命名空间 `http://www.mozilla.org/newlayout/xml/parsererror.xml`, 文字是原因和行列).
  结果是 `Document` (接口照规范, `createDocument` 的才是 `XMLDocument`), `contentType` 是给的类型, URL 是页面的. 节点有 `CDATASection` 和
  `ProcessingInstruction` (render 里是带标记的文本 / 注释节点, `Ids.cdata` / `Ids.pis`, 同 doctype 的做法). 元素和属性带任意命名空间和前缀
  (`Ns::Other`, `namespace_uri` / `prefix` / `attributes_ns` / `*_attribute_ns`), `createElementNS` / `setAttributeNS` / `createAttributeNS`
  照规范 validate and extract (`InvalidCharacterError` / `NamespaceError`), `lookupNamespaceURI` / `lookupPrefix` / `isDefaultNamespace` 照
  locate a namespace. 每个节点有所属文档 (`Ids.owners`, 只记不是页面文档的, `Ids.documents` 记 DOMParser / `createDocument` /
  `createHTMLDocument` / `new Document()` 的文档和类型): 插入时 adopt 到父节点的文档, `importNode` / `adoptNode` 改, `ownerDocument` 跟着;
  属性名和 `getElementsByTagName` 只在 HTML 文档里的 HTML 元素上转小写, `tagName` 同理. XML 文档里元素的 `innerHTML` / `outerHTML` 用 XML
  序列化 (require well-formed, 不良构抛 `InvalidStateError`), 赋值用 XML 片段解析 (上下文元素的命名空间声明都在作用域里, 出错 `SyntaxError`).
  `XMLSerializer` 照 DOM Parsing 现在的编辑稿 (2026-11) 的 XML 序列化 (命名空间前缀表、`ns1` 生成前缀、空元素 `/>`): 元素的命名空间和继承的
  相同时去掉它自己的默认命名空间声明 (包括 `xmlns=""`), 属性的前缀在作用域里没绑定过时照留 (`xlink:href`), 否则生成没用过的 `nsN`.
  比编辑稿多一条, 和 Chrome 一样: 前缀表里一个前缀只算它最近绑定的命名空间, 已绑定到别的命名空间的前缀 (祖先声明的、元素自己的)
  不再给属性用, 所以序列化再解析不会把元素或属性挪到别的命名空间 (编辑稿照字面会写出 `xmlns:p` 把作用域里的 `p` 改掉). 和 WPT 里三个
  子测试不一致 (`prefix bound to an empty namespace URI`、`prefix of an attribute is NOT preserved`、`nearest-declared prefix even if the
  prefix is assigned to another namespace`, 最后这个要的输出再解析后属性在错的命名空间); Chrome 只在 `xmlns=""` 上和我们不同 (它都留着). HTML 里的内联 SVG 的 `xmlns` 属性解析成没有前缀的声明 (html5ever 给的是
  空串前缀), 不再序列化成 `<xmlns:svg>`. WPT macOS 上 `domparsing`
  147 → 277 / 2369 (`DOMParser-parseFromString-xml-parsererror` 23 / 23、`XMLSerializer-serializeToString` 29 / 33、实体、CDATA、往返全过;
  剩下的大多是 `innerHTML` 的 Trusted Types、`createContextualFragment`、`positional-methods` 那批和 iframe); `dom/nodes` 3066 → 4114 / 6112
  (62 个文件变好, 没有变差的; `createElementNS`、`createDocument`、`*NS` 的属性和集合、处理指令、选择器大小写).
- **XML 页面** (https://html.spec.whatwg.org/#read-xml, acde-dom `dom/page.ts` `loadPage`, render `Dom::parse_xml_document`): 从服务器取的页面
  (`PageSource.served`) 带着响应的 `Content-Type` 交给 `loadPage`; 类型的本质 (去掉参数、转小写) 是 XML MIME 类型 (`text/xml`、
  `application/xml` 或子类型以 `+xml` 结尾: `.xht` / `.xhtml` 的 `application/xhtml+xml`、`image/svg+xml` …) 时用上面的 XML 解析器解析成页面,
  别的类型和没有类型时照旧按 HTML. 页面这时是 XML 文档 (`Ids.page`, `document.contentType` 是那个类型): 页面里的节点 (之后建的、克隆的、
  `innerHTML` 解析的也是) 带 `IN_XML_DOCUMENT`, 属性名、`tagName`、选择器的类型名都区分大小写, `innerHTML` 用 XML 片段解析; `<style>` 里的
  CDATA 段就是样式文字, 照常渲染 (WPT `css/` 两千多个 reftest 的参考页 `ref-filled-green-100px-square.xht` 靠它画出绿方块). 不良构时页面只有
  一个 `parsererror` 元素. 按 HTML 再解析时页面回到 HTML 文档.
- **按名字和序号取成员** (WebIDL 的 legacy platform object, acde-dom `dom/legacy.ts` 的 `legacy(shape)` 出 Proxy 的 handler, 照规范的
  [[GetOwnProperty]] / [[DefineOwnProperty]] / [[Delete]] / [[OwnPropertyKeys]]): 序号是可枚举的自有属性, 名字是不可枚举的
  (`Object.keys` 只有序号, `in` 和 `getOwnPropertyNames` 有名字), 没有 setter 的写入失败 (严格模式抛 TypeError), `preventExtensions` 失败.
  - `HTMLCollection` (`document.forms.login`、`getElementsByTagName('input').title`、`children`、`select.options`、表格的 `rows` / `cells` /
    `tBodies`, 这三个现在是活的 `HTMLCollection`): 按文档顺序第一个 id 等于名字、或 HTML 元素的 `name` 等于名字的元素 (`namedItem` 同一段,
    一遍扫完); 自有属性和原型上的成员优先 (`length`、`item` 还是自己的).
  - `HTMLFormControlsCollection` (`form.elements`, 同一个对象; 不含 `<input type=image>`): 一个匹配给元素, 几个给活的 `RadioNodeList`
    (现在是 `NodeList` 的子类, `value` 读写选中的单选钮). `fieldset.elements` 是 `HTMLCollection`.
  - `Window` (named access): `Window.prototype` 和 `EventTarget.prototype` 之间是一个 Proxy (`window.ts` `namedProperties`, 规范的
    WindowProperties): id 等于名字的元素 (原生 id 表, `getElementById`), 没有再找 `name` 等于名字的 `embed` / `form` / `img` / `object`.
    `window.box` 和裸名字 `box` 都能取到, 每次现查 (删除、改 id 立刻生效); 全局对象的自有属性、`Window.prototype` 的成员和 `let` / `const`
    声明优先; 不可枚举. 几个同名元素时只给第一个 (规范给 `HTMLCollection`), 不管 iframe 的 `name`.
  - `HTMLFormElement` (`[LegacyOverrideBuiltIns]`): `form[0]`、`form.title`. 先找它的 listed 元素 (不含图片按钮), 没有再找它里面的 `img`,
    都没有再查 past names map (元素改名后旧名字仍然指它, 元素不再属于这个表单时去掉); 名字盖过原型上的成员 (`<input name="submit">` 之后
    `form.submit` 是那个 input), 只有自有属性排在名字前面. 写入照普通对象走原型上的 setter (`form.action = …` 仍然改属性).
    表单的包装对象是 Proxy (`realm.ts` `exotic` 在构造时换上, 登记进包装表的就是它), 所以 **acde-dom 自己的代码不许从可能是表单的
    包装对象上按名字读成员**: 用 id 调原生接口, 或 `realm.ts` 的 `inner(node, 'parentNode')` (从原型读, receiver 还是这个对象; 页面加的
    自有属性也挡不住它). 测试 `test/named.test.ts` 最后一条给表单放上和每个成员同名的控件, 和没重名的表单逐项对照.
    每次按名字读表单是一次查表: 文档有改动 (`version` 变了) 后第一次读某个名字做一次 `querySelectorAll` (只在这个表单里; 页面出现过
    `form` 属性之后 (`flags.formAttributes`, 和 `inlineHandlers` 一样从标记和 `setAttribute` 记下) 才另查整个文档里 `form=<id>` 的控件),
    之后同一个名字不再调原生接口 (`test/cost.test.ts`: React 挂 500 个 input 的表单, 每次 append 一次查询).
  - `HTMLSelectElement` / `HTMLOptionsCollection`: `select[i]`、`select[i] = option` (null 是删掉, 超出长度先补空的 option, 不是
    `HTMLOptionElement` 抛 TypeError)、`length = n`.
  - `NamedNodeMap` (`element.attributes`): `attributes[i]`、`attributes['name']`、`attributes.name` 按限定名取 `Attr`,
    同名取第一个; HTML 文档里的 HTML 元素只列全小写的名字; 内置的 `length` / `item` 等优先, 具名属性不可枚举
    (WebIDL `[LegacyUnenumerableNamedProperties]`). 名单按 DOM 版本号缓存. Chrome 把 `length` / `item` 也列进
    `Object.getOwnPropertyNames`, 我们按规范不列.
  - 还没有: `document.<name>` 和 `window.<id>` (Document / Window 的具名属性)、
    `classList[0]` (`DOMTokenList`)、`map.areas`; 解析器给的 form owner (错位嵌套时 `img` 和控件属于哪个表单) 不记, 一律按最近的
    祖先 `form` 和 `form` 属性算.
- **通知**: `Notification` 转给桌面 (`on('notification')`); 桌面没在显示时 (调试窗口) 由宿主窗口发系统通知 (hostwin `system/notify.rs`). 页面给的文字
  当不可信数据: macOS 用 `osascript -l JavaScript -e <固定脚本>`, 文字只经环境变量 `ACDE_NOTIFY_*` 传 (放进 argv 会被当成选项); Linux 走
  `org.freedesktop.Notifications` (body 只在服务端报 `body-markup` 时转实体). Windows 没有系统通知 (宿主 `Shell` 不绑定 `notify`): 平台表 win32
  `standalone` 的 unsupported 里有 `notifications` (SDK `WEB_CAPABILITIES`: 不用在清单里声明的网页能力, `acde:capabilities` 照样列出, 不能当服务名),
  这时页面的 `Notification.permission` 是 `denied`、构造后发 `error` (`PageCalls` 不装 `env.notify`), Broker 的 `notify` 回 501 `unsupported`.
  Windows 完整桌面照常转给桌面.
- **声音**: `Audio` / `AudioContext` (acde-dom `src/audio/`, src/host `audio/`): 解码 (symphonia) 和混音 (每个 web 一个 48 kHz 立体声 f32
  `Mixer`, 线程 `acde-audio`) 到处一样. 输出: Linux PipeWire (`output.rs`; libacde 的两处 PipeWire 连接, 即这里、`acde:audio` 的 runtime `sound/`, 都经 `runtime::pw_context` 建, 带 `module.rt = "false"` 不加载 module-rt: 没有 RTKit 时它把整个进程的 RLIMIT_RTTIME 设成 0 且收不回来, 之后任何实时线程一次没睡满就被内核 SIGKILL (daily-run3 桌面被杀); 512 帧的延迟不靠实时调度也够); macOS / Windows cpal 默认设备 (`output_cpal.rs`, 用设备当前的采样率,
  Hermite 重采样, 设备要 f32). 3 秒没声音关流; 没有设备 (或 `ACDE_AUDIO=null`) 按墙上时间渲染丢掉.
  - **`AudioContext` 的状态**: 照标准构造完是 `suspended` (`currentTime` 为 0), 下一个任务变 `running` 并发 `statechange`; 不要求用户激活
    (标准允许浏览器要求粘性激活, 我们总是允许开始, 和 WPT 给浏览器的设置一样). 混音器里的 context 建好就在跑. 开始前页面先 `suspend()` 的,
    不再自己变 `running`, 等 `resume()`. `state` 在 `suspend()` / `resume()` / `close()` 里同步改, `statechange` 在下一个任务发.
  - **`OfflineAudioContext`** : 两种构造写法, 采样率 3000–768000 Hz 照给的 (`sampleRate` 是 context 自己的, `decodeAudioData` 也重采样到它),
    声道 1 或 2 (3–32 以 `NotSupportedError` 拒绝, 还没有), 状态从 `suspended` 开始. 它的图不进混音器: 建节点、连线、参数都落在页面线程上一个只给
    离线 context 的 `Mixer` 里 (src/host `audio/mod.rs` `offline_cmd`), 不开声音设备; `startRendering()` 把整张图交给 `acde-offline-audio` 线程池 (4 条)
    一次算完 `length` 帧 (最后一个 quantum 截断, 不钳到 ±1). 一次最多 2^28 个样本 (帧数乘声道, 1 GB; 构造时超了是 `NotSupportedError`), 一个页面的声音内存 (src/host `audio/budget.rs`:
    在算的离线渲染、延迟线、卷积核、振荡器波表) 加起来也最多这么多 (离线渲染超了 promise 以 `RangeError` 拒绝), 页面没了时它还在算的渲染停下, 结果存成 AudioBuffer: 先发结束的音源的 `ended`, 状态变 `closed`, 兑现 promise, 下一个任务
    发 `complete` (`OfflineAudioCompletionEvent.renderedBuffer`). 第二次 `startRendering` 是 `InvalidStateError`; `suspend(time)` 还没有
    (`NotSupportedError`), `resume()` 是 `InvalidStateError`. `currentTime` 是已经渲染到的帧 (按 quantum). 渲染开始后再对这张图做的改动不生效.
  - **空间化** (`PannerNode` / `AudioListener`, src/host `audio/spatial.rs`): 方位角、仰角、三种距离模型、声锥和 `equalpower` 照规范
    §6 的算法 (参数在一个 quantum 里变时逐样本算, 不变时每 quantum 算一次), 单元测试对着 Chrome 的 `OfflineAudioContext` 输出 (2e-5 内).
    和规范伪代码不同、照 Chrome 的一处: 声锥用「声源指向听者」的方向 (正对听者的声源增益是 1). 监听者是每个 context 一个隐藏的图节点
    (`Kind::Listener`, 9 个参数, 第一次读 `context.listener` 时建), 排序时每个 panner 排在它后面; 还没建时用规范的默认值.
    `HRTF` 不是实测的冲激响应 (仓库里没有 HRTF 数据库): 球形头模型 (Brown & Duda 1998), 每只耳朵一个分数延迟 (Woodworth 公式, 头半径
    0.10 m; 8 抽头加窗 sinc, 多 4 个样本的固定延迟) 和一个头影滤波器 (一极一零), 外加一个后方衰减; 各方向的宽带电平和耳间时差按 Chrome
    (IRCAM 数据) 的白噪声测量标定 (`EAR_LEVELS` / `REAR_LEVELS`, 测试里 ±0.05、±3 个样本). 没有耳廓的仰角线索. 照规范 HRTF 下参数按 k-rate,
    每 quantum 算一次, 增益、延迟和滤波系数在 quantum 内线性过渡 (不出拉链声); 立体声输入左进左耳、右进右耳 (和 Chrome 一样不交叉).
    输入变静时清掉延迟线和滤波器状态.
  - **振荡器** (`OscillatorNode` / `PeriodicWave`, src/host `audio/wave.rs`): 四种基本波形和自定义 `PeriodicWave` 一样是规范的傅里叶级数,
    照 Chromium 的 `PeriodicWave` 做成限带波表: 表长按采样率 (≤ 24 kHz 2048, ≤ 88.2 kHz 4096, 以上 16384), 每八度 3 档, 每档砍掉会混叠的
    分量, 归一化 (峰值 1) 按第一档算; 播放时表内和相邻两档之间各线性插值. 波表在页面线程建好再交给混音线程: 基本波形按 (形状, 采样率)
    缓存 (弱引用, 没有振荡器用了就释放), 自定义波形在构造 `PeriodicWave` 时建; 都记进页面的声音内存, 放不下时抛 `RangeError`.
    对 Chrome: 四种波形各三个频率和指数扫频、负频率、detune、22.05 / 96 kHz、自定义 (归一化与否) 每样本差 5e-5 内.
  - **效果节点** (src/host `audio/` 下各一个文件, 在 `graph.rs` 的 `Effect` 里): 都在混音线程按 quantum 算, 页面只发设置 (`NodeOp`).
    - `BiquadFilterNode` (`biquad.rs`): 系数照 Chromium `Biquad` (f64, 含频率 0 / 奈奎斯特和 Q ≤ 0 的边界), 参数在 quantum 里变时逐样本重算;
      `getFrequencyResponse` 在页面线程用当前参数算 (超出 0–奈奎斯特的频率给 NaN).
    - `DelayNode` (`delay.rs`): 每声道一条环形延迟线, 线性插值; `maxDelayTime` 0–180 s (以外 `NotSupportedError`). 延迟线在页面线程
      分配、记进页面的声音内存, 放不下时构造抛 `RangeError` (和分配不出的 `ArrayBuffer` 一样), 不在混音线程分配. 在环路里的延迟节点
      先读后写, 最少 128 帧 (规范的要求); 环路里没有延迟节点时整个环静音 (`muted`).
    - `WaveShaperNode` (`shaper.rs`): 曲线映射和 2x / 4x 过采样的上下采样滤波器照 Chromium (128 / 256 抽头核, 4x 是两级 2x).
    - `DynamicsCompressorNode` (`compressor.rs`): 移植 Chromium 的 `DynamicsCompressorKernel` (BSD), `reduction` 每 quantum 回填.
    - `ConvolverNode` (`convolver.rs`, realfft): 三级非均匀分块的重叠保留 (128 / 1024 / 8192 帧一块), 没有额外延迟;
      `normalize` 照规范的算法, 只是校准增益照 Chrome 和 Firefox 用 -58 dB (规范写成四舍五入的 0.00125, 差 0.7%). 设 `buffer` 时在页面线程
      算好各块的频谱 (和 Chrome 一样同步), 单声道冲激响应的左右两路共用一份频谱, 记进页面的声音内存, 放不下时抛 `RangeError`. 冲激响应 1、2 声道 (4 声道是 `NotSupportedError`, 还没有), 采样率要和 context 相同.
    - `AnalyserNode` (`analyser.rs`): 混音线程把输入的单声道下混记进 32768 帧的环 (`Shared.tap`); `get*Data` 在页面线程取最后 `fftSize`
      帧, Blackman 窗、FFT、平滑和分贝照规范 (同一批样本只算一次).
    - 尾巴 (`Node::tail`): 输入静了以后节点还会出声的帧数 (延迟 = `maxDelayTime`, 压缩器 1.625 s, 卷积 = 冲激响应长度, 滤波器到输出低于 1e-7),
      尾巴没完的节点不回收、算作还活着.
    - 对 Chrome: 同一段脚本 (`OfflineAudioContext`, 每种节点) 在 Chrome 和 acdev 里各跑一遍, 结果对比见 libacde 提交信息.
- **视频** (src/media `acde-media`): 用系统的框架解码, 不随包带编解码器 (不链接 ffmpeg).
  - `Player::open(source)` (`Source::Bytes` 内存里的字节, `Source::File` 打开的文件, 或 `Source::Ranged` 按范围取的远程回应, 按字节范围读, 不整份读进内存) 探出 `Info {duration, width, height, audio, video}`, 每个轨一条读线程 (`acde-video` / `acde-video-audio`; `Player::sound` 只有声音, `acde-sound`) 各自往
    有界队列里解: 视频 RGBA 帧 (领先 4 帧), 音频 48 kHz 立体声 f32 交错 (领先半秒). 两个轨分开读, 不会一个轨满了卡住解封装器让另一个轨饿死.
    `seek(t)`: 清队列, 两条线程都停下后由最后一条重启解码器. 消费方拉: `take_audio` (混音器线程)、`frame_at(t)` (取到时间的最后一帧,
    更早的丢掉)、`first_frame` (等第一帧, 给海报帧和尺寸).
  - Linux `gst.rs`: 先按开头的字节认容器 (MP4 / QuickTime 的 `ftyp`、Matroska / WebM 的 EBML、Ogg), 自己放解封装器
    (`qtdemux` / `matroskademux` / `oggdemux`), 不让 GStreamer 自己挑: 自动挑会把 HLS / DASH 播放列表之类交给会去取别的 URL (含 `file://`)
    的元素. 再保险一层: 管道里加进任何 Source 类或读 URI 的元素 (`deep-element-added`) 就整个拒绝. `giostreamsrc` 读来源
    (`gio_stream.rs` `SourceStream`: 自己的 GInputStream + GSeekable, 按位置读 `Source::read_at`, 文件是 `pread`, 只读解封装器要的那段) → 解封装器 → 一个 `multiqueue` (一个轨空了它会给另一个轨多存, 两个轨交错远也不卡死) → 每个轨一个
    `decodebin3` (只剩解析和解码) → 视频 `videoconvert ! videoflip video-direction=auto ! videoconvert` 成 RGBA (旋转标签在这里转正), 音频
    `audioconvert ! audioresample` 成 F32LE 48 kHz 立体声, 各进一个 `appsink` (不按时钟, 最多 2 个缓冲). 解封装器发 `no-more-pads`、
    预滚完、要的轨都接上才报 Info. seek 是 FLUSH | ACCURATE, 目标前的帧和样本丢掉. 运行时要 gst-plugins-base / gst-plugins-good (MP4、WebM 解封装, Opus, VP8 / VP9) 和
    gst-plugin-va (硬解); H.264 / AAC 的软解是 gst-libav (经 Arch 的 GPL ffmpeg), Arch 包里是可选依赖.
  - macOS `apple.rs`: `AVURLAsset` 带 `AVURLAssetReferenceRestrictionsKey = ForbidAll` 开 (文件里引用别的文件或 URL 一律不跟), 不许走
    网络; 数据由 `AVAssetResourceLoader` 代理 (`AcdeMediaLoader`) 按字节范围从来源读 (`Source::fill_at`; 一次最多给 4 MiB,
    要到文件尾的请求也只给这么多, AVFoundation 再按剩下的范围要), `AVAssetReader` 解出
    BGRA 帧 (拷出时换成 RGBA, 按轨道的 `preferredTransform` 转 90 / 180 / 270 度) 和 LPCM; seek 是取消旧的
    reader 按时间范围新建. AVFoundation 只认 MP4 / QuickTime: WebM 在 macOS 上打不开 (Safari 自己解析 WebM, 这里没有).
    - 每个轨一个 `AVAssetReader`, 只挂这个轨的输出, 两者放在这个轨的一把锁里, `copyNextSampleBuffer` 全程拿着这把锁.
    - `cancelReading` 只在拿着这把锁时调 (停止、seek、reader 释放): 它当场拆掉 reader 里的 FigAssetReader 和它的信号量,
      另一条线程这时若正等在 `copyNextSampleBuffer` 里, 就会用到已释放的内存.
    - 两个轨不共用 reader, 停止时每个轨只等自己那一次读返回, 不牵扯另一个轨.
  - `<video>` (acde-dom `dom/media.ts` `HTMLVideoElement`, src/host `audio/mod.rs` `openVideo` / `present`, `audio/video.rs`): 和
    `<audio>` 共用 `HTMLMediaElement` 和混音器. `openVideo` 在线程 `acde-video` 里开 `Player`、等第一帧, 再把 `VideoSound` 交给这个 web 的
    混音器 (`Cmd::AddMedia`, 混音器的 `MediaSource`): 有声音时媒体时间跟着放出去的声音走 (解码跟不上就停在那里等), 没声音或声音轨先完了
    按混音器的时间走, 到 `duration` 就结束 (`ended`). 帧在页面的动画帧里交 (`presentVideos`, 在播或刚 seek 的视频才要帧): `present`
    取到媒体时间为止的最后一帧 (seek 后先交新位置的第一帧, 看 `Player::epoch`), 写进每个视频一张的 `GpuImage` (`Gpu::write`, 渲染时
    vello 按 generation 拷), 交给 render `Dom::video_image`: 节点的画面 (帧像素坐标, blitz 按 `object-fit` / `object-position` 放进内容框,
    UA 样式 `object-fit: contain`) 加固有尺寸 (`set_video_size`, 变了重排; 没有帧时是 300×150). `videoWidth` / `videoHeight` 在
    `loadedmetadata` 时就有; 之后帧尺寸变了发 `resize` (`readyState` 是 `HAVE_NOTHING` 时不发, 照标准). `canPlayType` 按 `acde_media::TYPES`
    (平台能开的容器). 换源 / 去掉 `src` 清掉画面 (`clearVideo`); 播放器释放 (`Player` 的 drop) 在单独线程里停解码器, 不卡混音器和 JS.
  - 视频从哪读 : 同源的本地资源 (包内文件、借出的目录, 如壁纸页的 `/media/`) 按文件开: JS 把地址交给 `openVideo(media, node, url)`,
    src/host `dom.rs` `open_asset` 用和 `fetch` 同一个 `Assets::file` 找文件 (解开符号链接后核对仍在目录里), 打开后交 `Source::File`,
    播放时只按范围读要的部分, 1 GB 的壁纸视频不再整份进内存. 找不到 (别的源、`blob:` / `data:`、后端路径) 时 `openVideo` 同步回 `null`,
    退回 `loadResource`: 整份取来再交字节或封存的句柄 (见上面「音视频」). 开发工具 `route` 拦了这个地址时走 `fetch`, 让假的回应生效. 按文件开的不经 `fetch`,
    所以不出现在网络记录里. `file:` 地址的视频还没有 (`loadResource` 不给 `file:`). `<audio>` 还不按文件开: 同源的整份取来交字节, 别的源的按范围读 (见上面「音视频」).
  - 解析出来的 (`loadPage`、`innerHTML` / `outerHTML` / `insertAdjacentHTML`) 和克隆出来的 (`cloneNode` / `importNode`) `<video>` /
    `<audio>` 有 `src` 或 `<source>` 就自己开始加载 (标准: 设了 `src` 就跑加载算法), `preload="none"` 且没有 `autoplay` 时发 `loadstart` 和
    `suspend` 后停在 `NETWORK_IDLE`, 等 `play()` 再取. 还没有: 海报图 (`poster`)、`seeked` 等到新位置的帧画出来再发、文字轨、MSE.
  - 帧现在在 CPU 内存里, 送进 GPU 要上传一次; 硬解的零拷贝 (Linux dmabuf、macOS IOSurface) 还没有.
- **设备的标准接口** (acde-dom `src/device/`, src/host `device.rs`, 每个 web 都有的原生 `device`): 系统的状态只经 web 标准接口给网页,
  改设置的不在这里 (标准里没有, 那些归 `acde:power` 等模块). `navigator.getBattery()` (Battery Status): Linux 上读 UPower 的 DisplayDevice
  (runtime `machine/battery/linux.rs`), 属性变了经 PropertiesChanged 推给同一个 `BatteryManager`; macOS 上读 IOPowerSources 的内置电池
  (`machine/battery/macos.rs`, 读法在 `machine/iokit.rs`), 由 `IOPSNotificationCreateRunLoopSource` 在 `acde-battery` 线程自己的 CFRunLoop 上通知.
  两边都发 `chargingchange` / `levelchange` / `chargingtimechange` / `dischargingtimechange`. macOS 的 `charging` 同 Chrome, 接着电源就是真 (包括充满、
  被系统停在 80% 的时候), `chargingTime` 只在正在充时给「Time to Full Charge」, 充满是 0; `dischargingTime` 只在用电池时给「Time to Empty」, 系统还在估算时是 Infinity.
  没有电池、没有 UPower 或别的平台按规范给接着电源的默认值 (charging true, level 1, chargingTime 0, dischargingTime Infinity).
  每个 navigator 只有一个 BatteryManager, `getBattery()` 回同一个 promise.
  `navigator.wakeLock.request('screen')` (Screen Wake Lock, 只在 Linux; 别处没有 `navigator.wakeLock`): runtime `wakelock.rs` 拿 logind 的
  `idle` inhibitor (acdes 的电源策略认它) 外加会话总线上 `org.freedesktop.ScreenSaver.Inhibit` (GNOME / KDE 宿主桌面认它), 两个都拿不到就
  NotAllowedError; 页面不可见时请求被拒, 变成不可见时放掉所有锁并发 `release`.
  `IdleDetector` (Idle Detection, 只在 Linux): runtime `idle.rs` 读 logind 会话的 `IdleHint` / `IdleSinceHintMonotonic` / `LockedHint` 并跟着
  PropertiesChanged; `userState` 是 idle 当且仅当会话标了空闲且已空闲到 threshold (不到就定时补算), `screenState` 看 LockedHint. 空闲提示由桌面写给
  logind (acdes 的合成器、宿主桌面的会话管理器), 所以比 threshold 更早的空闲要等桌面先标. 授权是审批能力 `idleDetection` (清单声明,
  `IdleDetector.requestPermission()` 弹 acdev 的批准提示, `permissions.query({name: 'idle-detection'})` 看它); threshold 小于 1 分钟 TypeError.
- **WebCodecs** (libacde-next #15; src/media `codec/`, src/host `codecs.rs` (`natives.codecs`), acde-dom `src/media/webcodecs/`): 包级别的编解码,
  和上面按整个文件放的 `Player` 分开; 同样只用系统的编解码器. 现在有 `VideoDecoder`、`VideoEncoder`、`AudioDecoder`、`AudioData`、
  `AudioEncoder`、`EncodedVideoChunk` / `EncodedAudioChunk`, 页面和专用 worker 里都有 (worker 的 `natives.codecs` 是它自己线程上的一套,
  随 worker 结束). `VideoFrame` 内部的画布用 `OffscreenCanvas`, 所以 worker 里也能用, 也收 `OffscreenCanvas` 作源.
  `VideoFrame`、`AudioData`、`EncodedVideoChunk` / `EncodedAudioChunk` 能经 `postMessage` / `structuredClone` 传 (按值复制, 两边各关各的;
  已关闭的抛 DataCloneError), 前两个还能转移 (源对象随后关闭); 存储用的序列化 (IndexedDB、`history.pushState`, 包在 `core/clone` 的
  `forStorage` 里) 对它们抛 DataCloneError, 和规范一致. 能编什么看平台: macOS 只有 H.264 / HEVC 编码器
  (所以导出 MP4, 不能出 VP9 的 WebM), Linux 按 GStreamer 装的插件现场答 (见下; 用户 11-26 定的: 接受各平台格式不同, 不自带 libvpx).
  - 每次 `configure` 起一个 `acde::media::codec::Instance`, 在自己的 `acde-codec` 线程上按顺序处理输入; 输出经 `open` 给的回调回页面,
    页面还没处理完的最多 2 个 (且合计 64 MB), 多了编解码线程等着 (`Callback::call_then` 的回执), 所以解码快过页面时不会堆帧.
    每取走一个输入回一个 `taken`, `decodeQueueSize` 减一并 (每批) 发 `dequeue`. `close` / `reset` / 页面或 worker 结束时线程结束,
    在等页面的也照样结束 (停止标志); `reset` 和出错把挂着的 `flush` 分别以 AbortError 和那个错误拒绝.
    VideoToolbox 在自己的线程上异步交出帧和块, 回调里经 `Waker` 给编解码线程发一个 `Poll` (多次唤醒合成一个), 由编解码线程照常
    (按序、受上面的回执约束) 交给页面: 不 `flush` 的实时编解码也一块不落、不晚一帧. `Waker` 握着命令通道的发送端, 所以关闭时显式发 `Stop`.
  - macOS: VideoToolbox 解 H.264 / HEVC (`avcC` / `hvcC` 描述, 或没有描述时从第一个关键帧的 Annex B 里取参数集)、VP9 (按 codec 字符串造
    `vpcC`)、AV1 (`av1C`), 出 BGRA 再在 Rust 里换成紧排的 RGBA, 页面拿到 `format: 'RGBA'` 的 `VideoFrame`. VideoToolbox 按解码顺序给帧,
    所以按 SPS 允许的重排深度 (`max_num_reorder_frames`, 没有时按 level 的 DPB; HEVC 的 `sps_max_num_reorder_pics`; 最多 16) 扣住再按时间戳
    放, `flush` 时全放. 硬件 VP9 解码器有最小尺寸 (M3 Pro 上 64x48 起不来, 96x72 可以), 所以给了 coded size 时 `isConfigSupported`
    真的按这个尺寸开一次会话来答. 这台 Mac 能解 h264 / hevc / vp9 / av1 (vp8 不行), 只能编 h264 / hevc.
  - 色彩: H.264 / HEVC 的码流没标矩阵 / 原色 / 传递函数时 (VUI 里没有, 格式描述的扩展里就没有), 照 Chrome 按 BT.709 补进格式描述的扩展再开会话,
    否则 VideoToolbox 给标清尺寸默认 BT.601, 颜色和 Chrome 差几个色阶 (clip.mp4: 50,102,202 对 Chrome 的 44,103,208). 标了的照码流的, 只补缺的那几项.
    VP9 的帧头自带色彩空间, 不补.
  - 交给 VideoToolbox 的每一帧带一个序号当 refcon (不是装箱的指针), 时长按序号记在表里; 回调和被拒的那一帧谁先把序号取出来谁处理,
    所以不会重复释放. 没有描述的 H.264 / HEVC 是 Annex B, 送进去前改成 4 字节长度前缀; 描述里的 NAL 长度不是 4 的也照样改写.
  - 页面一侧: `EncodedVideoChunk` / `EncodedAudioChunk` 自己留一份字节, 交给原生的就是这一份 (原生那边再复制), 不经公开成员.
    `dequeue` 每批取走的输入发一次 (微任务合并), 页面的 `output` 回调抛的异常照未捕获异常报, 不关编解码器.
  - 音频解码 (macOS, AudioToolbox 的 `AudioConverter`, 一包一包喂, 出 f32 交错再在 Rust 里拆成平面): AAC-LC (`mp4a.40.2` / `mp4a.67`;
    描述是 AudioSpecificConfig, 包成 `esds` 当 magic cookie; 没有描述时块是 ADTS, 去掉头再送)、HE-AAC / HE-AACv2 (`mp4a.40.5` / `40.29`,
    要描述: 输入格式取 `kAudioFormatProperty_FormatList` 的第一项, 输出才是 SBR 加倍后的采样率; ADTS 里的隐式 SBR 没测过, 答不支持)、
    Opus (单声道和立体声, 映射族 0; 包的帧数从 TOC 算, 写进包描述)、MP3、FLAC (16 / 24 位, 不给 cookie, 帧头自带参数). Vorbis 系统没有, 不支持.
    页面拿到 `format: 'f32-planar'` 的 `AudioData` (Chrome 给 Opus 是 `f32`, 格式本来由实现定, 页面按 `copyTo` 取).
    - 和 Chrome 对齐的几处 (`chrome-raw` 逐块比过): 时间戳是帧计数的钟, 起点是 configure / flush 后第一块的时间戳, 之后按已出的帧数累加,
      不看后面各块自己的时间戳 (Opus 第二块是 13000 不是块上的 14000). Opus 有 OpusHead 时开头扔掉 pre-skip 那么多帧, 扔掉的也算进钟
      (第一块 648 帧在 -500); 没有描述不扔. AAC 不剪 priming (第一块在 -21333). 解码器都设 `kAudioConverterPrimeInfo` 为 0, 不然 Apple 的
      Opus 解码器自己再扔开头 120 帧, 和 libopus 错开 2.5 ms.
    - 还不一样的: Apple 的 MP3 解码器自己扔掉 529 帧解码延迟 (PrimeInfo 管不到, PrimeMethod 不可设), Chrome 不扔: 我们的 MP3 比 Chrome
      早 11 ms, 结尾也少这 529 帧.
    - 测试数据 `tests/fixtures/media/tone2*` (左 440 Hz 右 660 Hz) 由 ffmpeg (aac、libopus `-frame_duration 60`、libmp3lame、flac) 和
      `afconvert -d aach` / `aacp` 生成, `packets.py` 抽包; 测试按左右声道的频率、和 ffmpeg 解码结果的对齐 (Opus、FLAC 逐样本一致) 来判.
  - 视频编码 (macOS, VideoToolbox 的 `VTCompressionSession`): H.264 (Baseline / Main / High, 按 codec 字符串) 和 HEVC Main. 帧在 JS 里取可见区域的
    RGBA (`videoFrames.rgba`; 尺寸和配置不同时先画到配置大小的画布上缩放), Rust 换成 BGRA 写进会话自己的 IOSurface 像素缓冲池. 不重排帧 (没有 B 帧),
    关键帧只在第一帧和页面要的时候出 (`MaxKeyFrameInterval` 设得很大, 和 Chrome 一样); 码率按 `AverageBitRate`, `bitrateMode: 'constant'` 用
    `ConstantBitRate`; `quantizer`、`alpha: 'keep'`、L1T1 以外的 `scalabilityMode` 答不支持. H.264 照 Chrome 按 codec 字符串的 level 查尺寸
    (level 的最大帧宏块数和边长), 所以 `avc1.42001f` 的 1080p 不支持; HEVC 不查 (Chrome 也不查). 色彩: 会话和像素缓冲都标 bt709 原色、sRGB 传递、
    bt709 矩阵、有限范围, `decoderConfig.colorSpace` 报同样的值 (Chrome 报的就是这个). 输出: 长度前缀的块 + `avcC` / `hvcC` 当描述 (从输出格式的
    `SampleDescriptionExtensionAtoms` 取, 变了才再给); `avc.format` / `hevc.format` 是 `annexb` 时换成起始码, 关键帧前带上参数集, 不给描述.
    关键帧按 NAL 类型认 (H.264 IDR, HEVC IRAP). `metadata` 和 Chrome 一样: 第一块 (和描述变了的块) 有 `decoderConfig` (成员按字母序, 描述是
    `ArrayBuffer`), 其余是 `{}`; `isConfigSupported` 交回的配置也按字母序并补上默认值.
  - 音频编码 (macOS, `AudioConverter` 从交错 f32 到 AAC-LC): 单声道和立体声, 系统编码器收的 AAC 采样率都行 (Chrome 只给 44.1 / 48 kHz,
    我们多给不碍事); 码率取编码器列出的最接近的一档. AudioSpecificConfig 从编码器的 `esds` cookie 里取, 随第一块给; `aac.format: 'adts'`
    时每包加 ADTS 头, 不给描述. 时间戳照 Chrome: 第一个输入的时间戳起按帧数算, 每包 1024 帧, 48 kHz 下时长 21333 / 21334 交替.
    和 Chrome 不同: Chrome 结尾多出一个静音包 (48 kHz 一秒是 50 包, 我们 49 包), 我们的已经含 priming 和全部输入帧 (解回来结尾完整),
    所以导出的 MP4 比 Chrome 的短 21 ms. `decoderConfig` 在第一块上 (不管有没有描述), 成员按字母序. `bitrateMode: 'constant'` 还没有 (答不支持);
    `isConfigSupported` 交回的 `opus` 也按 Chrome 补上默认值.
  - Opus 编码 (macOS, 同一个 `AudioConverter`): 单声道 / 立体声, 输入的采样率在转换器里转成 48 kHz, `opus.frameDuration` 2.5-60 ms. 描述是
    OpusHead: pre-skip 取编码器的 `kAudioConverterPrimeInfo` (312, 和 Chrome 的 libopus 一样), 输入采样率照写; 时间戳按 48 kHz 的帧钟.
    一秒 48 kHz 立体声 51 包, OpusHead 和 Chrome 的逐字节相同; 按 pre-skip 剪掉后与输入逐样本对齐. 非 48 kHz 输入多出转换器的延迟
    (44.1 kHz 8 帧, 16 kHz 23 帧, 都在 1 ms 内). `opus.format: 'ogg'`、`usedtx`、`useinbandfec`、`packetlossperc` 系统编码器做不到, 答不支持;
    `complexity`、`signal`、`application` 是调优提示, 接受但不生效.
  - `AudioData` 的格式互转照 Chrome 的规则, 逐字节一样: 整数转浮点正半边除以最大值、负半边除以最小值的绝对值; 浮点转整数先夹到 [-1, 1],
    按同样的不对称比例乘, 在 float32 里算完截断, 再夹到上限 (u8 先加 128 再截断).
  - Linux (GStreamer, `codec/gst/`): 每个编解码器一条自己搭的管线 `appsrc ! [解析器] ! 编/解码器 ! 转换 ! appsink`, 不用 decodebin / 自动挑选, 也没有
    任何 source 元素 (和 `gst.rs` 一样不碰 URI). 共用的部分和 macOS 一样: 同一个 `Session` 接口、`acde-codec` 线程、`Waker` (appsink 的 `new-sample` /
    `eos` 回调唤醒编解码线程去取, 所以不 `flush` 也一帧不晚), 音频的帧计数钟、OpusHead pre-skip、平面化都在 `codec/pcm.rs`, 两个平台共用.
    - 能不能做按这台机器装的插件现场答: 解码器按 sink caps 在注册表里找, 按 rank 选第一个能进 READY 的 (硬件解码器没有设备时进不了 READY,
      就轮到下一个), 结果按元素名缓存. 没有解析器的 (VP8 / VP9 / 音频) 要整份 caps 都收 (`can_sink_all_caps`, 所以只认 `codec-alpha=true` 的
      `vp9alphadecodebin` 不会被挑中); H.264 / HEVC / AV1 前面有解析器 (`h264parse` / `h265parse` / `av1parse`, gst-plugins-bad) 时按「编码族 +
      codec 字符串里的 profile」找 (`can_sink_any_caps`), 格式 (avc / byte-stream) 由解析器转, 所以只收 byte-stream 的解码器也能用. 不用的解码器:
      `openh264dec` (flush 之后只出一帧、不 flush 不出帧) 和 `faad` (扔掉第一帧, 48 块 AAC 只出 47 块, 和 Chrome 的一块对一块不一样).
      编码器只用会配置、测过的几个: `vp8enc` / `vp9enc`、`x264enc`、`opusenc`、`avenc_aac` (rank 为 none 也用); `voaacenc` 结尾丢输入
      (一秒 48 kHz 只出 46 包), `fdkaacenc` 没测过, 都不用. 不假设 H.264 编码: 没有 `x264enc` (gst-plugins-ugly) 就答不支持. VP9 只编
      profile 0 8 位; HEVC / AV1 不编. HEVC / AV1 解码有解码器时答支持, 但还没有一个真的解过帧的测试 (缺口).
    - 时间戳: GStreamer 的 PTS 是无符号纳秒, WebCodecs 的是有符号微秒, 所以每段 (configure / flush 后) 以第一块的时间戳减一小时为原点换算, 按 PTS
      记下原来的时间戳和时长, 输出时按 PTS 取回 (输出按呈现顺序, 比它早的记录一并丢掉). `x264enc` 把所有 PTS 推后 1000 小时 (min-pts),
      对不上时按第一个输出和最早的输入算出这个固定差再取.
    - `flush`: `appsrc` 发 EOS, 取完 appsink 里的直到 EOS, 再给 `appsrc` 发 FLUSH_START / FLUSH_STOP 让整条管线从头接收 (改状态到 READY 再回
      PLAYING 不行: appsink 的 EOS 标记不清, 之后一帧也取不到). 解码器 `flush` 后第一块要是关键帧 (按码流认: H.264 IDR、HEVC IRAP、VP9 / VP8
      帧头), 和 macOS 一样报错. 编码器 `flush` 后重新开始 (下一帧是关键帧, 音频钟从下一个输入重新算).
    - 颜色: 解码输出只要 I420 / YV12 / NV12 / NV21 (别的格式由 `videoconvert` 转成这几种, 只换排列不换矩阵), 再在 Rust (`gst/yuv.rs`) 按
      caps 的矩阵和范围换成 RGBA: `videoconvert` 的 8 位快速路径不准, clip.mp4 换出 43,99,206, 精确算是 44,103,208 (Chrome 的值). H.264 / HEVC
      没标色彩时照 Chrome 当 BT.709: 有解析器 (`h264parse` / `h265parse`, gst-plugins-bad) 时在它的 src pad 上改 caps 事件, 只补没标的项
      (VUI 标了 BT.601 的照用); 没有解析器时只能把 `appsrc` 的 caps 标成 bt709 (那样标了别的色彩的流也按 BT.709 换, 是缺口). VP9 关键帧头里
      带色彩空间, `vp9dec` 不看它, 所以每个关键帧解析帧头, 变了就改 `appsrc` 的 caps (`colorimetry`). 编码也在 Rust 里转 (`yuv::i420`, 2x2 平均
      色度, 有限范围; 经 `videoconvert` 时 30,160,90 回来是 28,160,87), 三种编码器都按 BT.709 (Chrome 的 VP8 / VP9 / H.264 编码器都是 BT.709,
      `decoderConfig.colorSpace` 也报 bt709); 四种纯色编码再解回来差 2 级以内. VP8 码流标不了色彩, Chrome 解没标的 VP8 也当 BT.709 (不给
      `colorSpace` 解它自己编的块, 颜色照样对), 所以 VP8 解码同样标 bt709; `tests/fixtures/media/chrome-flat.vp8.json` 是 Chrome 编的四种纯色,
      解回来和 Chrome 差 2 级以内.
    - 解码器的 `max-errors` 设 0 (坏数据当场报错, 和 Chrome 一样); `optimizeForLatency` (`Config::VideoDecoder::realtime`) 时 `avdec_*` 只用
      切片线程 (帧线程会扣住线程数那么多帧, 实时解码就晚了), 不给时照 libav 默认 (Chrome 也是这样分的); NVIDIA 的解码器 (`nvh264dec`、`nvh265dec`、`nvvp9dec` 等, 有 `max-display-delay`) 这时设 `max-display-delay=0`:
      默认的 -1 对不是 live 的上游 (我们的 appsrc) 在重排序之外再扣住 2 帧 (GStreamer 1.24 `gstnvh264dec.cpp` 的 `get_preferred_output_delay`,
      为了吞吐), 实时解码就少出这 2 帧, 要到 flush 才给.
    - `vp8enc` / `vp9enc`: realtime deadline、`lag-in-frames` 0、关键帧只在第一帧和页面要的时候 (`keyframe-mode=disabled`, 页面要时在
      `appsrc` 上发 force-key-unit 事件), 没给码率时 `target-bitrate` 0 (按分辨率自动). `x264enc`: `tune=zerolatency` (每帧当场出块, 和
      VideoToolbox、Chrome 的 openh264 一样)、没有 B 帧和 AUD、关键帧间隔 7200; 只收偶数尺寸.
    - Opus 编码: 输入先重采样到 48 kHz; `opusenc` 结尾只多编一帧, 2.5 / 5 ms 帧 (比 pre-skip 312 短) 时最后 192 帧输入会丢. 所以 `flush` 前
      自己补 60 ms 静音 (`flush` 时编码器可能还没出过包, pre-skip 未必知道, 所以按最长的帧补), 再把这一段的包数截到
      ceil((输入帧数 + pre-skip) / 每包帧数) (pre-skip 取第一包 caps 里的 OpusHead), 和 macOS、Chrome 的包数一样 (20 ms 一秒 51 包).
      OpusHead 自己写 (pre-skip 取 `opusenc` caps 里 streamheader 的, 输入采样率照写), 和 Chrome 逐字节一样.
    - AAC 编码: `avenc_aac` 的 AudioSpecificConfig 带一个「没有 SBR」的同步扩展 (`11 88 56 e5 00`), 意思一样, 换成 Chrome 的两字节形式;
      priming 是 1024 帧 (AudioToolbox 2112), 所以 48 kHz 一秒 48 包 (macOS 49, Chrome 50).
    - 音频解码: AAC 给 raw + `codec_data` (ADTS 去掉头, 同 macOS), Opus 只给映射族 0 的 caps 不给 OpusHead (pre-skip 由 `pcm.rs` 扔, 和
      macOS 一样), MP3 给 `parsed=true` 的 caps (按第一块的帧头), FLAC 把 `fLaC` 和 STREAMINFO 作 caps 的 `streamheader` (`flacdec` 只认这个).
      HE-AAC 由 FFmpeg 解时 SBR 带出的高频让过零点数不准, 所以测试按自相关量频率.
    - 验证环境: 11-26 起测试机连不上, Linux 这一半在本机 OrbStack 的 Debian trixie arm64 容器里编译和测 (GStreamer 1.26.2), 按三套插件
      (`GST_PLUGIN_SYSTEM_PATH_1_0` 只放那几个包的 .so) 跑同一套 `tests/media_codec.rs`: base + good (VP8 / VP9 / Opus / MP3 / FLAC; 没有 AAC
      和 H.264, 相应的测试跳过)、base + good + bad + ugly (再加 H.264 编码; H.264 解码和 AAC 因为上面不用的元素答不支持)、再加 libav (全部).
      mediabunny 验收页在容器里的 acdev 运行时上 8 / 8 (全套插件), 只有 base + good 时 VP9 解码、Opus 解码、WebM 导出三步过. 测试机
      (x86_64 CachyOS, Intel 核显的 VA 元素) 上还没跑过.
  - 限制: 在还有输入没处理完时再 `configure`, 没处理的那些按 `reset` 丢掉 (规范要求按旧配置处理完).
- **合成的媒体来源** (`MediaStreamAudioDestinationNode`、`canvas.captureStream()`; src/media `capture/` 的 `Capture::synthetic`, src/host
  `capture.rs` 的 `register` / `tap_*`, `audio/live.rs` 的 `LiveOut`, acde-dom `src/media/stream.ts` 的 `syntheticSource`):
  - `AudioContext.createMediaStreamDestination()`: 音频图里一个 `StreamOut` 节点 (种类 16, 一个输入、没有输出, 和别的节点一样每个量子都处理), 把输入
    (单声道复制成双声道, 上下文不是 48 kHz 时线性重采样) 写进一个合成的音频 `Capture`, 登记在和麦克风同一张来源表里. 所以它的轨道在别处就像麦克风:
    另一个上下文的 `createMediaStreamSource`、`<audio srcObject>` 都能用, 录制器经 `tapOpen` / `tapRead` / `tapClose` (`natives.audio`) 读 PCM.
    轨道全部停下时释放来源. `channelCountMode` 是 `explicit`, 收 `channelCount` 等选项.
  - `HTMLCanvasElement.captureStream(frameRate?)`: 一个 `CanvasCaptureMediaStreamTrack` (`canvas`、`requestFrame()`), 来源是合成的 (没有设备, 不经
    原生). 画布每次画了新东西版本号加一 (2D 在 `canvases.writing`、改尺寸; WebGL 在 present 出了新帧时; WebGPU 在 present 等着的上下文),
    2D 的版本在 `flush` 里按每个画过的上下文加一 (不是每条命令), 页面每个任务结束和每帧末尾 (`collectCanvasFrames`) 看版本变了才出一帧 `VideoFrame`
    (构造帧或交给录制器时出的异常按未捕获异常报, 不打断任务末尾的其余步骤), 所以静止的画布只出一帧 (和 Chrome 一样);
    `frameRate` 给了就按它限 (间隔留 0.8 倍的余量, rAF 节奏的抖动不丢帧), 0 只在 `requestFrame()` 后出. 帧只交给订阅了的录制器, 没人要时不读像素.
    `getSettings()` 的宽高跟着画布. 每个画布捕获还登记一个合成的视频来源 (`natives.audio.videoSource`), 所以 `<video srcObject>` 像播摄像头一样播它:
    只在有媒体元素播着时才订阅帧, 经 `pushFrame` 把 RGBA 推给这个来源 (订阅时先推一帧当前画面), 不播了就退订. 还没有: `HTMLMediaElement.captureStream()`;
    `drawImage(video)` 对实时流 (摄像头和画布流都是) 画不出像素.
- **MediaRecorder** (acde-dom `src/media/recorder/`): 在我们自己的 `VideoEncoder` / `AudioEncoder` 上, 自己写封装 (`track.ts` 的 `Muxer`:
  `fragment(tracks, runs)` 收一段样本, `take(final)` 交出字节; 录制器只管切段和时间线). 分片 MP4 (`mp4.ts`: ftyp + moov
  (每轨一个 trak, mvex/trex), 之后每段 moof + mdat; 视频时间刻度微秒, 音频按采样率; AAC 写 `esds` 和跳过编码器 priming 的 `elst`, Opus 写 `dOps`). priming 由后端报 (`Encoded::priming`, 原生事件的 `priming`, 只在第一块上;
  `AudioEncoder` 记在模块内的 WeakMap 里, 录制器经 `encoderPriming` 取, 不是标准对象上的成员): AudioToolbox 取 `kAudioConverterPrimeInfo` 的
  leadingFrames (AAC 2112、Opus 312); GStreamer 先看第一包的 `GstAudioClippingMeta` (`opusenc` 报 312), 再看 `GstAudioEncoder` 的 lookahead,
  都没有时查测过的表 (`avenc_aac` 1024: 它两样都不报). `tests/media_codec.rs` 在两个平台上把报的数和解回来量出的延迟对上.
  - WebM (`webm.ts`, 自己写的 EBML, 不用 `webmmux`: 和 MP4 共用录制器的切段、时间线和编码器, 两个平台一样, 不依赖装了哪些 GStreamer 插件):
    TimecodeScale 1 ms, 视频轨 1 (`V_VP8` / `V_VP9`, Colour 照编码器 `decoderConfig.colorSpace` 写, 现在是 BT.709、有限范围、sRGB 传输), 音频轨
    (`A_OPUS`, CodecPrivate 是编码器给的 OpusHead, CodecDelay = pre-skip 换成纳秒, SeekPreRoll 80 ms), 两轨的 SimpleBlock 按时间交错. 每个视频
    关键帧开一个 Cluster, 块离 Cluster 时间超过 32767 ms 也开新的. 一次交出整段 (没有 timeslice、没有 `requestData()`) 时是完整文件: Segment 和
    Cluster 都有长度, Info 有 Duration, SeekHead (Info、Tracks、第一个 Cluster、Cues), Cues 指向每个有视频关键帧的 Cluster (纯音频时每个 Cluster).
    分块交出时和 Chrome 一样是直播形式: Segment / Cluster 长度未知, 没有 Duration / SeekHead / Cues, 第一块是 EBML 头 + Info + Tracks + Cluster,
    之后每块接着是 Cluster; 交出过的 Cluster 不再留着.
  - 和 Chrome 录的比 (同一个页, Chrome 158): EBML 头、Segment 的元素和顺序一样. 不同处: Chrome 在 SeekHead 后留 Void (原地回写用), Duration 是
    float32 (我们 float64); Chrome 给画布视频声明 alpha (MaxBlockAdditionID、AlphaMode, 视频块是带 BlockAdditions 的 BlockGroup), 我们不编 alpha,
    都是 SimpleBlock; Chrome 的 Colour Range 是 2 (全范围, 来自画布的 RGB 帧), 我们写编码器真正输出的有限范围 (1); Chrome 的 OpusHead pre-skip 是 0,
    没有 CodecDelay / SeekPreRoll, 我们写真实的 312 和 CodecDelay (ffmpeg、Chrome、GStreamer 都按它丢掉 priming, 起点 -6.5 ms); Chrome 的 Opus 包
    60 ms, 我们 20 ms; Chrome 整段录制只有一个 Cluster (关键帧少), 我们每秒一个关键帧所以每秒一个 Cluster.
  - `isTypeSupported` 认 `video/mp4` / `audio/mp4` (codecs `avc1[.xxxxxx]`、`mp4a.40.2`、`opus`) 和 `video/webm` / `audio/webm` (codecs `vp8`、
    `vp9` / `vp09.*`、`opus`; WebM 里不放 H.264 / AAC, MP4 里不放 VP8 / VP9, 和 Chrome 不同: Chrome 对 `video/webm;codecs=h264` 和
    `video/x-matroska` 也答 true), 并且要这台机器的 `natives.codecs` 真的能编 (问编码器时 VP9 的 level 按尺寸挑, 没有编码器的系统一律 false, 构造和
    `start()` 抛 NotSupportedError). 不给 mimeType 时在这台机器编得了的容器里挑这个运行时自己放得了的 (`dom/media.ts` 的 `playableType`, 和
    `canPlayType` 同一个判断: 有视频看 `<video>`, 纯音频看 `<audio>`), WebM 在前 (Chrome 的默认); 都放不了就取第一个编得了的. 结果: macOS
    (VideoToolbox 没有 VP8 / VP9 编码器, AVFoundation 放不了 WebM; 用户 11-26 定的平台差异) 出 `video/mp4;codecs=avc1,mp4a.40.2` 和纯音频
    `audio/mp4;codecs=mp4a.40.2`; Linux 有视频时出 `video/webm;codecs=vp8,opus` (和 Chrome 一样), 纯音频有 AAC 编码器时出 `audio/mp4` (Linux 的
    `<audio>` 不走 GStreamer, 放不了 WebM / Opus), 只有 base + good 时出 `audio/webm;codecs=opus` (这时只有 `<video>` 放得了). 录完马上用同一种元素
    回放这一点在两个平台的运行时里都验过. `mimeType` 在 `start` 事件时才补上 codecs (和 Chrome 一样).
  - 视频: 画布轨道直接拿捕获的帧; 别的视频轨道 (摄像头) 按轨道帧率的两倍轮询 `natives.capture.frame(source, seen)`, 有新帧就做成 RGBA 的
    `VideoFrame` 交给同一个编码器 (每帧的 RGBA 要过一次 V8, 1080p 30 fps 约 240 MB/s; 以后可以改成原生直接编码). 读不到帧的视频轨道
    `start()` 抛 NotSupportedError. 开发模式 (standalone) 不给 camera 授权, 所以摄像头录制只有 JS 单元测试 (假的 capture 原生) 覆盖. 第一帧决定尺寸 (奇数加一成偶数, 帧缩放到这个尺寸, 不是裁切), level 按尺寸挑最小的 Baseline
    (`avc1.42E0xx`); 关键帧默认每秒一个 (Chrome 约 0.6 秒), `videoKeyFrameIntervalDuration` / `Count` 照用, 两个都给抛 NotSupportedError;
    编码队列超过 2 帧就丢帧. 每个关键帧开一段新分片, 分片里最后一帧的时长用下一帧补上, 停止时最后一帧延到停止时刻.
  - 音频: 每 20 ms 从来源的 Tap 拉一次 (48 kHz 立体声) 交给 AAC (或 Opus) 编码器. 测过的来源是 `MediaStreamAudioDestinationNode`; 麦克风轨道走同一条
    Tap 路, 但还没在真机上录过. 时间线按真实时间对齐: 拉到的样本比流逝的时间落后超过 50 ms
    (上下文刚开始是 suspended、中途挂起) 就先补静音. 实测画面闪白和同时的咔哒声在录出的文件里相差 0-40 ms (视频略晚, 画布帧在任务末尾才取).
  - 事件和时间: `start` / `dataavailable` (`BlobEvent`, `timecode` 从开始算, 默认 NaN) / `stop` / `pause` / `resume` / `error` (`ErrorEvent`,
    轨道集合变了是 InvalidModificationError, 在任务里检查, 同步 `stop()` 掉的不报); 所有轨道结束后在下一个任务里停. `start(timeslice)` 按时把已有的样本
    切成分片交出 (第一块是初始化段), `start(0)` 当最小间隔 (10 ms); 暂停的时间从时间线里去掉.
  - 还不一样: Chrome 在 `start` 时就写好容器头, 所以刚开始的 `requestData()` 有数据; 我们的 moov / Tracks 要等编码器给出 avcC / ASC / OpusHead,
    那时是空块.
  - 编码器出错时录制器报 `error` 后照样收尾 (已关掉的编码器不再喂最后一段声音), `dataavailable` 和 `stop` 都会来.
  - Linux: 有 `x264enc` 和 `avenc_aac` (或只录 Opus) 时同一个 MP4 录制器在 Linux 上也能用. 和 Chrome 录的比 (同一个 rec 页): 盒子的结构一样
    (ftyp、moov (mvhd、两个 trak、mvex 两个 trex)、每段 moof (两个 traf) + mdat); 不同处是我们的视频时间刻度是微秒 (Chrome 30000), AAC 轨多一个
    `edts`/`elst` (Chrome 不写). 按插件答: 只有 base (加 GStreamer 核心元素) 时只有 `audio/webm` (和 `audio/mp4;codecs=opus`); base + good 时
    `video/webm` (VP8 / VP9) 和 `audio/webm`, 没有 MP4 视频; 全套插件时都有.
  - WebM 的验证 (容器里的 Linux 运行时): 全套插件和 base + good 录的文件 ffprobe / ffmpeg 解码、GStreamer `playbin3` 解码都通过; 全套插件录的在
    Chrome 里整段播放到结束、seek、`decodeAudioData`、MSE `appendBuffer` (4 KB 一块) 都通过, 包括分块录的直播形式; ffmpeg 对 Opus 轨报一次
    "Error parsing Opus packet header", Chrome 自己录的文件也一样 (ffmpeg 的问题, 解码完整). CodecDelay 在 ffmpeg 和 Chrome 里量过 (音频从 -6.5 ms
    开始), GStreamer 只验了能解. 闪白 + 咔哒的 WebM 录制音画差三次 -21 / -47 / -54 ms (MP4 -32 到 -42 ms, 画布帧在任务末尾才取). macOS 上
    `audio/webm;codecs=opus` 录出的文件 Chrome、ffmpeg 都能放; macOS 自己 (AVFoundation) 放不了 WebM, 见上面播放一节.
  - 验证: WPT `mediacapture-record` (非 https 的) 加 `mediacapture-fromelement`、`the-mediastreamaudiodestinationnode-interface` 在 Mac 上 598 / 669;
    录出的文件 ffmpeg 解码无错: 2D / WebGL / WebGL2 / WebGPU 画布 (真实颜色)、MP4 里的 Opus、纯音频 `audio/mp4`、321x241 和 2560x1440、
    暂停一秒 (文件 2.0 s, 画面和声音都没有空洞)、300 ms 一块的 7 块拼起来; 目标节点的轨道进另一个上下文的分析器 (RMS 0.70) 和 `<audio srcObject>` 都有声.
- **摄像头和麦克风** (`getUserMedia`; src/media `capture/`, src/host `capture.rs` / `audio/live.rs`, acde-dom `src/media/stream.ts`):
  - 权限: 清单 `capabilities` 写了 `camera` / `microphone` 的应用才拿得到 (Broker `#grants` → web 的 grant →
    `natives.capture` 只装给有的 web, 桌面两个都有); 没写的: `getUserMedia` `NotAllowedError`、`enumerateDevices` 不列这一类、
    `navigator.permissions.query` 是 `denied`. 写了的第三方应用还要用户批准 (见 `docs/agents/runtime/webs.md`「批准」), **标准接口照浏览器的样子带出这一步**
    (`broker/access/approval/permits.ts` `Permits.capture(native, access)`, web 起来时包在 `natives.capture` 外面; acde-dom 只认
    `CaptureNative` 上两个可选成员 `request(kind)` / `onPermission(cb)`, 不知道批准是什么):
    - `navigator.permissions.query({name: 'camera'})`: 批准了 → 系统的状态 (`granted` / `prompt` / `denied`); 还没问或正在问 (`not-asked` /
      `asking`) → `prompt`; 被拒、撤销、平台没有这项能力 (`WebInit.tier.capabilities` 里是 `unsupported`) → `denied`. 批准状态一变
      (`Permits.set`, 不管是 `getUserMedia`、`acde:capabilities` `request()` 还是桌面 / `acdev allow` / `revoke` 引起的) `PermissionStatus` 发 `change`.
    - `getUserMedia`: 先照旧选设备和模式 (`denied` 当场 `NotAllowedError`; 选不出来 `NotFoundError` / `OverconstrainedError`, 都不问人), 选好后对要的每一类
      调 `request`: 状态是 `prompt` 时经 rpc `capabilities.request` 弹批准提示 (和 `acde:capabilities` `request()` 同一个, `reason: 'request'`, 已经在问的并进去),
      答应了才开设备, 拒绝 (或问不成) 是 `NotAllowedError: Permission denied`, 不开设备. 音频和视频都要时先问 `microphone` 再问 `camera`, 一个一个来,
      前一个被拒就不问后一个. 必需的 `camera` / `microphone` 启动前已经问过, 到这里是 `granted`, 不再问.
    - `enumerateDevices`: 没批准的一类只给一个空 id / 空 label 的条目 (和系统没答应时一样, `Permits.#listed`); `getUserMedia` 内部选设备时看得到全部.
    - 没批准时 `open` 被拒 (撤销之后的 `applyConstraints` 重开设备会走到): 错误消息以 `NotAllowedError: ` 开头 (页面得到 `NotAllowedError`), 仍带
      `code` / `capability`.
    - 还没有: 撤销之后已经在用的轨道不会 `ended` (它开着的设备照常出数据), 只是不能再开新的.
    批准之后还有系统的询问: macOS TCC (`AVCaptureDevice requestAccess`, 第一次 `getUserMedia`
    时弹; 运行时程序的 `__TEXT,__info_plist` 段带 `NSCameraUsageDescription` / `NSMicrophoneUsageDescription`, 见 src/host
    `build.rs`; 从终端起时 TCC 记在终端名下); Linux 本机程序直接读 PipeWire / V4L2, 没有系统询问. acdev 自己不画询问框 (批准提示由桌面或 `acdev allow` 答).
    `navigator.permissions` 是真的 `Permissions` / `PermissionStatus`.
  - 设备 (`acde_media::capture`): Linux 用 GStreamer `DeviceMonitor` (`Audio/Source`、`Video/Source`, PipeWire / V4L2 提供者, 去掉
    输出的 monitor), 打开用设备自己的元素 (`create_element`), 摄像头按选中的模式 (设备 caps 和宽高帧率的交集) 解成 RGBA, 麦克风转成
    48 kHz 立体声 f32; macOS 用 `AVCaptureDeviceDiscoverySession` 和 `AVCaptureSession` (视频 BGRA → RGBA, 音频 LPCM f32), 会话在自己的
    线程里开关, 每 250 ms 看设备还连着没有. 摄像头只留最新一帧 (带序号), 麦克风写进 2 秒的环, 每个读者 (`Tap`) 从它创建时开始读, 落后太多跳到
    最近. 设备没了 / 出错 (`on_end`) → 这个设备的轨道都 `ended`. `deviceId` / `groupId` 是按应用加盐的散列, 跨应用对不上.
  - 页面 (`stream.ts`): `getUserMedia` 照标准的 SelectSettings 选设备和模式 (必需的 exact / min / max 过滤, `advanced` 依次收窄, ideal 按
    fitness distance 取最小), 都不行 `OverconstrainedError` (带 `constraint`); 选好后才问系统, 再开. 支持的约束: deviceId、groupId、
    facingMode、resizeMode (只有 `none`: 不缩放, 只给设备原生的模式)、width、height、aspectRatio、frameRate、sampleRate (48000)、
    sampleSize (32)、channelCount、echoCancellation / autoGainControl / noiseSuppression (只有 false: 不做处理). 同一设备的轨道
    (clone) 共用一个打开的源, 最后一个 `stop()` 才关; `applyConstraints` 要换模式时重开设备, 只换这个轨道. `enumerateDevices` 返回
    `InputDeviceInfo` (`getCapabilities`), 系统还没答应的一类只给一个空 id / 空 label 的条目 (标准的隐私规则).
  - 播放: `video.srcObject = stream` (`audio` 元素只放声音) → `openStream`: 画面每个动画帧取摄像头的最新一帧 (和 `<video>` 文件一样进
    `GpuImage`), 声音是混音器里的 `LiveSound` (没有声音轨时只走时钟, `currentTime` 照样走); 时长 `Infinity`, 不能 seek, `currentSrc` 是
    空串; 轨道 `enabled = false`: 画面黑、声音静; 轨道结束 / 换源时重开, 流里没有活的轨道了发 `ended`. Web Audio
    `createMediaStreamSource` (图里的 `Kind::Stream` 节点, 读 id 最小的音频轨, 轨道停用 / 结束时断开). 实时读取保持 20 ms 左右的延迟,
    积压超过 100 ms 就丢掉旧的.
  - 测试: `ACDE_CAPTURE=fake` 换成假设备 (像 Chrome 的 fake media device): 一个麦克风 (440 Hz, 0.25) 和一个摄像头 (320x240 / 640x480 /
    1280x720 @30, 蓝底 `#2080e0` 上一条每秒扫过的白条), 同一 group; `acde_media::capture::fake::unplug` 模拟拔掉. Linux 上没有摄像头时可以
    `gst-launch-1.0 videotestsrc is-live=true ! video/x-raw,format=I420,width=640,height=480,framerate=30/1 ! pipewiresink mode=provide
    "stream-properties=props,media.class=Video/Source,media.role=Camera"` 做一个 PipeWire 摄像头.
  - 还没有: `devicechange` (不监视插拔)、`getDisplayMedia` (录屏)、`MediaRecorder`、`createMediaStreamDestination`、回声消除等处理、
    `resizeMode: crop-and-scale`、轨道的 `mute` / `unmute` (系统暂停时).
- **未捕获的错误** (acde-dom `core/event.ts` 的 `uncaughtError`, 页面 (`index.ts` 的 `reportError`) 和 worker 共用): 没人接的异常和
  `reportError()` 在全局上发可取消的 `ErrorEvent`, `message` 照 Chrome 是 `Uncaught <name>: <message>` (不是 Error 的值是 `Uncaught <值>`),
  `error` 是抛出的值. 位置取异常 `stack` 里第一个带脚本地址 (`http(s):`、`blob:`、`data:`、`file:`) 的帧: 地址到行列号前不含空白为止
  (带括号的 `data:` 地址也认得), 运行时自己的帧 (`acde-runtime:`) 跳过, 所以 DOM 方法抛的错指向调用它的那行; 没有 `stack` 时用引擎给的位置
  (V8 上逃回原生任务的异常经 `setReporter` 的第三个参数带来), 再没有就是页面地址、`0`、`0`. 内联脚本的位置见上面「脚本」.
  缺口: 抛出的不是 Error 对象 (`throw 1`、`throw "x"`) 时没有 `stack`, 监听函数、定时器回调里的这种异常由 acde-dom 的 JS 接住
  (`core/event.ts` 的派发、`core/host.ts` 的 `guarded`) 再上报, 接住之后两个引擎都拿不到它的抛出位置 (V8 只在原生 `TryCatch` 的
  `v8::Message` 里有, j8 的嵌入接口没有), `lineno`、`colno` 是 0; 浏览器能给出这个位置.
- **Web Worker** (专用 worker; src/host `worker.rs`、`envelope.rs`, acde-dom `core/worker.ts` (页面一侧的 `Worker`) 和 `worker/` (worker 的全局),
  页面胶水 `page/src/webworker.ts` 打成 `acde-runtime:/webworker.js`):
  - 这里写的是 V8 页面; j8 页面上的 worker 在 j8 上跑, 实现和差异见 `docs/agents/runtime/engine/j8.md`「Web Worker」.
  - 每个 worker 一条线程 (`acde-worker`, 8 MiB 栈) 一个 isolate; 名字 `<web>/worker-<n>[:<name>]` 进日志和 `perf::task`. 线程不阻塞页面地
    起: 消息通道先建好 (`rt::Runtime::with_channel`), 脚本还没到时发的消息在 worker 里排着, 脚本跑完 (模块是开始求值后) 再按顺序派发.
  - 顶层脚本由页面取 (`scriptSource`: 应用的文件、`blob:`、`data:`、后端), 只许同源、`blob:`、`data:` (别的 `SecurityError`); 取不到时 `Worker` 上发
    普通的 `error` 事件, worker 结束. `type: 'module'` 的静态 `import` 在 worker 里经 `WebLoader` 读应用文件 (worker 带着页面的资源目录);
    `blob:` / `data:` 的模块脚本照样要 JavaScript MIME 类型.
  - worker 的全局是 `DedicatedWorkerGlobalScope` (`self`、`name`、`location` (`WorkerLocation`)、`navigator` (`WorkerNavigator`, 取页面的
    userAgent、语言、核数)、`postMessage`、`close`、`importScripts`、`onmessage` / `onerror` …), 加核心接口 (定时器、console、URL、编码、
    `structuredClone`、Blob、事件、`ImageData`、`OffscreenCanvas` (2D 和 WebGL) 与 `ImageBitmap`、WebGL 接口、几何接口、`requestAnimationFrame`, 见
    `docs/agents/graphics/render.md`) 和网络 (`fetch`、XHR、WebSocket、EventSource、流; 应用文件和后端都通, 后端用页面的配置).
    `ImageData` 在 acde-dom `core/imagedata/` (页面和 worker 共用一份, 连同它的结构化克隆), 所以 jSquash 这类在 worker 里解码图片的库能用, 也能经 `postMessage` 来回传.
  - 消息走 v8 的 ValueSerializer (`Envelope`): `postMessage` 当场序列化, 转移列表先整体检查 (重复、已分离、不可分离如 wasm 内存、不能转移的
    类型都是 `DataCloneError`, 这时什么都不分离), 写完才分离; 转移的 ArrayBuffer 把 backing store 原样交给对方 isolate, 不复制 (发送方的
    isolate 没了也照样能读). 反序列化失败发 `messageerror`.
  - `importScripts` 同步地取、跑脚本: 应用的文件、`blob:`、`data:` 当场读; 后端的经 `exchangeSync` (acde-dom `core/net`) 走和 `fetch` 同一套交换
    (重定向、cookie、CORS), 只是每个后端请求用阻塞的 `backend.requestSync` (src/host `backend.rs`): 请求照样在运行时的执行线程上跑, worker 的线程
    等它的事件到 `end` / `error`, 每 20 ms 看一次 worker 是不是在停, 在停就放弃这个请求 (`terminate_execution` 打断不了原生的等待), 所以页面没了、
    `terminate()` 时卡在一个不回应的后端上的 worker 也照样结束. 页面的线程调 `requestSync` 抛错 (只有 worker 能阻塞). 状态码不是 2xx 时抛
    `NetworkError`; 跑脚本时用重定向后的地址. 别的源的脚本 (CDN 上的库) 也照样取来跑, 不要 CORS, 同 Chrome. WPT 的 `.any.worker.html` 变体都由后端 (wptserve) 给, 靠这条才能在第一行 `importScripts` 里取到脚本.
  - 错误: worker 里没捕获的异常先在 worker 的全局上发可取消的 `ErrorEvent` (见下面「未捕获的错误」), 没取消就到页面的 `Worker` 上再发一次
    (`message`、`filename`、`lineno`、`colno`), 还没取消就按页面的未捕获错误报告; 找不到位置时 `filename` 是 worker 的地址.
    未处理的 rejection 在 worker 里发 `unhandledrejection`, 不转给页面.
  - `terminate()` 立刻停 (正在跑的 JS, 包括 wasm 死循环, 用 `terminate_execution` 打断), 之后的消息丢掉; `close()` 让当前任务跑完, 已排队的
    任务和定时器都不再跑 (`rt` 的循环在 `exit` 后不再取任务). 页面没了时它的 worker 都停. `Worker` 对象在 worker 结束前由页面一侧持有, 不会因为
    没人引用被回收.
  - 限制: worker 和 iframe 共用应用的位子 (`src/host/family.rs`, 见下面 iframe 的「限制」): 一个应用所有窗口、所有层的 frame 和 worker
    同时最多 64 个, 多出来的 worker 排队, 应用里任何一个 frame 或 worker 的线程结束了才起 (Firefox 也是排队; 等位子的 realm 由让出位子的线程
    叫醒, 不轮询); 页面和它的 worker 之间在路上 (发出还没送达)
    的消息合计最多 1 GiB, 超了 `postMessage` 抛 `DataCloneError` (和 Chrome 序列化内存不够时一样). 页面有堆上限 (`heapMb`) 时, 堆跟着位子走:
    每个位子带一份起步的堆 (worker 16 MB, frame 24 MB: 空白 frame 在 j8 上起来就要 17 MB 多, 空 worker 约 5 MB; 不超过 `heapMb`), 不占共用的;
    堆快满时 (j8 的堆上限回调, `HeapShare::grow`) 再从应用的 frame 和 worker 共用的一份 `8 × heapMb` 里领当前的一半 (至少 8 MB), 单个 realm 不超过
    `heapMb`, 领不到就只停这一个 (worker 报 `memory`), 结束时还回去. 所以一个应用的 frame 和 worker 的 JS 堆合计最多 `64 × 24 MB + 8 × heapMb`
    (默认 3.5 GB, 每个 frame 堆约 50 MB 时能有三十来个; 以前每个 frame 各有 `heapMb`、每个 realm 的 worker 又各有一份 `heapMb`, 没有总数), 每个窗口的页面另有自己的 `heapMb`.
    页面、frame 和 worker 的 `ArrayBuffer`、`SharedArrayBuffer` 和 wasm 内存的字节也从这一份里领 (j8 的 buffer 空间回调, `HeapShare::room`, 每次至少 4 MiB), 收集后用不上的还回去;
    堆长出来的那部分要到 realm 结束才还. 共用的不够时 (`Pool::take_or_reclaim`), 先请同一份里别的 realm 做一次完整收集 (j8 的 `Reclaimer`:
    正在跑的在下一个安全点做, 闲着的事件循环被叫醒做), 它们收完把 buffer 用不上的空间全还回来再回话; 问的这个最多等 1 秒, 等到够了就领, 没等到
    照旧拒绝. 同时只有一轮在问, 自己也在等的 realm 不问它, 上一轮没按时回话的也不再问, 等它回了话再问. 问完还不够、又没有谁在结束时,
    在等的里面最新的那个让步: 要的是堆就停下它 (日志 `went over the app's shared heap (… MB heap, … of … MB shared left)`), 要的是 buffer
    空间就 `RangeError`; 别的继续等停下的那个结束、还回来 (每还回一次再等 1 秒), 所以 frame 一起超出时是从最新的起一个一个停, 前面的能长到共用的用完
    (以前是一起停). 问的 realm 被叫停时马上不等. 页面自己的
    `new ArrayBuffer` / `new Uint8Array(n)` 被拒时 j8 先就地收集一次再要 (只在解释器直接调的构造函数里; JIT 代码和宿主调的照旧拒绝),
    所以丢掉大 buffer 后紧接着的那个也能建. worker 线程的 CPU (包括已经结束的) 算进这个 web 的 `cpuMs`.
  - 对 Chrome: 同一页测试 (早到的消息、`name` / `location` / `navigator`、worker 里 `fetch` 和 `importScripts`、Float32Array 转移 300 次来回、错误
    事件、`close`、模块 worker、`blob:` worker 里跑 wasm、`terminate` 打断死循环、各种拒绝) 结果一致; 256 KB 转移来回一次 0.016 ms (Chrome 0.017).
  - 还没有: 把 `MessagePort` 转给 worker (抛 `DataCloneError`)、`SharedArrayBuffer`、克隆 `WebAssembly.Module`、worker 里的
    WebGPU / IndexedDB / Cache API / cookie、`OffscreenCanvas` 的 `webgpu` 和 `bitmaprenderer` 上下文、嵌套 worker、`importScripts` 页面建的 `blob:` URL
    (`NetworkError`)、worker 里的同步 XHR; DevTools 看不到 worker (没有 worker 目标, Network 面板不记它的请求), dev 的 console 记录不含 worker 的输出.
- **iframe** (src/host `iframe/`, acde-dom `dom/iframe/`, 页面胶水 `page/src/iframe/`):
  - 每个连进文档的 `<iframe>` 一个子文档, 跑在父页面起的自己的线程上 (V8 `acde-frame`, 8 MiB 栈; j8 构建里是 j8 页面线程), 自己的 isolate、
    事件循环和渲染文档; 名字 `<web>/iframe-<n>` 进日志. 元素连进文档 (插入或解析出来) 时 `iframes.open(元素, {url, srcdoc})` 起, 断开时 `close` 停,
    父页面结束时全部停. 最多嵌套 8 层, 再深的不加载 (日志里记一条).
  - 限制 (`src/host/family.rs`): 位子按应用算, 不按文档: `Family` 以页面的存储分区 (和 crypto 的封装分区同一个, 没有时用窗口名) 为键登记在进程里,
    应用的各个窗口、重新加载后的页面、各层 frame 和它们的 worker 都在同一个 `Family` 里. 同时最多 64 个 frame 加 worker (`SEATS`), 多出的
    `<iframe>` 不加载、记一条 (frame 的堆见上面 worker 的「限制」). 位子 (`Seat`) 跟着 frame / worker 的线程走: 线程做完所有事 (isolate 和它带的线程都已结束) 最后才放下, 所以
    移走、重新加载、卡在正则里停不下来的 frame 都一直占着位子, 直到线程真的结束; `location.reload()` 不清零 (旧页面留下的线程还在跑, 新页面
    就少这么多位子). 一个 frame 或 worker 连同它带的线程约 20 个线程 (macOS 调试构建量的: frame 约 80 MB, worker 约 28 MB RSS),
    所以一个应用最多约 1300 个线程, 不随 frame 数增长.
  - 停: 页面、frame、worker 各有一个 `Branch`, 挂在起它的 realm 的 `Branch` 下. 移走 frame (`Running` 的 drop)、页面结束、`terminateWeb`
    时由父亲这一侧一次把整棵子树都叫停 (每个 realm 的停止标志、isolate 的 terminate、关邮箱), 不靠被停的 frame 自己去停它的孩子
    (它可能卡在停不下来的地方). 在已经叫停的枝上新起的 realm 一挂上就被叫停.
  - 子文档和父页面用同一个页面胶水 (`worker.ts` 的入口按 `init.kind` 分到 `bootFrame`), 它的 `Platform` 是 `iframe/window.rs` 的 `Embedding`:
    认领到的窗口不是宿主窗口, 尺寸是 `<iframe>` 内容盒的大小 (CSS 像素取整, 缩放同父页面), 事件从一个 `Inbox` 来.
  - 源和来源都在 Rust 定 (`iframe/document.rs`, 子文档的源在 `src/host/origin.rs` 的 realm 里): 父页面只给 `url`、`srcdoc`、自己要的
    `sandbox` 和外观; `sandbox` 和父页面的取交集. 子页面在建文档之前 `iframes.document()` 问 Rust 要文档: `srcdoc` 和 `about:blank` 继承
    发起者的源, `data:` 是不透明源, 同源的 `blob:` 照它的源, 应用自己的页面 (`http://acde.local`、应用的标准 scheme) 只有应用自己的文档
    (应用的源, 或应用给的不透明文档: realm 的 `from_app`, 见 `backend.md`「应用给的不透明文档」) 能嵌: `http://acde.local` 的文件由 Rust 按发起者
    的权限从父页面的包目录读出交给子页面 (不带斜杠的目录跟到带斜杠的首页, 地址是落到的那个), 包里没有的 (后端渲染的页) 同源时子页面照旧问
    后端, 不透明的子文档不问后端, 是错误页; `http(s)` 由 Rust 以导航方式 `fetch` (发起者的源、跟重定向), 源是最后落到的地址的源; 没有
    `allow-same-origin` 一律不透明. 只有应用自己的源的子文档拿到应用的资源目录 (能读); 应用给的不透明子文档只拿到包目录, 页面读不到, 它的
    no-cors 子资源 (`<script src>`、`<img>`、样式表) 由 Rust 当跨源请求答、封存交出, CORS 读失败. 取不到时子文档是一页说明原因的错误页, 源不透明.
    `http(s)` 文档的响应拒绝这次嵌入时也是错误页 (`iframe/framing.rs`, 在 `fetched` 收到最终响应时查, 断开连接): 有强制的 CSP `frame-ancestors` 时
    照 CSP3 只看它 (每条策略、每一层祖先都要对上; 祖先的源是 Rust realm 记录里的, `link.rs` 的 `ancestors` 从父页面一路往上收, 不信 JS; 不透明的祖先
    什么都对不上; IP 字面量照规范对不上 host-source), 否则照 HTML 查 `X-Frame-Options` (`DENY`; `SAMEORIGIN` 要每一层祖先都和落到的地址同源;
    几个值里有认识的就算矛盾而拒绝). `Report-Only` 不管. 包里的文件、后端渲染的页、`data:`、`blob:` 和 `srcdoc` 不经这一步 (Rust 看不到响应头).
    子文档没有 `sys`, 也不注入 `acde:` 模块, 到不了应用的后端; 它的子资源和 `fetch` 经运行时的网络传输 (`bootFrame` 装上,
    没有后端端口), 能到哪由它在 Rust 的源的取用策略定 (见 `backend.md`); 主题、语言、`navigator` 取父页面启动时的值. 发起者是父页面, 子页面自己导航时是它
    (见下面「导航」).
  - 画面: 子文档出的帧由父文档的 render 取走, 画在 `<iframe>` 的内容盒里; `requestAnimationFrame` 和 CSS 动画跟父页面的帧走, `<iframe>`
    内容盒变了时子页面收到 `resize` (见 `docs/agents/graphics/render.md`「嵌套文档」).
  - 输入: 父页面的页面胶水 (`page/src/iframe/input.ts` 的 `FrameInput`, `Host` 每批事件先过它) 把落在 `<iframe>` 上的指针事件 (移动、按下、
    抬起、滚轮) 交给 `iframes.input`, 投进子页面的 `Inbox`, 父页面不再派发. Rust 只转这个窗口真收到的输入: 每次 `pump` 把收到的指针和按键
    事件记下 (`iframe/mod.rs` `pumped`), 转来的要和其中一个的类型、按钮、键对上, 每个只转一次, 下一次 `pump` 后作废; 坐标用 Rust 记下的
    (除以页面缩放, 按父文档的排版换成内容盒里的, 含 CSS 变换), 按下和滚轮落在内容盒外的不转. `pointerleave`、`activate`、`deactivate` 照转; 在子文档里按下后
    抬起之前的事件都给它 (隐式捕获). 指针移进 `<iframe>` 时父页面收到一次离开, 移出时子页面收到 `pointerleave`. 按下时父页面把焦点给 `<iframe>` 元素.
    键盘不经父页面: 焦点在哪个子框架由 Rust 记 (`iframe/mod.rs` `route`, 在 `pump` 里、`activation::note` 之前): 窗口收到的按下由 Rust 按父文档的排版
    命中测试 (除以页面缩放), 落在哪个 `<iframe>` 上焦点就给它的子框架, 落在别处就回到父页面; 子框架有焦点时 `keydown` / `keyup` 和输入法的
    `imecommit` / `imepreedit` / `imedelete` 由 Rust 直接投进它的 `Inbox`, 父页面的胶水看不到也改不了去向 (父页面只因此得到普通的用户激活, 不得粘贴);
    嵌套的子框架在自己的 `pump` 里再分一次. `iframes.input` 不再收按键. 父页面转来的 `activate` / `deactivate` (DOM 焦点移到或移出 `<iframe>`,
    如 `iframe.focus()`、`input.focus()`) 照浏览器的规矩移焦点: 父页面可以把焦点拿回来, 但焦点在子框架里时读不到按键; 窗口退到后台时的
    `deactivate` 不移焦点. 子框架关掉焦点回父页面, 同一个 `<iframe>` 换了文档时给新文档. 焦点换了时 Rust 和胶水都放掉记着的修饰键. 子页面起来时不活动; `<iframe>` 是活动窗口里的焦点时子页面收到 `activate`, 否则
    `deactivate` (acde-dom `dom/focus.ts` 的 `activeHooks`), 所以子页面的 `focus` / `blur` 事件和 `document.hasFocus()` 跟着走. 悬停、光标和滚动在渲染一层
    转给子文档, 见 `docs/agents/graphics/render.md`「嵌套文档」.
  - 父子之间 (src/host `iframe/link.rs`, acde-dom `dom/iframe/remote.ts`): `iframe.contentWindow` 和子页面的 `window.parent` / `top` 是
    `RemoteWindow` (只有跨源 `WindowProxy` 那几样: `postMessage`、`focus`、`blur`、`closed`、`window` / `self` / `frames`、`parent` / `top`、`length`).
    `postMessage(消息, targetOrigin 或 {targetOrigin})` 当场用宿主的结构化克隆 (`host.serialize`) 写成字节, 连同 `targetOrigin` 交给 Rust
    (父到子经 `iframes.post`, 子到父经 `iframes.postParent`): Rust 写上发送方 realm 的源, 目标的源和 `targetOrigin` 不符 (`/` 是发送方自己的源,
    `*` 不限) 就丢掉 (`iframe/link.rs`); 子页面 `onParent` 之前到的先排着, 开始收时按它那时的源再查. 对方在全局上发 `message` (`origin` 是
    Rust 写的发送方的源, `source` 是对方的 `RemoteWindow`), 读不回来发 `messageerror`. 子文档的 `load` 事件之后父页面的 `<iframe>` 上发 `load`.
  - 导航: 连着的 `<iframe>` 改了 `src` / `srcdoc` 就换子文档 (旧线程停掉, 同一个 `<iframe>` 起新的, `contentWindow` 还是那个对象). 子页面自己导航
    (`location` 赋值、`reload()`、链接) 交给父页面 (`postParent('navigate')`), 父页面照新地址给这个 `<iframe>` 换子文档 (`src` 属性不变),
    新文档加载完同样发 `load`; 链接和 `window.open` 要开新窗口 (`target` 是 `_blank` 这类) 交给父页面 (`postParent('open')`), 父页面照「新窗口」以 noopener 开.
    链接和表单的 `target` 是 `_parent` / `_top` 时 (acde-dom `dom/targets.ts` `chooseNavigable`) 交给父页面 (`postParent('parent' / 'top')`), 父页面导航它自己,
    `top` 而父页面也在框架里时再往上交; 子页面知道父页面是不是也在框架里 (Rust 定的 `FrameInit.inFrame` → `env.parent`).
    `navigate` / `parent` / `top` / `open` 发出时 Rust 先查权限 (`origin.rs` `Authority`): 发送方 realm 的, 再和它的子框架之前交来、还没用掉的
    `parent` / `top` 请求的取最小 (经手的每一层都算); 去应用自己的页面要应用自己的源或应用给的文档 (`from_app`), 去 IP 字面量或 `localhost` 要够得着那个地址空间 (见
    `backend.md`「地址空间」), 不够就不交给父页面. 发送方在 sandbox 里时 Rust 还查它的标志 (`link.rs` `sandbox_lets`): 自己导航总可以, `top` 要
    `allow-top-navigation` (或 `allow-top-navigation-by-user-activation` 加上它自己的用户激活), `parent` 只在父页面就是顶层时按 `top` 算、
    否则不许, `open` 要 `allow-popups`. 子页面自己导航时这份权限记下, 父页面给这个 `<iframe>` 换子文档时按它取文档. 嵌套文档在父文档的 render 里按挂上的先后编号,
    旧子文档摘下时不会摘掉同一个 `<iframe>` 上的新子文档 (`Cmd::Unnest` 带编号).
  - `sandbox` (最小支持, 照开子文档时的属性值, 之后改了下次导航才算): 没有 `allow-scripts` 时子文档不跑脚本 (`<script>` 不执行, `on…` 属性不编译;
    acde-dom 的 `env.scripting`), Rust 也按 realm 的 `sandbox` 拒绝把页面文字变成代码的入口: `runScript`、`runSealed`、`moduleSource` 和
    `acde:` 以外的模块加载 (`j8web/natives.rs` `scripted`、`modules.rs` `load_module`), 所以页面脚本一行也跑不起来, 胶水改不动, 它的其余检查才可信;
    引擎自带的 `Function` / `eval` Rust 拦不住 (j8 没有禁止从字符串生成代码的开关), 只有胶水自己用 (`on…` 属性, 已按 `env.scripting` 跳过),
    没有页面脚本就没人能让它用别的文字. 没有 `allow-modals` 时 `dialog.token` 回 `NotAllowedError` (子文档本来也没有显示对话框的路). `allow-forms` 只由胶水查,
    Rust 不查: 子框架交给父页面的导航只有种类和地址, 表单的 POST 在 `iframe/boot.ts` `followInParent` 就不发, 所以提交表单和脚本给
    `location` 赋值送出的是同一封信; 没有 `allow-scripts` 时胶水改不了, 检查可信, 有 `allow-scripts` 时表单也给不了脚本导航以外的东西.
    子框架以后要是能带请求体导航, `allow-forms` 就得在 Rust 里查. 没有 `allow-same-origin` 时子文档的源是不透明的 `null` (`window.origin`、它发出的 `message` 的 `origin`;
    父页面只有 `targetOrigin` 为 `*` 的消息送得到; `location.origin` 照规范仍是地址的源). 标志在子文档的 `env.sandbox` 里, 链接和表单照
    HTML「allowed by sandboxing to navigate」选目标 (`chooseNavigable`, 不许就打一行日志、什么也不做, 同 Chrome): 没有 `allow-forms` 不提交表单
    (在派 `submit` 之前就停, `submit()` / `requestSubmit()` / 按钮 / 回车都一样); 导航顶层窗口 (`_top`, 父页面是顶层时的 `_parent`) 要
    `allow-top-navigation`, 或者 `allow-top-navigation-by-user-activation` 加上暂时激活; 父页面也在框架里时的 `_parent` 不许 (有 `sandbox` 的框架只能导航
    它自己、它的子框架和顶层窗口); 开新窗口 (`_blank`、没有这个名字的 `<iframe>`) 要 `allow-popups`. 在框架里的页面再开 `<iframe>` 时, 子文档的标志是父页面的限制加上自己的属性 (允许的标志取两边都有的; 自己没有 `sandbox` 属性就照搬父页面的),
    所以限制一路传给更深的子文档. 子页面自己的检查可以被它的脚本绕过,
    所以父页面收到 `parent` / `top` / `open` 时照它给这个 `<iframe>` 定的标志再查一遍, 不信子页面: 有 `sandbox` 的框架要导航不是顶层的父页面一律不许;
    到顶层要 `allow-top-navigation` 或 `…-by-user-activation` (激活不在父页面查: 请求离开子框架前 Rust 的 `sandbox_lets` 已按子框架 realm
    自己的激活查过, 父页面的胶水既改不了它也不该再信子页面); `open` 要 `allow-popups`. 子框架 realm 的用户激活 (`activation.rs`) 只来自 Rust
    投给它的真输入: Rust 在父窗口命中测试落在这个 `<iframe>` 上的按下指针 (父页面转来的按下要和 Rust 找到的框架对上, `iframe/mod.rs` `record` /
    `genuine`), 和焦点在它身上时 Rust 直接投给它的 Escape 以外的按键; 父页面转来的抬起、移动、滚轮不算. Rust 投给它的粘贴键同样给它开
    粘贴会话. 但子框架的剪贴板和全屏命令现在仍到不了宿主 (`FrameWindow::send` 丢掉), 激活只对导航和页面里的判断有用.
  - 还没有: 输入法的提交和预编辑、拖放、指针锁定转给子页面; `postMessage` 的转移列表 (照常克隆, 不分离)、`MessagePort`;
    嵌套两层以上时子页面的 `top` / `parent.parent` 是它的父页面; `frameElement` 是 null; `contentWindow.location`; 子文档的历史 (`history` 只记它自己的, 父页面的后退不经过它)、`beforeunload`; `sandbox` 的其余标志 (指针锁定; 下载: 子文档没有下载的路, 没有 `PageCalls`, 端口不通往启动器)、有 `sandbox` 的框架开的新窗口不带它的限制 (规范要继承, 除非 `allow-popups-to-escape-sandbox`)、不透明源对存储和 `fetch` 的限制; 子文档的图层 (毛玻璃等) 压平成一张图;
    `contentDocument` 一直是 null (同源同步访问不做, 子文档在另一个 isolate); `srcdoc` 和空文档的 `location` 是父页面的地址 (规范是
    `about:srcdoc` / `about:blank`, 基准地址和源继承父页面).
- **MessageChannel / MessagePort** (acde-dom `core/message.ts`): 同一个页面里两端互发, `postMessage` 当场结构化克隆; 没有 `start()` 也没设
  `onmessage` 之前消息在收端排队, `start()` 后按顺序派发. 关闭 (全局行为变化, 照 HTML 规范和 Chrome 123 起的做法): 一端
  `close()` 后, 另一端在下一个任务里收到一次 `close` 事件 (`onclose` 也有), 之后两端互发都静默丢弃; 关的那一端自己不收 `close`, 再关一次什么也不做.
  转移: 端口在 `postMessage` (端口的和 `window` 的) 或 `structuredClone` 的转移列表里时, 收方得到一个新的 `MessagePort` (`MessageEvent.ports` 按转移列表的顺序,
  数据里引用到它的地方也是这个新对象), 它接替原来那个的另一端和还没派发的排队消息; 原来那个作废 (`postMessage` / `start` / `close` 什么也不做, 再转移抛
  `DataCloneError`). 照 HTML 的 StructuredSerializeWithTransfer 的次序: 转移列表的类型和重复先查, 再序列化 (数据里的 getter 先跑、先抛), 最后才查已作废的
  转移对象 (ArrayBuffer、MessagePort、ImageBitmap 等; 序列化途中被别处转走的也算); 交给 Worker 的那条路是一次原生调用, 仍在序列化之前查.
  不在转移列表里却出现在数据里、或者转移自己, 抛 `DataCloneError`; 把收方那一端转出去的消息丢掉 (同规范). 实现: `MessagePort` 是
  `serializable` + `transferable` 的平台对象 (`core/clone.ts`), 写出时登记一个号, 复原时建新端口, 克隆完成后 `handOver` 把对端接过去. 交给 Worker 还不行.
- **启动时交给页面的端口** (运行时一侧见 `docs/agents/runtime/layout.md` 同名一条): 管家要给页面一条通往别处的连接时 (如 Dopame 的
  插件窗口), 页面在 `load` 事件之后的下一个任务里收到一次标准的 `message` 事件 (发在 `window` 上, `data` 由管家给, `ports[0]` 是一个
  `MessagePort`, `source` 为 null). 页面的约定:
  - 监听器要在 `load` 之前挂上 (同步脚本或模块顶层都行); 错过了就收不到, 不会补发, 一次页面加载只给一个端口; 重载后的新页面再给一个新的.
  - 端口照标准用: `start()` 或设 `onmessage` 之前消息排队; `close()` 后对端断开; 对端断开 (或根本没连上) 时端口收到 `close`.
  - 只走 JSON: `postMessage` 的值要是普通 JSON (对象、数组、字符串、有限数、布尔、null), 不是时当场抛 `DataCloneError`
    (`this port carries JSON only (…)`); 编成 JSON 后超过 262144 字节也抛 `DataCloneError` (`message is N bytes, over the 262144-byte limit of this port`).
    收到的消息不是 JSON 或超长时发 `messageerror`, 端口不关.
  - 全局对象上没有任何私有字段, 也没有额外的 `acde:` 模块.
- **User Timing** (acde-dom `core/performance.ts`, 页面和 worker 共用): `performance.mark` / `measure` 照 User Timing 3 换算时刻: 数原样用 (负数是
  `TypeError`), 字符串取最近一个同名的 mark, 没有就是 `SyntaxError` (和浏览器一样). 只在页面 (`installCore` 的 `window`) 上, PerformanceTiming 的属性名
  另算: `navigationStart` 是 0, 已经到了的导航时刻 (下条) 取它的值, 还没到或我们不记的 (取值为 0) 按规范报 `InvalidAccessError`; 这些名字不能拿来 `mark` (`SyntaxError`).
  `measure` 的选项对象照规范校验 (同时给了第三个参数、`start` 和 `end` 都没有、三项都有, 都是 `TypeError`), 结束和开始时刻按规范的先后取.
- **Performance Timeline / Navigation Timing / Paint Timing** (同一文件, 页面另有 `dom/paint.ts`): 条目缓冲区按 `startTime` 排序 (`getEntries*`);
  `PerformanceObserver` 照 Performance Timeline 2: `observe({entryTypes})` 和 `observe({type, buffered})` 二选一 (都没有、混用是 `TypeError`, 换用另一种是
  `InvalidModificationError`), 不支持的类型忽略, `buffered` 交出已有的同类条目, 条目攒着在一个任务里交给回调 (`takeRecords`、`disconnect` 照规范);
  `supportedEntryTypes` 在页面是 mark / measure / navigation / paint, worker 只有 mark / measure. 页面加载 (`dom/page.ts` `loadPage`) 一开始建
  `PerformanceNavigationTiming` (名字是页面 URL, `startTime` 0, `duration` 是 `loadEventEnd`), 加载中依次填 `responseEnd` (拿到页面源码)、`domInteractive`、
  `domContentLoadedEventStart/End`、`domComplete`、`loadEventStart/End`; 网络各段 (DNS、连接、请求) 我们不分, 都是 0, `type` 总是 `navigate`
  (启动器重载页面时没告诉页面, 缺口). 旧的 `performance.timing` / `performance.navigation` 由它换算 (纪元毫秒, 没到的是 0). 每帧提交后 (`frame`
  里 `dom.commit()` 之后) 到记下 `first-contentful-paint` 为止, `markPaints` 看文档有没有画出有内容的东西: 非空白文字 (`textRects` 有面积)、加载好的
  `<img>` / SVG `<image>`、有子节点的 `<svg>`、`<canvas>`、有 poster 或已有帧的 `<video>`、`background-image` 是 `url()` 的元素, 都要有盒子、
  `visibility` 可见、自己和祖先的 `opacity` 不是 0 (跳过 `display: none` 的子树; 每帧最多看 3000 个节点, 没看完下一帧接着看;
  看完而 DOM 没变 (`realm` 的 `version`) 就不再看, 只每 30 帧再看一遍, 因为图片和网页字体加载完不改 DOM; 没看的帧也不查背景); 有就记 `first-paint` 和
  `first-contentful-paint` (时刻是这次渲染更新的), 根元素或 `<body>` 背景不是透明也不是白色时 `first-paint` 先记. 页面隐藏时不记.
- **`crypto.subtle`** (https://w3c.github.io/webcrypto/, acde-dom `core/crypto/`, src/host `crypto/` 的 `CRYPTO` 表, 装在 `host.crypto` 上): 全部方法
  (`encrypt` / `decrypt` / `sign` / `verify` / `digest` / `generateKey` / `deriveKey` / `deriveBits` / `importKey` / `exportKey` / `wrapKey` / `unwrapKey`) 和
  `CryptoKey`. 算法: RSASSA-PKCS1-v1_5、RSA-PSS、RSA-OAEP (哈希 SHA-1/256/384/512, 模长 1024–8192 位且是 8 的倍数、公钥指数是 3 或 65537 才能生成, 导入收 256–16384 位)、
  ECDSA 和 ECDH (P-256 / P-384 / P-521)、Ed25519、X25519、AES-CTR / AES-CBC / AES-GCM / AES-KW (128/192/256 位)、HMAC (生成和导入的密钥至多 64 KiB, Chrome 不设限)、SHA-1/256/384/512、HKDF (info 至多 64 KiB)、PBKDF2 (至多 10000000 次迭代、盐至多 64 KiB、导出至多 8192 位; 这几个上限 Chrome 都不设);
  格式 raw / spki / pkcs8 / jwk 照各算法的登记表. 没有 Ed448 / X448 和 `modern-algos` 草案里的算法 (ML-KEM、ML-DSA、ChaCha20-Poly1305、SHA-3、Argon2 …), 它们报 `NotSupportedError`.
  - JS 一侧 (`core/crypto/`) 照规范做所有在原生之前的事: WebIDL 参数转换 (`idl.ts`: `AlgorithmIdentifier`、`[EnforceRange]`、`BufferSource` 不收共享或可变长的、
    `sequence<KeyUsage>` (枚举按 WPT `interfaces/webcrypto-modern-algos.idl` 多收 `encapsulateKey` / `encapsulateBits` / `decapsulateKey` / `decapsulateBits`,
    同 Chrome 和 Firefox; 现有算法都不认它们, 用途检查照常报 `SyntaxError`)、`KeyFormat`、`(BufferSource or JsonWebKey)`), 算法规范化 (`normalize.ts`: 每种操作一张登记表, 名字按 ASCII 不分大小写
    (U+212A 不算 K), 先按 `Algorithm` 读一次 `name` 再按目标字典读一遍, 成员按字典继承次序、每层按字典序读; `BufferSource` 成员复制, `hash` 再按 `digest`
    规范化), 方法的步骤 (`index.ts`: 参数错误、规范化错误都是 reject 不同步抛; 名字不配、用途不含这个操作是 `InvalidAccessError`; 私钥和对称密钥用途为空是
    `SyntaxError`; `exportKey` 先看算法能不能导出 (`HKDF` / `PBKDF2` 不能, `NotSupportedError`) 再看 `extractable`; `wrapKey` 先按 `wrapKey` 规范化, 不行再按
    `encrypt`, `unwrapKey` 对应 `unwrapKey` / `decrypt`; jwk 包装时是 `JSON.stringify` 的 UTF-8), 各算法的导入导出检查 (`algorithms.ts`: 用途子集、
    JWK 的 `kty` / `use` / `key_ops` (重复也是 `DataError`) / `ext` / `alg` / `crv`、HMAC 的 `length`、AES 长度、RSA 生成参数、ECDH / X25519 的对端检查和
    长度上限) 和 JWK (`jwk.ts`: `JsonWebKey` 字典按字典序读, base64url 不带填充、非法字符是 `DataError`; 导出的 JWK 也按字典序给成员).
  - `CryptoKey` (`key.ts`) 的槽在私有字段里: `type`、`extractable`、内部的算法字典、用途 (按规范的次序去重)、密钥材料 (对称是原始字节, 公钥是 SPKI DER,
    私钥是 PKCS#8 DER, 导入时就规范化: EC 私钥带公钥点、不带参数, 压缩点解开). `algorithm` 和 `usages` 是缓存的对象, 每次同一个.
    `CryptoKey` 能结构化克隆 (postMessage、IndexedDB): `clone.ts` 的 `sealedSerializable` 让序列化走 `cloneHooks` 的第三个参数 (只有运行时的序列化器拿得到的
    `write`), 原型上的标记函数只抛 `DataCloneError`, 页面拿不到密钥字节; 别的对象伪造的 `CryptoKey` 载荷也报 `DataCloneError`.
    密钥材料不在 JS 里: `CryptoKey` 的槽存的是 Rust 封好的密文 (`src/host/crypto/seal.rs`: 版本字节、12 字节随机数、AES-256-GCM,
    附加数据是密钥的 type、extractable、算法名、用途集合和造它时定下的散列 (HMAC、RSA) 与曲线 (ECDSA、ECDH), 句柄把散列和曲线也带上 (`keyHandle`); 用这把密钥时 Rust 只用封进去的散列和曲线, 请求里的不算 (HMAC-SHA-256 的密钥当不了 SHA-1, ECDSA 的签名散列和 HKDF / PBKDF2 的散列照规范仍按每次请求); 封装密钥每个用户一份, `$XDG_DATA_HOME/acde/webcrypto-seal.key`, 0600, 不覆盖地建一次 (已有的文件每次读时去掉组和其他人的权限),
    建不了时这次进程用内存里的一把并记警告). 克隆、`postMessage`、IndexedDB 带的也是这份密文. 改了元数据的密文打不开 (`DataError`).
    封的时候不直接用这把主密钥, 而是按分区加源派生: HKDF-SHA256, info 是标签、分区名和源 (各带长度前缀, 挪不动边界). 分区是启动器给的存储分区名
    (`app-<id>`、`desktop-<id>`、`backend-<id>`、`lock`, 经 grants 的 `seal` 进 realm), 应用进程内的后端是 `backend:<app id>`; 启动器和不属于应用的窗口没有分区,
    每个 realm 各自随机一个 (`realm:<随机数>`, 只活到 realm 结束). frame 和 worker 沿用父 realm 的分区. 源在每次调用 crypto 原生方法时在 realm 线程上取
    (`origin::current`): 元组源按序列化的字符串; 不透明源 (sandbox 没有 `allow-same-origin` 的 frame、`data:` 文档) 按它的编号加每个进程一份的随机数,
    所以每个不透明源一把、重启后也不会撞上; 没有源的 realm (应用的后端) 只按分区, 重启后还打得开. 所以同一应用同一源的窗口、frame、worker
    互传的密钥打得开, 别的应用、同一应用里别的源、别的不透明 frame 拿到这份密文都打不开 (`DataError`). 和浏览器不同的地方: 把 `CryptoKey`
    `postMessage` 给跨源的 frame, 浏览器里对方能用, 这里对方打不开 (`DataError`). 格式只有版本 2: 版本字节不是 2 的
    密文一律打不开 (`DataError`), 直接用主密钥封、任何 realm 都打得开的版本 1 只在发布前的分支上有过, 已经删掉, 不再读.
    这次改动之前存进 IndexedDB 的密钥是明文, 现在打不开 (`DataError`), 不在读时重新封 (那样页面就能让 Rust 封任意字节).
  - 原生一侧 (`src/host/crypto/`): `digest(name, data)` 和 `run(op, request)` 两个方法, 都返回 `Later`, 在 `acde-crypto` 线程上算 (`offload::Lanes`): 整个进程共用一组线程, 至多 CPU 数个 (夹在 4 到 8 之间), 空闲 2 秒就退出. 每个 realm (页面、iframe、worker、后端) 有自己的一条通道, 通道归 realm 的 crypto 状态所有, 有两步停: realm 一被叫停 (frame 移走、页面关、worker `terminate`、后端停; `crypto::adopt` 拿到这个 realm 的停止标志) 它的任务就停: 排着的轮到时不算、直接报 `OperationError`, 正在算的 PBKDF2 (每 1024 轮) 和 HKDF (每块) 提前结束 (RSA 生成停不下来, 至多算完这一个). 这一步不能等 realm 收尾: j8 的事件循环在 terminate 之后还要等所有没交回结果的原生任务才返回, realm 的收尾 (`crypto::clear`) 在那之后. 收尾或线程退出时关掉通道, 还排着的任务直接丢掉. 通道按封装的分区 (见上, 同一应用的 frame 和 worker 同一组) 分组调度: 一组同时至多 2 个任务, 线程空出来时按组轮转、组里再按通道轮转, 所以一个应用开再多 frame / worker 也只占 2 个线程, 别的应用的 crypto 照常算. 排队也有上限, 在原生方法里同步查 (先占份额, 任务算完、丢掉或 realm 结束时还回): 每个 realm 至多 1024 个没算完的任务、输入至多 256 MiB, 每个应用 (分区) 合计至多 512 MiB; 第一个任务也算在内, 单个输入超过 256 MiB 的调用 (比如整个更大的文件做 `digest`) 直接拒. 超了就是 `QuotaExceededError` (那个接口; `digest` 和其余方法都换成它), Chrome 不设这些限. 原生一侧还给每个任务的输入设了上限 (RSA 生成的指数和模长、PSS 盐长、PBKDF2、HKDF info、HMAC 密钥), 单个任务的时长有界.
    `op` 是 `generate` / `import` / `export` / `encrypt` / `decrypt` / `sign` / `verify` / `deriveBits` / `deriveKey` / `wrap` / `unwrap`, `request` 是一个对象 (`alg`、`hash`、`curve`、
    `key` (封好的密钥和它的元数据)、`data` 等). 每个带密钥的操作先用重算的附加数据解封, 再在 Rust 里查: 算法名对得上、有这个操作的用途
    (encrypt 要 `encrypt`, wrap 要 `wrapKey` …)、密钥类型对、导出 (包括 `wrap` 里导出被包的密钥) 要 `extractable`. 生成、导入、`deriveKey`、`unwrap`
    (JWK 也在 Rust 里解析和检查, `src/host/crypto/jwk.rs`) 以最终的 extractable 和用途封好再交回, 明文不经过 JS; JS 一侧原有的检查留着只为报错的先后次序. 失败是带 `code` 的错误, `code` 是 DOMException 的名字, JS 换成 `DOMException`. 每次操作从 DER 重新解析密钥 (RSA 私钥每次做一遍校验和预计算).
    全部用 RustCrypto 的包 (纯 Rust; `aes` / `cbc` / `hmac` / `sha1` / `sha2` 原来就有): `ctr`、`ghash` (AES-GCM 由 `ghash` + `ctr` 照 SP 800-38D 拼出来,
    因为 `aes-gcm` 包的 nonce 长度是类型参数, WebCrypto 的 IV 长度任意; 单元测试对 NIST 的向量, 包括 96 位以外的 IV)、`aes-kw`、`pbkdf2`、`hkdf`、`p256` / `p384` /
    `p521`、`rsa`、`ed25519-dalek` (`verify_strict`: 小阶点和非规范的 R 都验不过, 同规范)、`x25519-dalek` (全零的共享密钥是 `OperationError`)、
    `pkcs8` / `spki` / `sec1` / `der` (DER 的读写, `asn1.rs`). ring 只在 rustls 里, 做不了 RSA 生成、OAEP、导出私钥、AES-CBC/CTR/KW、P-521, 所以没用.
  `crypto.subtle` 是 `Crypto` 原型上的取值器, 每次同一个对象 (`[SameObject]`); `new Crypto()` / `new SubtleCrypto()` / `new CryptoKey()` 是 `TypeError: Illegal constructor`.
  `crypto.getRandomValues` 照 WebIDL 只收不共享、不可变长的 `ArrayBufferView`, 不是整数数组 (Float16/32/64、DataView) 是 `TypeMismatchError`, 超过 65536 字节是
  `QuotaExceededError` (那个接口, `quota` / `requested` 为 null); 方法和取值器都查 `this`. 还差: 全局的 `crypto` 是数据属性, 不是 `Window` / `WorkerGlobalScope` 上的取值器 (`performance` 等也一样).
  页面和 worker 都有 (`installCore`).
- **压缩流** (acde-dom `core/streams/compression.ts` 的 `CompressionStream` / `DecompressionStream`, src/host `compression.rs` 的 `COMPRESSION` 表): 格式是 `gzip`、`deflate`、
  `deflate-raw`, 别的在构造时抛 `TypeError`. 每个流在原生一侧开一个 flate2 的编码器或解码器 (`open`, 线程局部的表里按编号存), 每块经 `push` 交过去,
  当场拿回已经产出的字节 (空的不入队), 结束时 `finish` 取出剩下的并关掉; 数据损坏、被截断或结束后还有多余字节时 `push` / `finish` 报 `TypeError`,
  流随之出错, 原生一侧同时关掉; 流被取消 (transformer 的 `cancel`) 时 `close`. 表在两个引擎的 `host.compression` 上 (V8 的 `host::object`,
  j8 的 `natives::install_tables`), 页面和 worker 都有.
- **还没有**: Shadow DOM 只有样式的封装 (见 `docs/agents/web/wrappers.md`「ShadowRoot」): 影子根的孩子和宿主的 light 孩子按原生顺序排版、没有 slot 的分配和事件的重定向, `querySelector` 不分树; 规则的 `style` (`CSSStyleRule.style`) 是一份拷贝, 改它不回写表; 节点被别的文档收养 (`adoptNode`、插进别的文档) 时影子根的 `adoptedStyleSheets` 不按规范清空; XML 文档里的样式表处理指令 (`<?xml-stylesheet?>`)、从文件读的页面 (`PageSource.html`) 只认 `.html` 入口 (`.xhtml` 文件不按 XML 解析)、页面按响应的字符编码解码 (现在总按 UTF-8)、`speechSynthesis`; `<select>` 的 `appearance: base-select` / `::picker(select)`、`<datalist>`、不确定的 `<progress>` 的动画和 `::-webkit-progress-*` / `::-webkit-meter-*` 伪元素 (见 `docs/agents/graphics/vendor.md` 的 `node/gauge.rs` 一行)、Storage Buckets、`SharedWorker` 和 Service Worker、`crypto.subtle` 的 Ed448 / X448 和 `modern-algos` 草案的算法、全屏、`:target`、WebGL 版的 `OffscreenCanvas`; 从别的主机 `import` ES 模块 (`modules.rs`; `blob:` 和 `data:` 模块可以: `compile_graph` 经 `host.setModuleBytes` 登记的 acde-dom `moduleBytes` 同步取字节 (j8 经 `setModuleSource` 登记的 `moduleSource` 取文字), 只认 JavaScript MIME 类型, 和 fetch 走同一个 `inline`).
- **指针事件** (https://w3c.github.io/pointerevents/, acde-dom `dom/input.ts` / `dom/events.ts`): 一个指针, 鼠标或数位笔. 鼠标: `pointerId` 1, `pointerType`
  `'mouse'`, `isPrimary` true, `width` / `height` 1, `pressure` 按着按钮时 0.5、否则 0 (规范给鼠标的值), `tiltX` / `tiltY` / `twist` /
  `tangentialPressure` 0. 宿主给的事件带 `pen` (model `Event.pen`, 见下) 时是数位笔: `pointerId` 2, `pointerType` `'pen'`, `pressure` /
  `tangentialPressure` / `tiltX` / `tiltY` / `twist` 照宿主的值 (悬停时压力 0); 笔的橡皮端 (`pen.eraser`) 按下是 `button` 5、`buttons` 32
  (Pointer Events 3 的 eraser 按钮; page `keys.ts` 的 `ShellInput.normalize` 把左键换成 5), 所以不产生 click. 位置不变、只有压力 / 倾斜 / 旋转变了时
  宿主照样发 pointermove (规范: 这些属性变了就是 `pointermove`), 页面不按位置去重. `altitudeAngle` / `azimuthAngle` (Pointer Events 3) 由
  `dom/events.ts` 的 `PointerEvent` 构造时从 `tiltX` / `tiltY` 换算 (规范「Converting between tiltX / tiltY and altitudeAngle / azimuthAngle」的
  算法, 和 Chromium `pointer_event.cc` 一样: init 只给了倾斜就由倾斜算角度, 只给了角度就由角度算倾斜 (`Math.round`), 两组都给或都不给就各用各的,
  缺省倾斜 0、`altitudeAngle` π/2、`azimuthAngle` 0; 换算前先把超出范围的值折回范围; 角度不是有限数时照 WebIDL 抛 TypeError), 所以鼠标是 π/2 和 0, 笔的每个样本
  从它自己的整数倾斜算. 换设备: 鼠标和笔是两个指针, hover 状态按最近一次进入时的 `pointerId` 记 (`Input.#hoverInit`); 下一个事件的 `pointerId`
  不同时, 先给旧指针 `pointerout` + 整条祖先链的 `pointerleave` (旧指针最后的 `pointerType` / 位置 / 压力, `relatedTarget` null), 再给新指针
  `pointerover` + `pointerenter` (`relatedTarget` null); 兼容的 `mouseover` / `mouseout` / `mouseenter` / `mouseleave` 只跟着元素走 (屏幕上只有一个光标), 元素没变就不发,
  变了照常按旧 → 新发. 同一个指针时只看元素变没变. 页面里等帧的移动遇到换设备先把前面的派发掉 (page `host.ts` 的 `#turn`), 一个
  `pointermove` 的样本只属于一个指针. 笔离开接近范围时宿主不发事件, 所以笔的 out / leave 要等下一次鼠标事件才发. `pointermove` 按帧派发 (`docs/agents/runtime/webs.md`「输入」), 两次派发之间宿主送来的每个位置都留着: 派发的事件是
  最后一个样本, `getCoalescedEvents()` 按先后给出全部样本 (至少一个). 每个样本是单独的可信 `PointerEvent`: `target` 和派发的那个相同,
  不冒泡、不可取消, 有自己的 `clientX` / `offsetX` / `movementX` / `buttons` / `pressure` / `timeStamp` (笔还有自己的 `pointerType` / 倾斜 / `twist`),
  它自己的 `getCoalescedEvents()` 为空.
  页面取消 `pointerdown` 时照 Chrome (`EventHandler::HandleMousePressEvent` 只在 pointerdown 没被处理时才做按下的默认动作): 到 `pointerup` 为止不发兼容的
  `mousedown` / `mousemove` / `mouseup` (`click` 照发), 按下的默认动作也不做: 焦点不动 (不给被按的元素, 也不让原来的失焦)、不开始选文字、不拖 range、
  `draggable` 的元素不开始拖 (page `DragSource.press` 经 `Input.onPressDefault` 只在默认动作里调; 取消 `mousedown` 同样不拖)、不打开 `<select>`.
  `timeStamp` 是宿主把输入排进队列的时刻 (`Event.stamp`, 日志时钟的毫秒; js/page `native.ts` 的 `claimSurface` 在 `pump` 时用 `host.now() - host.clock()` 换成页面循环的时钟; 装了 `clock` 假时钟时按样本
  早了多久从假时钟倒推), 派发的事件和它引起的 over / enter / click 等用最后一个样本的时刻, `pointerdown` / `pointerup` 用自己的.
  别的指针事件 (含 down / up) 的 `getCoalescedEvents()` 为空; 页面自己 `new PointerEvent(type, {coalescedEvents, predictedEvents})` 给的就是这两个列表
  (不是 `PointerEvent` 的序列时照 WebIDL 抛 TypeError), 没给是空的; `getPredictedEvents()` 总是空的 (不做预测, 规范允许). 宿主的队列
  (model `Inbox`) 和页面里等帧的样本都最多留 1024 个连着的移动, 再多时最新的一个并进最后一个 (位置取新的, `deltaX` / `deltaY` 相加),
  只有页面卡住时才会碰到. 和规范的差别 (还没改): `pointermove` 的 `button` 是 0 (规范是 -1), 没有 `pointerrawupdate`. 笔的来源: model `Event`
  的 `pen: Option<Pen>` (`pressure` 0–1、`tangential_pressure` -1–1、`tilt_x` / `tilt_y` -90–90 度、`twist` 0–359 度、`eraser`), 宿主在
  pointermove / pointerdown / pointerup 上填, `webnative.rs` 的 `event_value` 交给页面作 `pen: {pressure, tangentialPressure, tiltX, tiltY,
  twist, eraser}`; 注入用 model `Injected::Pen(Option<Pen>)` 设当前的笔 (之后的移动和按键都带它). acdev 宿主窗口在 macOS 上填 (acdev-next
  `docs/agents/hostwin.md`「数位板」); 会话的 crates/window 只接 `wl_pointer`, 不填; C 接口 (`AcdeEvent`) 没有笔的字段.
- **光标** (CSS UI `cursor`, `src/render/cursor.rs`): render 取指针下的节点 (render 线程的 hover, 每次 `RenderHandle::pointer` 和每次重算样式之后)
  最近的元素的计算值 `cursor` 的关键字; `auto` 照 CSS UI 4 定: 在链接 (`a[href]` / `area[href]` 和它们里面, 和浏览器一样) 上是 `pointer`, 在可编辑的地方 (有
  文字输入的 input、textarea、`contenteditable` 不是 false 的, disabled 的除外) 或可选的文字 (命中在文字上, `user-select` 用到的值不是 none: 自己是 `auto` 就往上看祖先) 上是 `text`, 别处是
  `default`. `url(…)` 只用后面的关键字 (图片光标还没有). 指针停着、页面改了样式或布局时也跟着变. 交给前端: `docs/agents/graphics/render.md` 的
  `RenderHandle::on_cursor`; 宿主窗口见 acdev-next `docs/agents/hostwin.md`「光标」; 会话 (acdes 的 crates/window) 和 C 接口还没接, 一直是默认箭头.
- **指针锁定** (https://w3c.github.io/pointerlock/, acde-dom `dom/pointerlock.ts`): `Element.requestPointerLock(options?)` 返回 promise,
  `document.pointerLockElement` / `ShadowRoot.pointerLockElement` (和 `activeElement` 一样不往影子宿主换), `document.exitPointerLock()`,
  `pointerlockchange` / `pointerlockerror` 发在 document 上 (同一个任务里先发事件再落定 promise). 拒绝: 元素不在文档里或窗口没有焦点
  `WrongDocumentError`, `unadjustedMovement: true` 和不支持的窗口 `NotSupportedError`, 已有一个请求在等 `InvalidStateError`, 宿主不给
  `NotAllowedError`, 没有用户激活 (见下条) 也 `NotAllowedError`, 除非上一次锁是页面自己 `exitPointerLock` 放开的; 宿主收回 (Esc 等) 之后要比收回更晚的一次激活, 页面不能在
  `pointerlockchange` 里拿锁前那次点击马上再锁回去;
  已经锁着时换元素直接成功, 不问宿主. Esc 由宿主收回, 页面拦不住. 窗口能不能锁看
  surface 的 `pointerLock` (`platform::Window::pointer_lock`, 缺省 false: 会话和 C 接口没有; 宿主窗口见 acdev-next `docs/agents/hostwin.md`「输入」),
  能锁时 acde-host `host.ts` 把 `env.pointerLock` 接到 `surface.lockPointer(on)` (`SurfaceCommand::PointerLock`). 宿主的回答是
  `pointerlock {code: 1 | 0, title: 'request'}` (每个请求恰好一次), 宿主收回 (Esc、失焦、焦点给了别的窗口) 是 `pointerlock {code: 0, title: 'lost'}`;
  页面自己 `exitPointerLock` 不等回答. 锁着时 `pointermove` 带 `deltaX` / `deltaY` 成为 `movementX` / `movementY` (每个样本是自己的, 派发的事件是一帧里的和), 位置停在锁定时的点,
  所有指针事件 (含 click、wheel) 都发给锁定的元素, 不发 over / out / enter / leave. 元素离开文档时解锁 (发 `pointerlockchange`).
- **用户激活** (https://html.spec.whatwg.org/#user-activation, acde-dom `dom/activation.ts`): 真的输入 (acde-dom `Input`) 里按下指针按钮、按下
  Esc 以外的键时记一次激活, 在派发事件之前, 所以这次的处理函数里就有临时激活 (transient activation, 5 秒内有效, 不消耗). `navigator.userActivation`
  是同一个 `UserActivation` (`hasBeenActive` / `isActive`). 页面自己 `dispatchEvent` 的事件不算. 现在只有指针锁定看它.
- **剪贴板**: 宿主接口按网页 MIME 类型收发字节 (`render/surface.rs`): `SetClipboard(Vec<ClipboardEntry>)`
  写一项的全部表示并整个替换剪贴板, `ClipboardTypes` 列出有哪些类型, `ReadClipboard {mime, reply}` 取一种 (没有时 `None`). 认的类型: `text/plain`
  (UTF-8)、`image/png` (PNG 字节)、`text/uri-list` (UTF-8, CRLF 分行). Wayland 宿主上 `text/plain` 对应 `text/plain;charset=utf-8`、`text/plain`、
  `UTF8_STRING` 三个 MIME, 写入时都给同一份字节; 列类型时按对方宣告的顺序换成网页名字, 不认识的去掉, 重复的合并 (`ClipboardEntry::wayland_mimes` /
  `web_types`); 剪贴板是自己持有时读和列类型直接用本地条目, 不走管道 (免得自己等自己). C 的 ffi 只支持文本: 列出的只有 `text/plain`, 别的类型回空.
  页面 (`webnative.rs` 的 `setClipboard` / `clipboardTypes` / `readClipboard`, 2 s 没回答当作空): `navigator.clipboard.readText` / `writeText`,
  `read()` (一项 `ClipboardItem`, 剪贴板空时空数组) / `write([item])` (只写第一项; 有不认的类型时 `NotAllowedError`), `ClipboardItem`
  (`types`、`getType` (没有时 `NotFoundError`)、`presentationStyle`、`supports()` 认上面三种). `paste` 事件的 `clipboardData` 带上剪贴板的全部类型:
  文字类型照旧 `setData`, 图片是一个 `kind: 'file'`、`type: 'image/png'` 的项 (`files` 里是 `image.png`), 系统剪贴板上的文件借给本页后是文件项和句柄;
  页面自己处理的 `copy` / `cut` 写 `text/plain`、`text/uri-list` 和 `File` 项 (文件和粘贴见 `docs/agents/web/fs.md`「交给系统的文件」「系统剪贴板上的文件」). 权限照旧 (`clipboard-read` / `clipboard-write`). 宿主各平台的限制见 acdev-next `docs/agents/hostwin.md`.
  读 (`clipboardTypes`、`readClipboard`、`picker.pasted`) 只由 Rust 判 (`activation.rs` `paste`), 胶水和页面改不了: 写照旧要临时激活, 读要一次粘贴.
  粘贴是 Rust 自己从 `pump` 的按键看出来的平台粘贴键 (macOS 按住 Meta 不按 Ctrl 的 V, 别处按住 Ctrl 不按 Meta 的 V 或只按住 Shift 的 Insert;
  修饰键按 `keydown` / `keyup` 的键码自己记, `deactivate` 清空; 是不是 V 照胶水 `keys.ts` 的规则: 有可打印的 `key` 看 `key`, 否则看键位 47).
  普通按键、点击和菜单项 (启动器转来的 `activateWeb`) 都不算, 菜单里 `shortcut` 是粘贴键的项也不算: 菜单和它的 `shortcut` 都是页面给的,
  宿主没有自己的「编辑 > 粘贴」项, 所以用鼠标点页面的「粘贴」菜单读不到剪贴板 (要宿主自己画一个粘贴项并报告是它被点了, 才能补回来).
  一次粘贴开一个 5 秒的会话: 类型列表一次、每种 MIME 一次、剪贴板上的文件一次,
  正好够胶水的 `paste` 事件 (`TextEntry#pasted`: 列类型, 逐个读, 借文件); 再按一次粘贴键开新会话,
  `deactivate` 结束会话. 会话不因后面的输入结束 (`pump` 一次交来一批事件, 胶水还没处理粘贴键 Rust 就已经看完了整批). 桌面不受限.
  胶水的 `Host#keyDefault` 用同一个平台规则 (`Host.pastes`) 决定哪个键是粘贴.
- **密码框** (`<input type=password>`): 照成熟浏览器的做法. 显示: 渲染层给 blitz 的编辑器的是掩码 (`engine_state.rs` 的
  `show_form_state`, 每个 UTF-16 码元一个 `•`, 所以页面的选区偏移不用换算; 没改过值时也按 `value` 属性掩码, `type` 改掉后恢复明文),
  无障碍树里本来就只给 `•••`. 复制和剪切: 在密码框里不发 `copy` / `cut` 事件, 也不写剪贴板 (`js/page/src/text.ts` 的 `clipboard`),
  粘贴照常. 输入法: 经 text-input-v3 告诉输入法这是密码框 (content purpose `password`, hints `hidden_text` 和 `sensitive_data`, `text.ts` 的 `contentType`),
  不送周边文字, 也不显示预编辑 (`text.ts` 的 `preedit`); 输入法直接提交的文字照常插入.
- **语音输入** (`src/runtime/voice/`, Linux): `listen(onEvent, {backend, hotwords})` 不自己开麦克风: 麦克风只由 acdes 的语音服务开 (默认输入设备,
  16 kHz 单声道, 可多路同时开), 两个后端都从服务拿; 服务的采集流带调用方的稳定标识 (`start` 的 `name`, 桌面服务里是服务的 welcome `name`, 即 `桌面编号.服务名` (如 `dopame.assistant`), 由启动器补上; acdev 的本地模式和 acdes 管家拼法相同), 菜单栏据此显示谁在用. `backend`:
  `'auto'` (缺省) 先试本地, 本地开不起来 (连不上或答 `unavailable`) 就换豆包; `'local'`、`'doubao'` 只用那一个, 不换.
  录音前先发 `backend {backend, model?, fallback?}` 说实际用的是哪个: 换成豆包时 `fallback` 是 `{from: 'local', reason, message}`,
  桌面据此提示“云端识别”. 只在开始录音前换: 本地录到一半出错就以 `error` 结束, 不中途换. 两个都失败时 `error` 的 `message` 写两个原因,
  `reason` 是本地的, `failures` 逐个列出 `{backend, reason?, message}`.
  - `'local'` (`voice/local.rs`): acdes 的本地识别服务, 套接字与帧格式是 `acde-wire` 的 `asr` (见 `docs/agents/runtime/layout.md`「wire/」). 先 `hello`,
    答 `unavailable` 或连不上算开不起来 (`'local'` 时以 `error` 结束), 原因 `reason` 是 `model-missing` / `model-broken` / `runtime-failed` / `service-missing`; 能用才
    发 `start {client: 'voice', hotwords, name}` (热词至多 200 个), 服务开麦克风、发 `recording` 和 `level`; `stop` 发 `finish` (关麦克风、识别完余下的), 取消发 `cancel`.
    服务每断一句发一个 `final`, 这里把它们接起来: 中途的 `partial` 是已定的加正在识别的, 收到 `done` 时发唯一的 `final`.
    `check()` 只做 `hello`, 答 `{available: true, model}` 或 `{available: false, reason, message}`, 桌面据此决定显不显示语音按钮.
  - `'doubao'` (`voice/doubao.rs`): 豆包输入法的流式识别 (非官方接口, 身份存 `$XDG_STATE_HOME/acde/doubao-ime.json`); 不看 `hotwords`. 音频向语音服务要:
    `start {client: 'voice', recognize: false, name}` (服务没有模型也能录), 服务发回 PCM 帧和 `level`; 停时发 `finish`, 等服务的 `done` 收完余下的音频再结束豆包那一段.
  事件 `level {value}` (录音音量, 0 到 1, 约每 50 ms 一次, 由语音服务算好送来)、
  `partial {text}`、结束时恰好一个 `final` 或 `error {message, reason?, failures?}` (之后不再有 `level`); `stop(id)` 等定稿 (最多 10 秒), 60 秒自动停,
  新的 `listen` 取消上一个. 打不开麦克风或录音中断时以 `error` 结束, `reason` 是 `microphone-failed`. 日志 target `acde_runtime::voice` (识别出的文字不进日志).
  没有麦克风时用 PipeWire 的 `module-pipe-source` 喂 PCM.
