# 网页应用 (清单, 浏览器接口)

网页存储见 `docs/agents/web/storage.md`, 应用后端和请求路由见 `docs/agents/web/backend.md`.

工程、构建和 `acdev dev` 是 acdev 仓库的事 (`acdev new / check / build / install / dev`, 框架识别、模板、listen preload). 本仓库对外只发 SDK
`@acde/api`. 运行时只认构建出来的包: 清单 `package.json`、`web/`、`backend/server.js` 和 `backend/acde-listen.js` (把每个
`listen(P)` 换成 `<sockets>/P.sock`).

**校验只有一份**: acde-api `src/validate.ts` 的 `Manifest`: `Manifest.app` 是 Broker 用的, `Manifest.check` 另加工具才查的 (资源目录、entry 和图片
落不落在 assets 下、id 重复、不认识的 capability 和 icon).

- **入口**: `entry` 是 HTML (当文档加载, 应用目录 (entry 所在的资源目录, 不是 entry 自己的子目录) 同时挂在 `/`; 地址是 entry 在应用目录里的位置, `index.html` 写成它的目录: 在应用目录根上是 `http://acde.local/`, 在子目录里如 `http://acde.local/editor/`, 别的文件名照写; `PageSource.rooted` / `pageUrl`, #36; 资源路径里不提供点开头的段, 应用目录下自带前缀的点目录 (如 acdev 给 Electron Forge 产物的 `/app/<id>/.webpack/`) 跟着挂到 `/.webpack/`, 不占根目录本来能提供的路径), 或以 `/` 结尾 (后端渲染: 装好后端传输后
  `fetch(init.url)` 取 HTML; `page.ts` `PageSource.served`). `backend: {entry, port?}` (默认 3000).
  HTML 入口的窗口导航到同源、不是资源文件的地址 (根 `/` 除外) 时, 有后端就先问后端 (`PageSource.fromBackend` / `backendPage`): 回 2xx 且是 HTML
  (`text/html`、`application/xhtml+xml`) 就用它当文档, 否则 (404、别的类型、连不上) 照旧用入口 (单页应用的路由刷新). 文档是后端给的时, 页面自己的地址不再当入口读 (`readAsset` 的那条回退只在文档是入口时有, 否则 `fetch(location.href)` 会拿到入口). Electron 应用自己的 scheme
  (`vscode-file:` 的 workbench.html) 就靠这个由主进程供页面; 以前一律回入口 (启动页).
  后端对这个请求 (这里的, 和后端渲染的入口取 HTML 的那个) 回重定向时, 按导航而不是 `fetch` 的规矩跟 (`PageSource.#document` 用 `redirect: 'manual'` 自己跟, 最多 20 跳):
  到别的 http(s) 源的不去取 (导航不受 CORS 管, 以前照 `fetch` 跟会报 CORS 错), 而是像点了指向它的链接一样 `window.open` 出去 (窗口里交给系统浏览器),
  `served` 回一页说明去了哪里, `backendPage` 回 null (窗口照旧用入口); 别的照常跟, 文档的地址是落到的那个 (浏览器里文档的地址就是响应的地址):
  落在应用的源上就在预加载和页面脚本之前 `history.replaceState` 到它 (`location`、基准地址、重载都按它), 落到别的地方 (应用自己的 scheme) 仍用请求的地址
  (`PageSource.backendPage` / `served` 回的 `url`). 这两个请求带 `acde-document: 1` (`PageSource.DOCUMENT_HEADER`), 后端据此知道运行时会照落到的地址建文档, 不带的 (更早的运行时)
  不该被重定向. Electron 应用的窗口靠这个直接开在主进程给的第一个地址上: 入口是后端渲染的 `/`, hub 等到 `BrowserWindow` 有了地址再重定向过去, 不再先载启动页再跳.
- **脚本**: classic `<script>` (含 `src`, 先读本地资源, 没有再经后端取; 非 async 的按文档顺序在 DOMContentLoaded 前执行)、`type="module"`、
  `type="importmap"` (`modules.rs` 解析说明符时用: `imports` / `scopes`, 精确或 `/` 结尾前缀匹配, 多个合并先到先得).
  模块图也是先读本地资源; 页面同源的模块没有本地文件时 (`WebLoader.load` 报不是本地文件), `modules.rs` `served_source` 问这个 realm 的模块源函数
  (`setModuleBytes`, 即 `core/net` 的 `moduleBytes`, 原来只答 blob: / data:): 它经后端阻塞地 GET (`exchangeSync`, 页面只能这样问自己应用的后端),
  非 2xx 或不是 JavaScript 的 MIME 类型抛 TypeError, 别的主机答 null (照旧报运行时自己的错). Electron 应用自己的 scheme 下的模块 (VS Code 的 workbench.js 及其依赖) 靠这个.
  源码一路是字节, 不在 JS 里解码: `requestSync` 把回应的各块在 Rust 里接成一块 (`one_body`), `exchangeSync` 只有一块时原样交回, `moduleBytes` 交回这个
  `Uint8Array`, `modules.rs` 就地读它 (去掉 UTF-8 BOM), 经 `String::new_from_utf8` (ASCII 只拷一次, 别的用 simdutf 转) 建成 V8 字符串; dev 模式的尾巴
  (`inspector::module_text`) 也拼在字节上, 行数只给运行时自己的包数. `moduleSource` 是解码成文字的版本, 给只收文字的引擎 (`setModuleSource`).
  **应用自己的 scheme** (`acde:window` `serveScheme(name, {standard})`; 登记在运行时的表里, Rust `src/host/schemes.rs`, 按线程, 页面和它的隔离世界共用,
  JS 经 `host.addAppScheme` / `appSchemes` 读写, acde-dom `core/schemes.ts`): 窗口的这个 scheme 的地址都是应用的, 所有载入 (文档、模块、`fetch`、XHR、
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
  (`<img>`、样式表、经典脚本、`fetch` 的 `no-cors`) 照取, 结果不透明 (渲染器对这样的文档不再直接读盘: `LocalNet.place.foreign`, 文档地址一变由 `Engine::document_at` 设, 包里的文件改经页面的 `loadResource`, 样式表因此是不透明的, 字体要 CORS 而失败); 重定向到它上面的也一样 (no-cors 的答复是不透明的, 没有状态、头、地址和内容). 移植层要读包里的文件时由应用自己的后端供 (Electron 的 hub 在每个源上答
  `/__acde_electron/app/…`). 别的站点的文档 (`<iframe>` 里的远程页面) 碰不到应用的 scheme. 还没有: 网页存储 (`localStorage`、IndexedDB、
  Cache) 仍按应用分区, 不按源, 同一应用的几个源共用一份; `import` 包里的模块 (`modules.rs` 直接读盘的那条路) 不查源, 预加载模块靠它载入.
  **地址别名** (`acde:window` `alias(from, to)`, 已过时, 改用 `serveScheme`): `from` 是 `<scheme>://…` 前缀 (不能是 http(s)、ws(s)、file、data、blob、javascript、acde), `to` 是本页同源的路径;
  之后以 `from` 开头的地址都从 `ORIGIN + to + 余下部分` 取: 模块 (`modules.rs` `mapped` 解析完再换, `import` 的入口也换; 表在线程里, 页面和它的隔离世界共用) 和
  `core/net` `route` (fetch、XHR、样式表、图片、字体都经它). 同一个 `from` 再设就换掉旧的; 最长前缀优先. 表按线程: 页面开 Worker 时把当时的别名随 `WorkerEnv.aliases` 交给它 (`urlAliases`), Worker 线程里照设一遍; 脚本地址本身是别名地址的也先换掉.
  `document.write` (`dom/document.ts`): 页面解析中 (`readyState` 是 `loading`) 写的直接加到 body 末尾, `open()` 不做事; 页面载完后
  `open()` 开一份新文档, `write()` / `writeln()` 只记下, `close()` 时 (页面没调 `close` 就在这个任务结束时; 不先 `open` 就 `write` 也一样) 把写下的
  当新文档载入 (`dom/page.ts` `loadWritten`, 同 `loadPage`: 换掉整个文档, 新的 `<title>` 生效, 里面的脚本照常执行, 发 `readystatechange` 和
  `DOMContentLoaded`), 但不再发窗口的 `load` / `pageshow` (旧页面的 `load` 监听若再写一次就会一直循环). 以前写的标记一律追加到 body,
  标题不变、脚本不执行.
  `<meta http-equiv="refresh" content="N[;url=…]">` (`dom/document/refresh.ts`, HTML 的 shared declarative refresh steps): 解析器、`innerHTML`
  或脚本把它放进文档时, 照标准读 content (秒数可带小数部分但只取整数; `url=` 可省、可加引号; 读不懂就不算); 一个文档只认第一个读懂的;
  文档载完 (`load` 之后) 满 N 秒, 照 `location.replace` 导航到那个地址 (没写地址就是本页, 即重新载入; 同一页的 `#片段` 只滚动). 期间换了文档
  (导航、`document.open`) 就作废. 服务端起动时先给一页 meta refresh 的应用 (calibreweb) 靠它等到真正的页面. HTTP 的 `Refresh` 头不读;
  沙箱 `<iframe>` 的 automatic features 标志也不查.
- **代码缓存** (src/host `code_cache.rs` 存取, 和引擎无关; `modules.rs` 的 `lookup` / `settled` / `produce_owed` 是 V8 这边), 同 Chromium 给 V8 的
  `CachedData`: 页面从地址取来的模块 (本地文件或后端供的) 和 classic `<script src>` (`host.runScriptBytes`, 没有它的引擎照旧 `runScript` 文字),
  源码至少 1 KiB 的, 第一次编译后把 V8 的代码缓存写到盘上, 下次同样的源码直接反序列化, 不再解析. 内联脚本、内联模块、`blob:` / `data:`、Worker 不缓存.
  - 放哪: 每个应用一个目录 `<根>/<存储分区>` (分区同网页存储的 `app-<id>`; 只给有存储目录的分区, 内存分区如登录页不落盘), 根是 `$ACDE_CODE_CACHE_DIR`
    (绝对路径), 否则 `$XDG_CACHE_HOME/acde/code`, 再否则 `~/.cache/acde/code`; `ACDE_CODE_CACHE=off` 整个关掉. 每个目录上限 128 MiB, 每写一条后
    按修改时间删最旧的 (命中时改修改时间, 所以是 LRU), 比上限还大的不写.
  - 只给本用户: 缓存的代码看得出应用的源码, 别人能写的话还能塞进代码. 根和应用目录建成 0700 (`private_dir`, 每次写前也查), 已有的放宽了的收紧到 0700, 应用目录里的条目 (32 位十六进制的文件名和它们的临时文件) 删掉 (可能是别人放的; 别的文件不动, 根目录里什么也不删; 清旧条目也只认这种名字),
    不是本用户的普通目录 (别人的、符号链接) 就不用这个缓存 (`warn`); 文件以 0600 新建 (`create_new`).
  - 键: 文件名是 (种类 module / classic、引擎标记、URL) 的 SHA-256 前 16 字节, 同一地址的新源码覆盖旧的; 引擎标记是 V8 版本加
    `CachedDataVersionTag` (V8 版本和全部标志的哈希: dev 模式的 `--inspector-live-edit` 和正式运行各一份, 不互相覆盖).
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
  那段算, 单行时找 `>内容</`), 末尾加 `//# sourceURL=<页面地址>` (作者自己写了就不加). 引擎不另给行列偏移的接口, 所以这样补位.
  脚本自己的键是 `<页面地址>#inline-<n>` (模块表按它区分, 两个内联模块不会撞).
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
- **相对地址**: 都按文档的基地址 (document base URL) 解析, 和浏览器一样. 基地址在 acde-dom `dom/base.ts`: 树里第一个带 `href` 的 `<base>` 生效时
  (插入、`href` 改了、前面那个被移走) 按当时的文档地址冻结它 (`data:` / `javascript:` 或解析失败时退回文档地址), 之后 `pushState` 等改文档地址不再动它;
  没有 `<base href>` 时就是文档地址 (`env.url`). `document.baseURI`、反射的 `src` / `href` (`env.ts` `resolveUrl`)、文档里的 `<script src>`、`fetch` /
  `Request` / XHR / `EventSource` / `WebSocket` / `new Worker` (`net.base`), `location` 的 `href` / `assign` / `replace`、`history.pushState` / `replaceState`、
  `navigation.navigate` / `redirect`、`window.open`、`<a>` / `<area>` 的 `search` / `pathname` 等各部分、import map 都按它解析 (Chrome 实测一样); 路由、同源判断、CORS、`Origin` 头按文档自己的地址 (`net.url`),
  所以别的源的 `<base>` 不会把应用的文件和后端换成那个源的. `<base>.href` 读出时照规范按文档地址解析 (不按冻结的基地址).
  render 那边分两个原生接口: `env.url` 一变 (加载、`pushState` …) 经 DomNative `setDocumentUrl` 交文档地址 (`Engine::document_at`: 按它的源判断文档在不在
  应用的源上, 不在时应用的文件经页面的 loader 取, `src/render/net.rs` `LocalNet::foreign`), 基地址一变经 `setBaseUrl` 只换解析子资源的基地址 (blitz
  `set_base_url`, 它的 `doc.url` 就是这个), 别的源的基地址也照样交, 文档仍算在应用的源上. 所以 JS 设的属性
  (`link.href`、`img.src`、`insertAdjacentHTML`)、内联样式和样式表里的 `url()` / `@import` 都对 (样式表里的相对文档时按样式表自己的地址).
  页面源码原样交给解析器, `getAttribute` 读到的是写的原文, 不改写成绝对路径. 页面一旦出现过带 `href` 的 `<base>` (标记里有 `<base … href`, 或给 `<base>` 设过
  `href`), 每次树变动查一次 `base[href]` (`querySelector`, 通常在 `<head>` 前几个节点就找到; 那个 `<base>` 被移走后要走完整棵树).
  解析页面时 blitz 每插入一个节点就解析它的 `<link href>` / `<img src>`, 那时 JS 还没看到 `<base>`: 所以 render 自己在解析器 (`src/render/parse.rs`
  `live_document`, 只用于页面本身, 不用于 `DOMParser` 和片段) 把第一个连进文档的带 `href` 的 `<base>` 按文档地址 (`setDocumentUrl` 给的) 冻结成基地址
  (`data:` / `javascript:` 退回文档地址, 和 `base.ts` 同一条规则), 后面的节点就按它取; 解析完 JS 算出的是同一个地址. 解析新页面前 JS 先把基地址设回文档地址,
  上一页的 `<base>` 不会带过来. 页面之后的变动 (JS 插入、改 `href`、移走) 仍由 `base.ts` 发现, 所以那次 `querySelector` 还要.
  还没有: ① `srcdoc` 和没 `src` 的 `<iframe>` 的子文档按规范以父文档的基地址为后备基地址, 现在交给子文档的只有父文档地址 (`iframe/element.ts` `source`,
  `page/src/contract.ts` 的 `FrameSource` 没有放后备基地址的字段), 所以那里的相对地址按父文档地址解析.
  ② 内联脚本里的动态 `import()` 和内联模块的相对 `import` 仍按文档地址 (脚本以 `文档地址#inline-N` 登记), 规范是按基地址; 要让宿主分开脚本名和解析基址.
- **新窗口** (`window.open`、带 `target` 的链接; acde-dom `dom/window.ts` `openWindow` / `openAuxiliary`, `dom/opened.ts`; 照 HTML 的 window open steps, libacde#50):
  - `window.open(url?, target?, features?)`: `url` 按基地址解析, 解析不了抛 `SyntaxError` (DOMException, 不是 TypeError); `target` 空是 `_blank`;
    `features` 按规范的分词 (`tokenizeFeatures`: 分隔符、`=` 两边空白、`screenx` → `left` 这类旧名、小写) 只看 `noopener` / `noreferrer` (`yes` / `true` / 空 / 非零整数为真).
    `_self` / `_parent` / `_top` 和窗口自己的 `name` 导航当前窗口, 回当前 `window`; 这个页面开过、还没关的同名窗口再用 (有 `url` 就导航它); 否则经 `env.open(url, noopener)`
    开新窗口. `noopener` / `noreferrer` 时照常开, 但回 null. 开不了新窗口的环境 (`env.open` 回 null) 在当前窗口打开这个地址 (同以前), 回 null (规范是选当前窗口时回它): 不回当前 `window` 当新窗口, 否则页面对它 `close()` / `document.write()` 就关掉或改写应用自己.
  - 回的是跨 agent cluster 的 `WindowProxy` (`OpenedWindow`, 继承 iframe 的 `RemoteWindow`): `closed`、`close()`、`focus()`、`blur()`、`window` / `self` / `frames`、
    `parent` / `top` 是它自己、`opener` 是开它的窗口、`location` 只能写 (`href` 赋值、`assign`、`replace`, 按开它的页面的基地址解析, 不合法抛 `SyntaxError`),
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
  - 还没有: 子框架 (`<iframe>`) 的历史仍是它自己一份、不进窗口的历史, 父页面拿不到 `contentWindow.navigation`; bfcache; `formData` (表单提交不导航);
    `sourceElement` 只有链接; `pageswap` / `pagereveal` 事件.
- **样式表和别的子资源** (`<link rel=stylesheet>`、`<img>`、`@font-face`、CSS 背景图): 应用包里的文件 render 直接读盘; 读不到的 http / https /
  `blob:` 地址 render 的 `Loader` 发到页面线程, 经页面的网络栈取 (acde-dom `core/resources.ts` `loadResource`: 和 `fetch` 同一套路由、代理、
  证书、重定向, `acdev network` 里是 `image` / `stylesheet` / `font`). 规则按 destination 照浏览器: 图片和样式表 no-cors (不带 `Origin`, body 照用),
  字体 cors; 样式表要 2xx 的 `text/css`, 图片不看状态码; 失败在 console 报 `Failed to load resource: <url>: <原因>`. `<link crossorigin>` 是 CORS
  请求 (空值和别的值不带凭据, `use-credentials` 带), 没过 CORS 检查算失败; 改 `crossorigin` 和改 `href` / `rel` 一样重取. `<img crossorigin>`
  同样 (失败触发 `error`, 改属性和改 `src` 一样重取, 缓存按模式分开, 见 `graphics/render.md` 的 origin-clean); CSS 图片一直 no-cors.
  `document.fonts` 列的是各表的 `@font-face` (acde-dom `fontFaceTexts`, 内部读 render 的规则, 跨源 (opaque) 的表也算, 像浏览器), 页面读这种表的 `cssRules` 仍是 `SecurityError`.
  `document.fonts` 里页面自己 `add` 的 `FontFace` (CSS Font Loading, acde-dom `dom/document/fontfaces.ts`): 构造时给字节的当场解析 (render `fontFaceValid`, 不是字体是 `error`, `loaded` 以 `SyntaxError` 拒绝), 给 `url()` 的在 `load()` 时按顺序取到第一个是字体的; 在集合里且已加载的面交给 render (`fontFaceAdd`, 按 `family` 和 weight / style / stretch 描述符注册进文档的字体, 文字和 canvas 文字都用), `delete` / `clear` 时注销 (`fontFaceRemove`). `document.fonts.check(font, text)` / `load(font, text)` 照规范找匹配的面: `font` 按 `font` 简写解析 (render 的 `styleSet` / `styleGet`, 不是字体时抛 / 拒绝 `SyntaxError`), 族名 (不分大小写) 相同且 `unicodeRange` 盖住 `text` 里某个字 (默认一个空格) 的面; `check` 在这些面都已加载 (一个没有也算) 时为真, `load` 加载它们. 不按 weight / style 挑面; `display` 不起作用. SVG `<text>` 的字体库也有这些面 (按字体文件自己的族名, 同 `@font-face` 的面).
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
    不是 CORS 请求而且请求地址或重定向后的最终地址有一个不同源就是不透明 (中间跳过别的源、首尾都同源的不算), 随 `loaded(id, bytes, opaque)`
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
- **XPath** (DOM 3 XPath 照 Chrome 现在的样子, acde-dom `dom/xpath/`): `XPathEvaluator` (能 `new`)、`XPathExpression`、`XPathResult` 三个接口,
  `Document` 上有 `evaluate` / `createExpression` / `createNSResolver` (返回传进来的节点, 照 DOM 标准). 分层: `syntax.ts` 词法和递归下降语法
  (XPath 1.0 的消歧规则, 缩写展开成完整的步, 函数元数在解析时查), `evaluate.ts` 把语法树编成闭包, `axes.ts` 十三个轴 (`namespace` 轴和 Chrome
  一样总是空), `functions.ts` 27 个核心函数, `values.ts` 四种值的转换, `model.ts` 节点集与文档序, `evaluator.ts` 是接口. 节点就是原生 id,
  属性是 `XAttr` (所属元素 + 下标, 一次求值里每个元素的属性只读一次 `attributesNS`), 结果里才换成 `Attr` (`attrFor`, 和 `getAttributeNode` 同一个
  对象); `Attr` 也能当上下文节点. 下面这些在 Chrome 里逐条对过 (同一个页面跑同样的探针): 前缀在建表达式时经解析器求出 (函数、带
  `lookupNamespaceURI` 的对象或节点); 解析器抛异常时报告出去、当作没有, 没有可调用的 `lookupNamespaceURI` 也当作没有, 前缀解析不出是
  `NamespaceError`; 解析器不是对象是 `TypeError`. 语法错是 `SyntaxError`, 求值时的类型错 (`count(1)`、`'a' | 'b'`、对数字取步) 是 `SyntaxError`
  「Type conversion failed while evaluating the expression.」; 没绑定的 `$变量` 是空字符串, 前缀解析不出的 `$p:x` 是 `SyntaxError`. 上下文节点是
  `DocumentFragment` / `DocumentType` 时 `NotSupportedError`; 结果类型先按 `unsigned short` 取模, 大于 9 时和 `ANY_TYPE` 一样取表达式自己的类型.
  没有解析器的表达式按字符串缓存编译结果 (64 个, HTMX 每次处理都用同一条). HTML 文档里不带前缀的名字只配 HTML 命名空间的元素, 不分大小写
  (`createElementNS` 建的 `DIV` 也配 `//div`); 别的命名空间要前缀且区分大小写; 属性名转小写后和 HTML 元素上没命名空间的属性比. `hx-on:click`
  这类带冒号的属性 (HTML 解析器和 `setAttribute` 给的都没有前缀) 的 `name()` / `local-name()` 都是整个名字. `lang()` 只看 `xml:lang`.
  性能: `//名字` 一次 `getElementsByTagNameNS` (文档里有 XML 文档或用 `createElementNS` 建过带大写字母的 HTML 元素 (`documents.mixedCase`) 时
  退成 `querySelectorAll('*')` 再逐个比), `//*` 一次 `querySelectorAll('*')`, `//x` 只在后面的谓词不看位置时并成 `descendant::x`; 文档序靠一次
  `querySelectorAll('*')` 建的下标排, 已知有序的步 (孩子、属性、单个上下文) 不排. 已知是元素的上下文不再问 `nodeType` (`Env.elementContext`),
  属性所属元素的命名空间只在按名字比属性时才问. 迭代器结果记下 `realm.ts` 的 `mutationVersion` (`mutated()`: 增删节点、`setAttribute` 类改属性、
  改文字都加一; 样式表、窗口大小和 `el.style` / `cssText` 改的内联样式不算, 和 Chrome 一样), 变了以后 `iterateNext` 抛 `InvalidStateError`;
  快照在求值时就包好对象, 之后删掉节点也还在. 测试 `js/dom/test/xpath.test.ts` (照 WPT `domxpath` 的题目自己写的: 轴、函数、比较、错误、结果类型、
  迭代器失效、`Attr`、解析器、HTML / XML 大小写、HTMX 2 的 `hx-on` 扫描、1 万个元素的性能和原生调用次数). 和 Chrome 不同的: 数字转字符串照
  XPath 1.0 不用指数 (Chrome 给 `1.00000e+21`、`1.00000e-7`); 从 `Attr` 出发的 `/` 是所在树的根 (照规范和 Firefox, Chrome 给那个 `Attr` 自己);
  计数器整个 realm 一个, 改别的文档 (DOMParser、`createHTMLDocument`) 也会让页面文档上的迭代器失效 (Chrome 按文档分).
- **XML 页面** (https://html.spec.whatwg.org/#read-xml, acde-dom `dom/page.ts` `loadPage`, render `Dom::parse_xml_document`): 从服务器取的页面
  (`PageSource.served`) 带着响应的 `Content-Type` 交给 `loadPage`; 类型的本质 (去掉参数、转小写) 是 XML MIME 类型 (`text/xml`、
  `application/xml` 或子类型以 `+xml` 结尾: `.xht` / `.xhtml` 的 `application/xhtml+xml`、`image/svg+xml` …) 时用上面的 XML 解析器解析成页面,
  别的类型和没有类型时照旧按 HTML. 页面这时是 XML 文档 (`Ids.page`, `document.contentType` 是那个类型): 页面里的节点 (之后建的、克隆的、
  `innerHTML` 解析的也是) 带 `IN_XML_DOCUMENT`, 属性名、`tagName`、选择器的类型名都区分大小写, `innerHTML` 用 XML 片段解析; `<style>` 里的
  CDATA 段就是样式文字, 照常渲染 (WPT `css/` 两千多个 reftest 的参考页 `ref-filled-green-100px-square.xht` 靠它画出绿方块). 不良构时页面只有
  一个 `parsererror` 元素. 按 HTML 再解析时页面回到 HTML 文档.
- **接口成员可枚举** (Web IDL 的 interface object / interface prototype object, acde-dom `core/host.ts` 的 `globals`): 接口是 `class`,
  class 的方法和取值器生来不可枚举, Web IDL 的常规操作、属性、常量和静态操作却是可枚举的 (zone.js 的 `patchClass` 靠 `for…in` 抄成员, #24).
  `globals()` 装一个接口时, 沿它的原型链和构造函数链 (停在 ES 内建对象前, 如 `DOMException` 停在 `Error.prototype` 前) 把每个字符串键、
  可配置、还不可枚举的成员改成可枚举 (`Reflect.defineProperty` 只给 `enumerable`); 中间不暴露的基类 (`Body`、`CodecBase`、`WebGLContextBase` …) 一样改,
  Chrome 里这些成员就在暴露的接口上. `constructor`、`length` / `name` / `prototype`、symbol 键 (`Symbol.toStringTag`、`Symbol.iterator`) 和不可配置的
  (`Location` 的 `valueOf`, 规范里不可枚举也不可配置) 不动.
  - 内部辅助不许用字符串键: 写 `#私有`、模块里的 symbol 键 (`[OUTPUT]`、`[ACCEPT]`), 或模块函数 (要碰 `#私有` 的在 `static {}` 块里给模块变量赋值, 如 `setTitlebarArea`).
    字符串键的辅助会跟着变成可枚举, 页面的 `for…in` 里看得见.
  - `globals()` 之后才加到原型上的成员 (`installDevice` 的 `getBattery`) 自己写 `enumerable: true`.
  - 全局对象上: 接口对象和命名空间 (`console`) 经 `globals()` 装, 不可枚举; `Window` / `WorkerGlobalScope` 自己的操作和属性 (`fetch`、`setTimeout`、
    `atob`、`alert`、`performance`、`indexedDB`、`caches` …) 经 `globalMembers()` 装, 可枚举, 同 Chrome; `installIndexedDB` / `installCaches` 自己分开装这两类.
  - 测试 `test/webidl.test.ts`: 一组成员的描述符对 Chrome; 装上全部可选的原生接口后, 每个接口链上没有不可枚举的字符串成员、没有 `_` 开头的成员,
    ES 内建对象的属性和新 realm 里一样; 用 zone.js 0.15 的页面里 `MutationObserver` 照常观察, `FileReader` 照常读.
  - 代价: 装上全部可选接口时改约 6500 个成员, V8 (node 26) 里 3–4 ms, 是测试夹具里装 acde-dom (求值加 `install`, 约 25 ms) 的 15% 左右.
    改法是只给 `enumerable` 的部分描述符, 已可枚举的 (常量) 先用 `propertyIsEnumerable` 跳过; 先取整份描述符再 `defineProperties` 慢几倍,
    攒成一张表一次 `defineProperties` 不比逐个快. 再省要在原生一侧做.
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
  - `DOMTokenList` (`classList`、`relList`): `list[i]` 同 `item(i)`, 超出长度是 undefined, `i in list`、`Object.keys` 照长度; 对象是构造时套上 `legacy` 的 Proxy
    (`attributes/tokens.ts`), 内部状态放在模块私有的 symbol 上, 不用 `#` 私有字段 (方法经 Proxy 调用时 `this` 是 Proxy).
  - 还没有: `document.<name>` 和 `window.<id>` (Document / Window 的具名属性)、`element.attributes.<name>` (`NamedNodeMap`)、
    `map.areas`; 解析器给的 form owner (错位嵌套时 `img` 和控件属于哪个表单) 不记, 一律按最近的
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
  - `Player::open(source)` (`Source::Bytes` 内存里的字节, `Source::File` 打开的文件, 或 `Source::Remote` 边下边读的网络来源 (见下「从后端和网络读」);
    后两种按字节范围读, 不整份读进内存) 探出 `Info {duration, width, height, audio, video}`, 每个轨一条读线程 (`acde-video` / `acde-video-audio`) 各自往
    有界队列里解: 视频 RGBA 帧 (领先 4 帧), 音频 48 kHz 立体声 f32 交错 (领先半秒). 两个轨分开读, 不会一个轨满了卡住解封装器让另一个轨饿死.
    `seek(t)`: 清队列, 两条线程都停下后由最后一条重启解码器. 消费方拉: `take_audio` (混音器线程)、`frame_at(t)` (取到时间的最后一帧,
    更早的丢掉)、`first_frame` (等第一帧, 给海报帧和尺寸).
  - Linux `gst.rs`: 先按开头的字节认容器 (MP4 / QuickTime 的 `ftyp`、Matroska / WebM 的 EBML、Ogg), 自己放解封装器
    (`qtdemux` / `matroskademux` / `oggdemux`), 不让 GStreamer 自己挑: 自动挑会把 HLS / DASH 播放列表之类交给会去取别的 URL (含 `file://`)
    的元素. 再保险一层: 管道里加进任何 Source 类或读 URI 的元素 (`deep-element-added`) 就整个拒绝. `giostreamsrc` 读来源
    (`gio_stream.rs` `SourceStream`: 自己的 GInputStream + GSeekable, 按位置读 `Source::read_at_until`, 文件是 `pread`, 只读解封装器要的那段;
    读和 seek 都看 `giostreamsrc` 给的 `GCancellable`: FLUSH seek 和停到 Null 时它取消, 等网络的读当场以 `Cancelled` 返回, 不卡住 seek 和停止.
    所以用的是 `giostreamsrc` 的随机读 (pull 模式), 不是 `appsrc`) → 解封装器 → 一个 `multiqueue` (一个轨空了它会给另一个轨多存, 两个轨交错远也不卡死) → 每个轨一个
    `decodebin3` (只剩解析和解码) → 视频 `videoconvert ! videoflip video-direction=auto ! videoconvert` 成 RGBA (旋转标签在这里转正), 音频
    `audioconvert ! audioresample` 成 F32LE 48 kHz 立体声, 各进一个 `appsink` (不按时钟, 最多 2 个缓冲). 解封装器发 `no-more-pads`、
    预滚完、要的轨都接上才报 Info. seek 是 FLUSH | ACCURATE, 目标前的帧和样本丢掉. 运行时要 gst-plugins-base / gst-plugins-good (MP4、WebM 解封装, Opus, VP8 / VP9) 和
    gst-plugin-va (硬解); H.264 / AAC 的软解是 gst-libav (经 Arch 的 GPL ffmpeg), Arch 包里是可选依赖.
  - macOS `apple.rs`: `AVURLAsset` 带 `AVURLAssetReferenceRestrictionsKey = ForbidAll` 开 (文件里引用别的文件或 URL 一律不跟), 不许走
    网络; 数据由 `AVAssetResourceLoader` 代理 (`AcdeMediaLoader`) 按字节范围从来源读 (`Source::fill_at`; 一次最多给 4 MiB,
    要到文件尾的请求也只给这么多, AVFoundation 再按剩下的范围要; 读失败以 `finishLoadingWithError` 结束, 不当成到了文件尾). 网络来源的请求不在代理的
    队列上读: 每个请求一条线程 (`acde-media-load`), 到了多少交多少 (每次 256 KiB 的 `respondWithData`), 请求被取消 (`isCancelled`、
    `didCancelLoadingRequest`) 时读当场停下. 播放器释放时先关掉来源 (`Remote::close`): `copyNextSampleBuffer` 拿着轨道的锁等数据, 不关的话停止要等
    那段数据到了才拿得到锁. seek 不打断等着的读: 一个加载请求以 `finishLoadingWithError` 结束后, 这个 `AVURLAsset` 往后的 reader 不再向代理要数据,
    再也出不了帧 (实测, `tests/media_stream.rs` 的 seek 测试), 所以 seek 等旧位置那次读拿到数据 (网络在走时很快) 再重建 reader; 网络停住时 seek 也停住,
    直到数据来了或元素关掉. `AVAssetReader` 解出
    BGRA 帧 (拷出时换成 RGBA, 按轨道的 `preferredTransform` 转 90 / 180 / 270 度) 和 LPCM; seek 是取消旧的
    reader 按时间范围新建. AVFoundation 只认 MP4 / QuickTime: WebM 在 macOS 上打不开 (Safari 自己解析 WebM, 这里没有).
    - 每个轨一个 `AVAssetReader`, 只挂这个轨的输出, 两者放在这个轨的一把锁里, `copyNextSampleBuffer` 全程拿着这把锁.
    - `cancelReading` 只在拿着这把锁时调 (停止、seek、reader 释放): 它当场拆掉 reader 里的 FigAssetReader 和它的信号量,
      另一条线程这时若正等在 `copyNextSampleBuffer` 里, 就会用到已释放的内存.
    - 两个轨不共用 reader, 停止时每个轨只等自己那一次读返回, 不牵扯另一个轨.
  - `<video>` (acde-dom `dom/media.ts` `HTMLVideoElement`, src/host `audio/mod.rs` `openVideo` / `present`, `audio/video.rs`): 和
    `<audio>` 共用 `HTMLMediaElement` 和混音器. `openVideo` 在线程 `acde-video` 里开 `Player`、等第一帧, 再把 `VideoSound` 交给这个 web 的
    混音器 (`Cmd::AddMedia`, 混音器的 `MediaSource`): 有声音时媒体时间跟着放出去的声音走 (解码跟不上就停在那里等), 没声音或声音轨先完了
    按混音器的时间走 (解码跟不上时不走: `Player::starved`, 有的轨队列空了又还没解完, 含 seek 后还没出帧; 所以等网络或解码时不跳过那一段), 到 `duration` 就结束 (`ended`). 帧在页面的动画帧里交 (`presentVideos`, 在播或刚 seek 的视频才要帧): `present`
    取到媒体时间为止的最后一帧 (seek 后先交新位置的第一帧, 看 `Player::epoch`), 写进每个视频两张轮流用的 `GpuImage` 里的一张
    (`Picture`, `Gpu::upload`: 写进纹理后立刻空提交一次再 `poll`, 所以上传的暂存缓冲交给 GPU、用完就收回, 不靠别人提交; 以前每帧 3.6 MB (720p)
    的暂存在没人出帧的窗口 (无窗口模式) 里一直攒着, 有窗口时也要等出帧才成批放掉, RSS 在 0.3 GB 和 1.3 GB 之间来回). 轮流用两张是为了让每帧的
    画面是另一张图: 损坏区按绘制命令比较, 同一张图的新内容在命令上一模一样, 以前除了第一帧都不重画, 屏幕 (和 `shot`) 一直停在第一帧. 交给 render
    `Dom::video_image`: 节点的画面 (帧像素坐标, blitz 按 `object-fit` / `object-position` 放进内容框,
    UA 样式 `object-fit: contain`) 加固有尺寸 (`set_video_size`, 变了重排; 没有帧时是 300×150). `videoWidth` / `videoHeight` 在
    `loadedmetadata` 时就有; 之后帧尺寸变了发 `resize` (`readyState` 是 `HAVE_NOTHING` 时不发, 照标准). `canPlayType` 按 `acde_media::TYPES`
    (平台能开的容器). 换源 / 去掉 `src` 清掉画面 (`clearVideo`); 播放器释放 (`Player` 的 drop) 在单独线程里停解码器, 不卡混音器和 JS.
  - 视频从哪读 : 同源的本地资源 (包内文件、借出的目录, 如壁纸页的 `/media/`) 按文件开: JS 把地址交给 `openVideo(media, node, url)`,
    src/host `dom.rs` `open_asset` 用和 `fetch` 同一个 `Assets::file` 找文件 (解开符号链接后核对仍在目录里), 打开后交 `Source::File`,
    播放时只按范围读要的部分, 1 GB 的壁纸视频不再整份进内存. 只对页面同源的地址这样开 (应用 scheme 的页面看主源的包里文件是跨源的, 走下面的 CORS 那条路,
    不过就打不开, 所以画进画布的视频帧总是干净的, 见 `docs/agents/graphics/render.md`「origin-clean」). 找不到时 `openVideo` 同步回 `null`: 地址 `fetch` 会发到应用后端或网络的
    (`route` 给出 target: 后端路径、`localhost:<port>`、别的主机) 按下一条边下边读; `blob:` / `data:` 和开发工具 `route` 拦了的地址 (让假的回应生效)
    仍经 `fetch` 整份取来再交字节. 按文件开的不经 `fetch`, 所以不出现在网络记录里. `file:` 地址的视频还没有 (`fetch` 不给 `file:`).
    `<audio>` 走同样三条路 (包里的文件 `openMedia(media, url)` → `Source::File`, 后端和网络 `openRemote(…, sound = true)`, 别的整份取来的字节),
    解码见下一条.
  - `<audio>` 的解码 (src/host `audio/decode.rs` `player` / `Sound`): 和视频同一个 `Player` (读线程、有界队列、seek), 后端是 symphonia:
    `Source` 套一层 `Read + Seek` (`Reader`, 按位置 `read_at`, 有长度才算能 seek) 交给 symphonia, 读线程解码、转成立体声、Hermite 重采样到
    48 kHz (`Resampler`, 跨包接着算) 后进队列, 混音器 (`VideoSound`) 只从队列拿, 拿不到就等 (时间不走), 所以等网络或磁盘的读永远不在
    `acde-audio` 线程上, 一个卡住的来源不耽误别的声音 (单元测试: 一个永远不回答的来源开着时, 另一个声音的每个 quantum 都在 20 ms 内渲染完).
    以前 (`MediaStream`) 整份字节在内存里、在混音器线程上解. seek 先按字节位置粗跳到目标前 1 秒 (`SeekMode::Coarse`; symphonia 的 MP3 精确 seek
    是从当前位置往后一帧帧读, 跳到一小时后要读完中间的字节), 落点在目标之后时才改用精确 seek, 再丢掉到目标为止的样本. 时长: 容器给的帧数,
    没有时只对内存里的字节扫一遍 (流着读的不扫, 是 NaN).
  - 从后端和网络读 (libacde #22; src/media `remote.rs` `Remote`, src/host `audio/mod.rs` `openRemote` / `remoteFailed` / `mediaStatus`、`backend.rs`
    `mediaRequest` / `mediaAccept`, acde-dom `media/remote.ts` `RemoteLoad`): 后端放的几 GB 的片子 (Jellyfin 的直接播放) 不再整份进内存.
    `Source::Remote` 只管按字节范围读、缓存和回执, 请求由给它的 `Opener` 发 (`open(请求号, 起点)` / `cancel(请求号)`), 回答经 `answer` / `chunk` /
    `end` / `failed` 交回; `start` 发第一个请求 (从 0 起).
    - `Remote` 是一个按字节读的来源: 解码线程 `read_at(offset)` 要哪段, 它就看缓存里有没有; 没有就等正在下的那个请求 (要的位置在它已到的位置之后
      `near` (2 MiB) 以内), 否则发新请求 `Range: bytes=<offset>-`. 缓存是一块块 (最大 256 KiB) 按位置放的字节, 合计超过 `kept` (64 MiB) 时按最久没读的
      扔, 每个请求还没被读到的那段 (读的位置到已到的位置) 不扔. 每个请求最多领先读的位置 `ahead` (24 MiB): 到了就不回执那一块
      (`FetchClient` 的事件要回执才往下读, 所以 socket 那边也停了, 内存里另外最多是 `FetchClient` 的一批 1 MiB), 读的人追到差 `resume` (20 MiB) 时
      再回执. 同时最多两个请求 (AVFoundation 两个轨各读各的位置, 交错差得远的文件两边都不来回重开); 再要第三个时取消最久没用的, 0.5 秒没人读的请求
      在开新请求时取消. 取消就是丢掉扣着的回执、此后的块都不收, 再经 `Opener::cancel` 告诉页面停掉那次 `exchange`.
    - 第一个回答定长度和能不能按范围读: 206 看 `Content-Range` (起点不能在要的位置之后, 总长不能变, 变了就是错误「the media changed」); 200 看
      `Content-Length`, 有 `Accept-Ranges: bytes` 时先当能按范围读, 后来的范围请求又回 200 就当不能. 不能按范围读的服务器: 往后的读等那一个回答流过去,
      往前的 (已经扔了的) 从 0 重新要. 带 `Content-Encoding` 的回答拒绝 (压缩过就没有字节范围). 没有长度的 (分块传输、没有 `Content-Length`) 照常边读边扔,
      回答完时的位置就是长度. `len` 不等: 第一个回答没有长度就回 `Unsupported`, Linux 的 `giostreamsrc` 于是当大小未知, 照流着读 (和 Chrome 放没有
      长度的回答一样). AVFoundation 要先知道长度, 用 `measure`: 这时那个回答不按领先量停, 一直读到完, 从 0 起超过 `kept` 还没完就是来源的错误
      (「the server gives no length, and the media is more than the 64 MiB a stream may keep」, Safari 对不能按范围读的视频服务器也是不放). 缓存在哪种情况下
      都不超过 `kept` (多一块): 扔不动 (剩下的全是还没被读到的) 时也不回执, 下载停住, 等读的人往前走.
    - 出错: 第一个回答前的错误、回答被拒 (状态不是 200 / 206、`Content-Range` 不对、长度变了) 是整个来源的错误; 之后的连接断开或回答提前结束 (短于
      长度) 只结束这个请求, 读的人再要时从断的地方重发; 连着 3 次一个字节都没带来才算错误. 来源的错误让等着的读失败, 播放器报错, 元素是 `MEDIA_ERR_NETWORK`.
      `close` 永久关掉 (取消全部请求, 扔掉缓存), `read_at` 的 `stop` 闭包 (GStreamer 的取消、
      AVFoundation 请求的取消) 每 25 ms 看一次.
    - 每个请求都走页面 `fetch` 的那条路, 来源本身不能发请求: `Remote` 要字节时经 `openRemote` 给的回调 (`onRequest(0, 请求号, 起点)`) 告诉页面,
      `RemoteLoad` 用 core/net 的 `exchange` (和 `fetch` 同一个: 路由、cookie、`acde-window` 等运行时写的头、应用 scheme、跟重定向、CORS、网络记录
      (类型 `Media`)) 发 `GET` 带 `Range`, 只是传输换成 `backend.mediaRequest`: 原生层把回答的头交页面, 体不交页面, 页面 (`exchange` 过了 CORS、不是重定向)
      在 head 回调里调 `mediaAccept(id)`, 原生层这时才把原始的头 (含 CORS 不让页面看的 `Content-Range`) 交给 `Remote`, 之后的块直接进缓存, 结束和
      错误再给页面. 所以重定向的回答和 CORS 不过的回答都进不了解码器, 字节也到不了页面. 模式和以前 `fetch(url)` 一样是 `cors` (`crossorigin="use-credentials"`
      时带凭据, 整份取的那条路也一样): 所以每一帧都过了 CORS, 画布可以读; 不照浏览器按 no-cors 放跨源视频, 跨源视频要服务器给 CORS
      (画布的污染见 `graphics/render.md`). `Range` 是 CORS 安全名单里的头 (见 `backend.md`「路由」), 跨源的范围请求不先发 `OPTIONS`.
    - 元素 (`dom/media.ts`): 开着网络来源时每 250 ms 问一次 `mediaStatus` (收到的字节、长度、在不在下、读的人是不是在等网络且播放器没东西可放、
      错误、缓存里的字节段): 有新字节就发 `progress` (第一次立刻, 之后至少隔 350 ms); 下载停了 (领先够了或下完) `networkState` 从 LOADING 变 IDLE 并发
      `suspend`, 又开始下回到 LOADING; 在下却 3 秒没有新字节发一次 `stalled`; 播放器等网络时 `readyState` 降到 `HAVE_CURRENT_DATA` 发 `waiting`,
      数据到了回 `HAVE_ENOUGH_DATA` 发 `canplay`、`canplaythrough` (在播时再发 `playing`); 来源出错时 `error` 是 `MEDIA_ERR_NETWORK`. 暂停且不下也不等时
      不再问, `play()` 和设 `currentTime` 时接着问. `buffered` 是缓存里的字节段按长度线性换成时间 (近似: 码率不均匀时和真正的时间范围有出入;
      没有长度或时长时照旧给 `[0, duration]`), `seekable` 是 `[0, duration]` (不能按范围读的服务器也能 seek, 只是从头再下).
    - 量过 (Mac M3 Pro, 本机 unix socket 后端, `tests/media_stream.rs` 的 `big`, debug 构建, 1280x720 30 Mbps H.264 + AAC, 只量原生的
      `Remote` + `Player`, 不含页面): 907 MB 的文件整份取 (以前的做法) 首帧 3344 ms、峰值 RSS 1.88 GB; 边下边读首帧 253 ms、峰值 194 MB.
      4.5 GB 的 (20 分钟, moov 在前或在后都一样) 边下边读首帧 252 / 272 ms、峰值 199-203 MB, seek 到 19:00 出帧 69 ms, 到出帧为止传了 15-20 MB
      (之后半秒内领先的部分补到 60 MB 左右); 整份取要两倍文件大小的内存, 没量. 整个运行时 (`scripts/media-stream`, debug 的 `acdev-win serve`, 机器上还有别的
      任务): 907 MB 的以前到 `loadeddata` 5433 ms、峰值 RSS 3203 MB, 现在 314-414 ms、出第一帧时 RSS 262-268 MB, seek 到 3:00 交出新位置的帧 67-73 ms;
      4.5 GB 的 307-311 ms、270-278 MB, seek 到 19:00 65-111 ms (到那时后端发了 10-11 MB). 连播 3 分钟 (12-04, 修了出帧的上传和损坏区之后):
      907 MB 的 RSS 249-369 MB、4.5 GB 的 323-361 MB、应用包里的 4.5 GB 213-283 MB, 一直平; 修之前同样 3 分钟在 0.3 和 1.2 / 3.0 / 2.4 GB 之间来回,
      画面停在第一帧. 2 小时 128 kbps 的 MP3 (115 MB) 用 `<audio>` 流着放: 206 ms 开始、峰值 217 MB, seek 到 1:59:00 46 ms、传了 1 MB; 以前整份取: 390 ms、
      峰值 632 MB、之后一直 384 MB.
  - 解析出来的 (`loadPage`、`innerHTML` / `outerHTML` / `insertAdjacentHTML`) 和克隆出来的 (`cloneNode` / `importNode`) `<video>` /
    `<audio>` 有 `src` 或 `<source>` 就自己开始加载 (标准: 设了 `src` 就跑加载算法), `preload="none"` 且没有 `autoplay` 时发 `loadstart` 和
    `suspend` 后停在 `NETWORK_IDLE`, 等 `play()` 再取. 还没有: 海报图 (`poster`)、文字轨、MSE.
  - seek (`currentTime` / `fastSeek`): `seeking` 变 true 并发 `seeking`, 之后每 16 ms 问一次 `mediaSeeked`: 原生在 `media(…, Seek)` 时记下播放器的
    `epoch`, 混音器线程真的 seek 了 (epoch 变了) 且新位置有了数据 (`Player::seeked`: 没有在等的 seek, 每个轨的队列有东西或已解完, 或者出错了)
    才答 true, 这时 `seeking` 变回 false, 发 `timeupdate` 和 `seeked`, 和浏览器一样. seek 没完又 seek 的, 只给最后一个发 `seeked`.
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
  (`core/event.ts` 的派发、`core/host.ts` 的 `guarded`) 再上报, 接住之后拿不到它的抛出位置 (V8 只在原生 `TryCatch` 的
  `v8::Message` 里有), `lineno`、`colno` 是 0; 浏览器能给出这个位置.
- **Web Worker** (专用 worker; src/host `worker.rs`、`envelope.rs`, acde-dom `core/worker.ts` (页面一侧的 `Worker`) 和 `worker/` (worker 的全局),
  页面胶水 `page/src/webworker.ts` 打成 `acde-runtime:/webworker.js`):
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
  - 限制: 一个页面同时跑的 worker 最多 64 个, 多出来的排队, 前面的结束了才起 (Firefox 也是排队); 页面和它的 worker 之间在路上 (发出还没送达)
    的消息合计最多 1 GiB, 超了 `postMessage` 抛 `DataCloneError` (和 Chrome 序列化内存不够时一样). 页面有堆上限 (`heapMb`) 时, 它的 worker
    合起来另有一份同样大的堆预算: 每个 worker 起时先领 16 MB (剩的不到 8 MB 就不起, `Worker` 上发 `error`), 堆快满时 (V8 的 near-heap-limit
    回调; 记账是 `HeapShare`) 再从预算里领当前的一半 (至少 8 MB), 领不到就只停这个 worker (报 `memory`), 结束时还回去; 所以一个 web 连同 worker 最多用两份 `heapMb`. worker
    线程的 CPU (包括已经结束的) 算进这个 web 的 `cpuMs`.
  - 对 Chrome: 同一页测试 (早到的消息、`name` / `location` / `navigator`、worker 里 `fetch` 和 `importScripts`、Float32Array 转移 300 次来回、错误
    事件、`close`、模块 worker、`blob:` worker 里跑 wasm、`terminate` 打断死循环、各种拒绝) 结果一致; 256 KB 转移来回一次 0.016 ms (Chrome 0.017).
  - 还没有: 把 `MessagePort` 转给 worker (抛 `DataCloneError`)、`SharedArrayBuffer`、克隆 `WebAssembly.Module`、worker 里的
    WebGPU / IndexedDB / Cache API / cookie、`OffscreenCanvas` 的 `webgpu` 和 `bitmaprenderer` 上下文、嵌套 worker、`importScripts` 页面建的 `blob:` URL
    (`NetworkError`)、worker 里的同步 XHR; DevTools 看不到 worker (没有 worker 目标, Network 面板不记它的请求), dev 的 console 记录不含 worker 的输出.
- **iframe** (src/host `iframe/`, acde-dom `dom/iframe/`, 页面胶水 `page/src/iframe/`):
  - 每个连进文档的 `<iframe>` 一个子文档, 跑在父页面起的自己的线程上 (`acde-frame`, 8 MiB 栈), 自己的 isolate、
    事件循环和渲染文档; 名字 `<web>/iframe-<n>` 进日志. 元素连进文档 (插入或解析出来) 时 `iframes.open(元素, {url, srcdoc})` 起, 断开时 `close` 停,
    父页面结束时全部停. 最多嵌套 8 层, 再深的不加载 (日志里记一条).
  - 子文档和父页面用同一个页面胶水 (`worker.ts` 的入口按 `init.kind` 分到 `bootFrame`), 它的 `Platform` 是 `iframe/window.rs` 的 `Embedding`:
    认领到的窗口不是宿主窗口, 尺寸是 `<iframe>` 内容盒的大小 (CSS 像素取整, 缩放同父页面), 事件从一个 `Inbox` 来.
  - 来源: 有 `srcdoc` 用它; 否则 `src` 按父页面的基地址解析 (见上面「相对地址」), 应用自己的文件直接读, 别的地址 `fetch`; 都没有是空文档.
    子文档没有 `sys`, 也不注入 `acde:` 模块和后端; 主题、语言、`navigator` 取父页面启动时的值.
  - 画面: 子文档出的帧由父文档的 render 取走, 画在 `<iframe>` 的内容盒里; `requestAnimationFrame` 和 CSS 动画跟父页面的帧走, `<iframe>`
    内容盒变了时子页面收到 `resize` (见 `docs/agents/graphics/render.md`「嵌套文档」).
  - 输入: 父页面的页面胶水 (`page/src/iframe/input.ts` 的 `FrameInput`, `Host` 每批事件先过它) 把落在 `<iframe>` 上的指针事件 (移动、按下、
    抬起、滚轮) 换成子文档内容盒里的坐标 (`iframes.input`, Rust 按父文档的排版换算, 含 CSS 变换), 投进子页面的 `Inbox`, 父页面不再派发; 在子文档里按下后
    抬起之前的事件都给它 (隐式捕获). 指针移进 `<iframe>` 时父页面收到一次离开, 移出时子页面收到 `pointerleave`. 按下时父页面把焦点给 `<iframe>` 元素,
    焦点在 `<iframe>` 上时键盘事件给子页面 (父页面照样记修饰键). 子页面起来时不活动; `<iframe>` 是活动窗口里的焦点时子页面收到 `activate`, 否则
    `deactivate` (acde-dom `dom/focus.ts` 的 `activeHooks`), 所以子页面的 `focus` / `blur` 事件和 `document.hasFocus()` 跟着走. 悬停、光标和滚动在渲染一层
    转给子文档, 见 `docs/agents/graphics/render.md`「嵌套文档」.
  - 父子之间 (src/host `iframe/link.rs`, acde-dom `dom/iframe/remote.ts`): `iframe.contentWindow` 和子页面的 `window.parent` / `top` 是
    `RemoteWindow` (只有跨源 `WindowProxy` 那几样: `postMessage`、`focus`、`blur`、`closed`、`window` / `self` / `frames`、`parent` / `top`、`length`).
    `postMessage(消息, targetOrigin 或 {targetOrigin})` 当场用宿主的结构化克隆 (`host.serialize`) 写成字节, 目标的源和 `targetOrigin` 不符
    (`/` 是自己的源, `*` 不限) 就丢掉, 再经 Rust 投到对方线程 (父到子经 `iframes.post`, 子到父经 `iframes.postParent`; 子页面 `onParent`
    之前到的先排着), 对方在全局上发 `message` (`origin` 是发送方的源, `source` 是对方的 `RemoteWindow`), 读不回来发 `messageerror`.
    子文档的 `load` 事件之后父页面的 `<iframe>` 上发 `load`. 子文档的源: `src` 的源, `srcdoc` 和空文档继承父页面的源.
  - 导航: 连着的 `<iframe>` 改了 `src` / `srcdoc` 就换子文档 (旧线程停掉, 同一个 `<iframe>` 起新的, `contentWindow` 还是那个对象). 子页面自己导航
    (`location` 赋值、`reload()`、链接) 交给父页面 (`postParent('navigate')`), 父页面照新地址给这个 `<iframe>` 换子文档 (`src` 属性不变),
    新文档加载完同样发 `load`; 链接和 `window.open` 要开新窗口 (`target` 是 `_blank` 这类) 交给父页面 (`postParent('open')`), 父页面照「新窗口」以 noopener 开. 嵌套文档在父文档的 render 里按挂上的先后编号,
    旧子文档摘下时不会摘掉同一个 `<iframe>` 上的新子文档 (`Cmd::Unnest` 带编号).
  - `sandbox` (最小支持, 照开子文档时的属性值, 之后改了下次导航才算): 没有 `allow-scripts` 时子文档不跑脚本 (`<script>` 不执行, `on…` 属性不编译;
    acde-dom 的 `env.scripting`); 没有 `allow-same-origin` 时子文档的源是不透明的 `null` (`window.origin`、它发出的 `message` 的 `origin`;
    父页面只有 `targetOrigin` 为 `*` 的消息送得到; `location.origin` 照规范仍是地址的源); 没有 `allow-popups` 时它要开到别处的链接被丢掉.
  - 还没有: 输入法的提交和预编辑、拖放、指针锁定转给子页面; `postMessage` 的转移列表 (照常克隆, 不分离)、`MessagePort`;
    嵌套两层以上时子页面的 `top` / `parent.parent` 是它的父页面; `frameElement` 是 null; `contentWindow.location`; 子文档的历史 (`history` 只记它自己的, 父页面的后退不经过它)、`beforeunload`; `sandbox` 的其余标志 (表单、模态框、指针锁定、下载、顶层导航) 和继承给更深的子文档、不透明源对存储和 `fetch` 的限制; 子文档的图层 (毛玻璃等) 压平成一张图;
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
  `CryptoKey`. 算法: RSASSA-PKCS1-v1_5、RSA-PSS、RSA-OAEP (哈希 SHA-1/256/384/512, 模长 1024–16384 位且是 8 的倍数才能生成, 导入收 256–16384 位)、
  ECDSA 和 ECDH (P-256 / P-384 / P-521)、Ed25519、X25519、AES-CTR / AES-CBC / AES-GCM / AES-KW (128/192/256 位)、HMAC、SHA-1/256/384/512、HKDF、PBKDF2;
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
    `CryptoKey` 能结构化克隆 (postMessage、IndexedDB): `clone.ts` 的 `sealedSerializable` 让序列化走 `cloneHooks` 的第三个参数 (只有原生一侧拿得到的
    `write`), 原型上的标记函数只抛 `DataCloneError`, 页面拿不到密钥字节; 别的对象伪造的 `CryptoKey` 载荷也报 `DataCloneError`.
  - 原生一侧 (`src/host/crypto/`): `digest(name, data)` 和 `run(op, request)` 两个方法, 都返回 `Later`, 在 `acde-crypto` 线程池 (2 个线程) 上算.
    `op` 是 `generate` / `import` / `export` / `encrypt` / `decrypt` / `sign` / `verify` / `derive`, `request` 是一个对象 (`alg`、`hash`、`curve`、`key` (密钥材料)、
    `data` 等). 失败是带 `code` 的错误, `code` 是 DOMException 的名字, JS 换成 `DOMException`. 每次操作从 DER 重新解析密钥 (RSA 私钥每次做一遍校验和预计算).
    全部用 RustCrypto 的包 (纯 Rust; `aes` / `cbc` / `hmac` / `sha1` / `sha2` 原来就有): `ctr`、`ghash` (AES-GCM 由 `ghash` + `ctr` 照 SP 800-38D 拼出来,
    因为 `aes-gcm` 包的 nonce 长度是类型参数, WebCrypto 的 IV 长度任意; 单元测试对 NIST 的向量, 包括 96 位以外的 IV)、`aes-kw`、`pbkdf2`、`hkdf`、`p256` / `p384` /
    `p521`、`rsa`、`ed25519-dalek` (`verify_strict`: 小阶点和非规范的 R 都验不过, 同规范)、`x25519-dalek` (全零的共享密钥是 `OperationError`)、
    `pkcs8` / `spki` / `sec1` / `der` (DER 的读写, `asn1.rs`). ring 只在 rustls 里, 做不了 RSA 生成、OAEP、导出私钥、AES-CBC/CTR/KW、P-521, 所以没用.
    签名和密钥协商的包暂用上一代 (`p256` / `p384` / `p521` 0.13、`rsa` 0.9、`ed25519-dalek` / `x25519-dalek` 2, 摘要另用 `sha1_prev` / `sha2_prev`
    0.10、随机数用 `rand_core_prev` 0.6): acdes 同时链接 `ironrdp-server` 0.13, 它的 `picky` 预发布版钉住这几个包的候选版, 和新一代正式版排不进同一张依赖图
    (#51); `picky` 和 IronRDP 用新一代发版后换回. 这期间的限制: `rsa` 0.9 有 RUSTSEC-2023-0071 (Marvin 计时攻击, 主要威胁替远端解密的服务器);
    OAEP 的 `label` 只收 UTF-8 文本, 不是的报 `OperationError`; ECDSA 的摘要比曲线的域短时先在左边补零 (`ecdsa` 0.16 不收短于半个域的摘要, 如 P-521 配 SHA-256).
  `crypto.subtle` 是 `Crypto` 原型上的取值器, 每次同一个对象 (`[SameObject]`); `new Crypto()` / `new SubtleCrypto()` / `new CryptoKey()` 是 `TypeError: Illegal constructor`.
  `crypto.getRandomValues` 照 WebIDL 只收不共享、不可变长的 `ArrayBufferView`, 不是整数数组 (Float16/32/64、DataView) 是 `TypeMismatchError`, 超过 65536 字节是
  `QuotaExceededError` (那个接口, `quota` / `requested` 为 null); 方法和取值器都查 `this`. 还差: 全局的 `crypto` 是数据属性, 不是 `Window` / `WorkerGlobalScope` 上的取值器 (`performance` 等也一样).
  页面和 worker 都有 (`installCore`).
- **压缩流** (acde-dom `core/streams/compression.ts` 的 `CompressionStream` / `DecompressionStream`, src/host `compression.rs` 的 `COMPRESSION` 表): 格式是 `gzip`、`deflate`、
  `deflate-raw`, 别的在构造时抛 `TypeError`. 每个流在原生一侧开一个 flate2 的编码器或解码器 (`open`, 线程局部的表里按编号存), 每块经 `push` 交过去,
  当场拿回已经产出的字节 (空的不入队), 结束时 `finish` 取出剩下的并关掉; 数据损坏、被截断或结束后还有多余字节时 `push` / `finish` 报 `TypeError`,
  流随之出错, 原生一侧同时关掉; 流被取消 (transformer 的 `cancel`) 时 `close`. 表在 `host.compression` 上 (`host::object`),
  页面和 worker 都有.
- **还没有**: Shadow DOM 只有样式的封装 (见 `docs/agents/web/wrappers.md`「ShadowRoot」): 影子根的孩子和宿主的 light 孩子按原生顺序排版、没有 slot 的分配和事件的重定向, `querySelector` 不分树; 规则的 `style` (`CSSStyleRule.style`) 是一份拷贝, 改它不回写表; 节点被别的文档收养 (`adoptNode`、插进别的文档) 时影子根的 `adoptedStyleSheets` 不按规范清空; XML 文档里的样式表处理指令 (`<?xml-stylesheet?>`)、从文件读的页面 (`PageSource.html`) 只认 `.html` 入口 (`.xhtml` 文件不按 XML 解析)、页面按响应的字符编码解码 (现在总按 UTF-8)、`speechSynthesis`; `<select>` 的 `appearance: base-select` / `::picker(select)`、`<datalist>`、Storage Buckets、`SharedWorker` 和 Service Worker、`crypto.subtle` 的 Ed448 / X448 和 `modern-algos` 草案的算法、全屏、`:target`、WebGL 版的 `OffscreenCanvas`; 从别的主机 `import` ES 模块 (`modules.rs`; `blob:` 和 `data:` 模块可以: `compile_graph` 经 `host.setModuleBytes` 登记的 acde-dom `moduleBytes` 同步取字节, 只认 JavaScript MIME 类型, 和 fetch 走同一个 `inline`).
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
