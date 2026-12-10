# 应用后端

启动器用共享的 `Manifest.app` 校验构建包，`AppBackend` 把入口交给 libacde 的独立 V8 isolate。已安装的应用和开发模式使用同一条启动路径。

- `acde.apps[].backend` 只收 `entry`、`port`、`lifetime`、`env`。入口是 `/app/<id>/backend/<module>.mjs` 或 `.js`，经
  `acde.assets` 的 `/app/<id>/backend/` 前缀从包内读取。TS 由构建工具编译。相对 ESM 限于后端资源；裸依赖只在该后端自己的
  `.acde-pm` 图解析，按 `acde`、`import`、`module`、`default` 条件选择入口。
- 后端默认导出 `{ fetch(request), shutdown? }`，fetch 返回 `Response` 或其 Promise。运行时提供 Request、Response、Headers、流、
  URL、TextEncoder、TextDecoder 和计时器。HTTP 路由含窗口号、状态、响应头和无损字节，响应体按下游消费速度交付。
  `port` 是应用内部的逻辑端口，默认 3000。此入口支持 HTTP 和 EventSource，WebSocket 升级暂不支持。
- 启动器把专用路由交给所属窗口。普通页面及其 Web Worker 只能用 HTTP 路由；后端资源目录及其包图不进入页面资源表。
- `window` 由每个窗口分别起停；`app` 在同一宿主进程的窗口间共用、关掉最后一个窗口后停；`self` 可在零窗口时保留，
  退出时通知会话。页面的 `location.reload()` (含 `acde:window` 的 `reload()`; 应用窗口不接 F5 / Ctrl+R) 重起 `window` 后端，
  不动 `app` / `self` 的。同源的跨文档导航 (`location` 赋值、链接、遍历到别的文档的条目) 只换页面，后端留着，没在跑时起它:
  页面发 `window.reload` 时第三个参数是 `{navigation: true}` (`js/page/src/webapp.ts` `NAVIGATION`)，启动器 `BackendReload.ofPage`
  认成原因 `navigation`，`BackendReload.apply` 一处决定。否则加载页等后端就绪再跳的应用会一直转，后端内存里的登录会话也丢。关闭时后端的 `signal` 先 abort，接着等可选的 `shutdown`，最多 3 秒。窗口和应用后端异常退出后等 500 ms 重起，
  一分钟内第 4 次停止重起，直到应用重载。
- 发给后端的请求 (页面的 `fetch` 和窗口要的文档) 在后端调 `ready` 以前等着 (src/host `app_backend` 的 `Route::ready`): 后端还在跑模块顶层、
  正在关或在 500 ms 的重起间隙都接着等, 最多 300 秒, 等满 10 秒在日志里记一次 `not ready after 10 s`. 启动器不会再起它时
  (一分钟第 4 次停、`self` 后端自己退出、窗口关闭、起不来) 经 `endAppBackend` 告诉运行时, 等着的请求马上失败, 原因带上一次怎么停的
  (`exited with code 4`、`was stopped`); 从没起过的路由直接失败. 停一个正在等计时器或 I/O 的后端要等到它下一次跑 JS (j8 的终止只在执行时生效),
  所以冷启动途中重载的窗口要等旧后端的那个计时器到点.
- 请求还没答完后端就停了: 页面照标准得 `TypeError: Failed to fetch` (已给了响应头的是响应体流出错), 控制台警告写清是哪个请求、后端怎么停的和停在哪一步
  (`GET /api/x: the app's backend: the application backend exited with code 3 before it answered`, 已开始回时是 `in the middle of its response`;
  后端自己的 `fetch` 在回到一半时出错是 `failed (its log has the error)`). 原因取自 `Endpoint` 的 `ended`, 在清 `pending` 以前记下.
- `acde:backend` 只在后端可导入。 `info` 提供应用 ID、入口、运行时 PID、平台、架构、包根、数据目录和清单声明的环境。
  环境值中的 `${ACDE_APP_DATA}` 展开到应用持久目录。 `data` 的读、写、列目录和建目录相对自己的持久目录，链接不能跳到别的目录；
  历史应用的数据由用户选择导出后导入。 `call` 支持启动器原有的同应用操作，文件选择仍检查 `fs.paths`。
- `spawnWorker(new URL('./workers/…', import.meta.url), args, events)` 只执行已打包在后端 `workers/` 的本机程序。
  stdout、stderr 是独立二进制流，按序等待 `write` 后可用 `closeStdin` 发 EOF；`exited` 在输出派发后给退出码和信号。
  `terminate` 和后端回收负责清理这一进程组或 Windows 作业对象 (worker 退出、后端退出或重起时整组 SIGKILL); worker 起的进程自己
  `setsid` / `setpgid` 换了组的不在内 (Windows 作业对象里的都在)。原生代码以宿主用户权限运行。
- 后端宿主烟测 `cargo test --locked -p libacde --lib native_application_backend` 检查同源二进制 RPC、包图、持久路径和真实原生 worker。

- **路由**: 页面的 `fetch` / `XMLHttpRequest` / `WebSocket` / `EventSource` 都由这个 web 自己的线程发 (src/host `backend.rs` 的 `natives.backend`,
  每个 web 都有 → runtime `fetch/` `FetchClient`: ntex 的 HTTP / WebSocket 客户端, I/O 在 `acde-rt` 线程; acde-dom `core/net/index.ts` 的 `route`). 去哪:
  - 同源资源 (GET / HEAD) → 按最长前缀在包目录和借出的目录里找 (src/host `dom.rs` `Assets::file`, 模块和 source map 也走它): 和渲染器的资源一样
    解开符号链接后核对仍在那个目录里 (`render/net.rs` `within`; 借出目录里指向外面的链接也这样挡住), 不在就当没有.
    以 `/` 结尾的地址 (含根 `/`) 是那个目录的 `index.html`, 没有再找 `index.htm` (`resource_file`, 首页同样核对 `within`, 点开头的目录不给), 类型是 `text/html`;
    不带 `/` 的地址没有文件、而带上 `/` 有首页时, 照静态服务器的 301 跟到 `<地址>/` (acde-dom `core/net` `packaged`: `fetch` 的 `redirect: 'follow'`
    给首页、`response.url` 是带斜杠的地址、`redirected` 为真; `'manual'` 回 `opaqueredirect`; `'error'` 是 `TypeError`; XHR 的 `responseURL` 同样).
    清单的 `fallback` 只管窗口的文档, 不管 `fetch`、脚本和模块: 包里没有的地址照旧交给后端或失败.
  - 同源非资源路径、有后端时的 `localhost:<port>` (和 127.0.0.1、[::1]、0.0.0.0) → 启动器给这个实例的 ACDE 后端 (`Dial::App`; 没就绪时等, 见上面的「发给后端的请求」). 没有后端的 web 同源非资源路径失败, `localhost` 走下面的网络.
    只对应用自己的文档 (源是 `http://acde.local` 或应用的 scheme, `core/backend.ts` `backendTarget`): 别的源的页面 (和它的 worker) 的同源地址和 `localhost` 都走网络, 不到应用后端 (Rust 的 `dial` 也拒).
    响应在报文自己的长度上结束: 定长 (`Content-Length`) 的收满就发 `End`, 不等后端关连接 (后端不关也一样), 分块的到 0 长度块.
    ntex 4.11 及以前的客户端配上 ntex-io 4.10.0 (2026-11-29) 起的版本时, 定长响应的末尾要从空的读缓冲里解出来, 而 ntex-io 不对空缓冲调解码器,
    只能等读到 EOF; Linux 上 ntex 用 epoll 时 (容器里 io_uring 常被 seccomp 挡掉, 就退到 epoll), unix socket 的对端一关就报 `EPOLLHUP`,
    ntex-net 不读到 EOF 就停了这条流, 于是收满了也报 `A payload reached EOF, but is not complete` (acdev #56). ntex 4.12.0 起客户端先看
    负载是否已完 (`PlStream` 的 `is_finished`), 所以钉 4.12.0 或更新的. 测试: runtime `fetch/tests.rs` 的
    `a_fixed_length_body_ends_while_the_backend_keeps_the_connection_open` (各平台都测得出) 和 `bodies_written_after_their_head_end_whole_every_time`
    (定长、定长加 `Connection: close`、分块各 60 次, 只在 epoll 上测得出).
    WebSocket 也一样: ntex-io 的 `read_more` 在流停了以后就答 `None`, 哪怕同一次读刚把后端最后的字节 (如关闭帧) 放进缓冲, 所以 runtime `http.rs`
    `Messages::next` 收到 `None` 先把缓冲里的再解一遍, 解不出才算连接关了 (epoll 上 `websocket_echo_and_client_close` 靠它).
    还没有: 同在 epoll 上, 读暂停时 (读缓冲到 1 MiB 背压, 页面还没取走) 后端写完就关, `EPOLLHUP` 让 ntex-net 直接停流 (`polling/stream.rs`
    `event()`: 暂停时的可读事件不读, 随后的 HUP 就 `stop` 并摘掉这条流), 内核里还没读的尾巴丢了: 比 1 MiB 稍大的响应 (定长、分块都有)
    偶尔被截断, 报同样的错. 要在 ntex-net 里修.
  - 别的主机 (`Dial::Url`, http / https / ws / wss) → 宿主的网络: 系统 DNS, TCP, https / wss 用 `http.rs` 的 `tls()` (只给 http/1.1 的 ALPN,
    验证证书和主机名). 不自动解压 (不发 `Accept-Encoding`).
    rustls 的加密实现: 本库自己建的 TLS 配置 (`tls()`, 代理隧道, 豆包语音的 wss) 都显式用 ring (`builder_with_provider`), 不看进程默认.
    但 ntex 4.12 的 `Client::builder()` 不论用不用都先按进程默认建一份 rustls 配置 (`ClientBuilder::new`, 之后才被 `.rustls(..)` 换掉),
    而前端 (如 acdes) 的依赖同时开了 ring 和 aws-lc-rs 时 rustls 不会自己选默认, 这一步就 panic.
    所以建 ntex 客户端之前 (`http::client()`、fetch 拨到后端用的客户端) 先调 `http::default_provider()`: 进程还没有默认时装上 ring,
    已有 (前端自己装了) 就不动. `WsClient::new` 的默认连接器只有 TCP, 不建 rustls 配置; wss 照旧显式 `.rustls(tls())`.
  - 代理 (runtime `proxy/`): 契约照 Linux, 设了 `http_proxy` / `https_proxy` / `all_proxy` (大小写都认, 小写优先) 中任何一个就只看环境变量,
    各平台都一样; 没设时问平台: Windows 是用户的 Internet 设置 (WinHTTP: 自动检测 WPAD 和配置脚本按 URL 问
    `WinHttpGetProxyForUrl`, WPAD 没找到后 5 分钟内不再问; 没有答案时用手动代理和它的绕过列表, `<local>`、通配符), macOS 是系统配置
    (CFNetwork, 例外列表由它处理, PAC 在 `acde-proxy` 线程的 run loop 上跑, 最多 10 秒), Linux 没有别的来源. `no_proxy` (名字含子域、
    IP、CIDR、`:端口`、`*`) 对系统设置也生效; localhost 和环回地址、应用后端永远直连. 求代理可能阻塞 (WPAD、PAC), 在 `acde-proxy` 线程上做.
    经代理时自己建隧道: HTTP 代理一律 `CONNECT host:port` (http 也是, 代理看不到请求本身; 主机名由代理解析), 或 SOCKS4a / SOCKS5
    (主机名交给代理); https / wss 再在隧道上和目标做 TLS (SNI 和校验用目标主机). 经代理的连接不进连接池 (每个请求一条). 按列表顺序试
    (PAC 的 `PROXY a; DIRECT`), 都失败时错误里写出每个代理和原因. 不支持: 代理认证 (407 原样报错)、`https://` 代理、Linux 桌面环境的代理设置.
  - 到网络的请求 (`request` / `requestSync` / `websocket` 的目标是地址) 全由 Rust 照浏览器的规则做 (runtime `fetch/web.rs`, 策略由 `src/host/backend.rs`
    `policy` 按这个 realm 在 Rust 里的源定, 见 `src/host/origin.rs`): 页面只给 `mode` / `redirect` / `credentials`, 只能要得更少.
    连接按页面 (连同它的 frame 和 worker, 和下面缓冲 body 的同一份 `Share`) 限: 同时至多 32 条在连、等响应头或传 body (`PAGE_CONNECTIONS`,
    每次到网络的往返在连之前取一条, 预检和重定向各算一次, body 读完、失败或被丢时还), 多的排队等, 中止的请求不占; 进程共用的 ntex 客户端
    (`http::client()`) 不设总数 (`set_h1_connection_limit(0)`, 原来默认 8 条, 一个页面 8 个卡住的请求就挡住所有应用). 期限也在 `Patience`:
    发完请求 300 秒没有响应头 (ntex 的 `timeout`), 或流式 body 正在读时 300 秒没有新字节 (页面没取走、Rust 不读的时候不算) 是网络错误;
    SSE、长轮询、流式 `fetch` 只要五分钟内有字节就一直开着 (`EventSource` 断了照常按 `retry` 重连). WebSocket 和到应用后端的请求不占这些连接, 也没有这两个期限.
    Rust 加 `Origin` 和只到源的 `Referer` (https 到 http 不加), 去掉被禁的头和方法; 简单请求之外先发 `OPTIONS` 预检 (不缓存), 回答要 2xx 且允许
    这个源、方法和头 (`*` 只在不带凭据时算, `Authorization` 不归 `*`); 每个响应 (含重定向) 都查 `Access-Control-Allow-Origin`, 带凭据时还要
    `Access-Control-Allow-Credentials: true`; 不过就是网络错误, 页面只拿到 `BLOCKED` 这一句. 页面只看得到安全名单里的响应头和
    `Access-Control-Expose-Headers` 列的. `no-cors` 只许 GET / HEAD / POST 和安全名单里的头, 回不透明响应; `same-origin` 不许跨源.
  - 不透明响应 (runtime `fetch/web.rs` `opaque`, `fetch/orb.rs`): tainting 一旦离开 basic 就不回来 (no-cors 请求跳到别的源再跳回本源仍不透明).
    页面只拿到一个空的头 (`tainting: 'opaque'`, status 0, 没有头、地址、statusText, `redirected` 为假), 从不拿到 body 的任何字节. 每个这样的响应
    先过 ORB (Fetch PR #1442 的 opaque-response-safelist check: 安全名单的 MIME、永不嗅探的 MIME、206、`nosniff`、前 1024 字节按 mimesniff
    嗅图片和音视频 (另认 AVIF), 最后整段解析: 是 JSON 或不是经典脚本就挡); 挡下的是网络错误 (`BLOCKED`).
    这些 body 在 Rust 里攒着时有界 (`web.rs`): 一个响应最多 `OPAQUE_MAX_BYTES` 64 MiB, 超了是网络错误 (整段解析读不完就算没过, 照 ORB 宁挡勿放);
    每个页面 (连同它的 frame 和 worker) 一份 (`src/runtime/fetch/share.rs` `Share`, 在 `backend::State` 里, frame 拿 `frame_config` 的那份):
    合计最多 128 MiB, 其中 32 MiB 是页面自己的, 再多的从全进程 256 MiB 的池 (`Pool`) 里借; 每个响应边读边记, body 读完 (封进表或交出) 后仍算到用掉
    或作废为止 (`Held` 跟着 body 走), 失败时立刻还. 满了的新块直接让那个请求失败, 不排队, 所以一个页面卡住的响应占不满别的页面的那份.
    卡住的 body 有期限 (`Patience`): 20 秒没有新字节或整段 120 秒没读完就是网络错误, 字节还回去. 同步请求 (`requestSync`、worker 的
    `importScripts`) 攒的字节、交给 fetch 的包里文件、iframe 的文档 (网络上取的边读边记, 包里读的整个记; frame 拿到文档时还) 也记在同一份里. 选项 `destination` (`image` /
    `style` / `script`, 别的都算空) 说这次是给谁取的: 过了 ORB 而且合这个 destination (样式表要 2xx 的 `text/css`; 脚本要 2xx, 不能是
    音视频、图片、`text/csv`, `nosniff` 时要 JS 的 MIME, 没有 JS 的 MIME 时整段要是经典脚本) 的 body 由 Rust 收进封存表
    (`src/host/sealed.rs`, 每个 realm 一张, 最多 4096 个; 字节记在上面那一份里), 页面只拿到事件 `{type: 'sealed', handle}`;
    表满了收不下时页面拿到的是 `network error`, 原因只进日志.
    句柄只能用一次, 只在同一 destination 的 Rust 消费者那里兑现: 图片和样式表是 `domNative.loaded(id, handle)` (按这次加载的 destination 取,
    不合的句柄作废、加载失败), 脚本是 `host.runSealed(handle, url)`. `destination` 由页面给, 但只决定 body 封给谁, 页面给假的也拿不到字节
    (`fetch()` 的 destination 是空, 只有头). realm 关闭时 (`clear`) 整张表清掉.
    重定向最多 20 次, 301 / 302 的 POST 和 303 改 GET, 换到第三个源后 `Origin: null`; 跳到别的源时去掉 `Authorization`. 跨源请求不带也不存 cookie; 同源 (后端) 的 cookie 照旧.
    应用自己的源 (`http://acde.local`) 由运行时供, 从不经网络 (WebSocket 的 `ws://acde.local` 也一样). JS 的 CORS (acde-dom `core/cors.ts`)
    只剩应用各源之间的请求 (`crossApp`) 用.
  - 应用包当一台别的源的服务器 (`fetch/web.rs` `Served`, 策略的 `served`): 策略带着它时, 发往它那个源 (`http://acde.local`, 只认 http) 的请求不经网络,
    由 Rust 从 realm 的包目录答 (`dom/package.rs`, 文件按资源目录找, 和 `readAsset` 同一套): 只答 GET / HEAD (别的 405), 有文件 200 带 `content-type`
    (扩展名表和 acde-dom `typeOfName` 一样, 有测试对着查) 和 `content-length`, 不带斜杠的目录有首页时 301 到带斜杠的, 没有 404, 从不带
    `Access-Control-Allow-Origin`, 也不答预检. 之后照常走 tainting、CORS、ORB 和封存 (同一段代码), 所以别的源只拿得到 no-cors 的脚本、图片、样式表
    (封存), CORS 读 (`fetch` / XHR、模块脚本、字体) 都失败. 只有应用给的不透明文档的策略带它, 见下一条.
  - 应用给的不透明文档 (sandbox 没有 `allow-same-origin` 的应用页面、它的 `srcdoc` / `about:blank` / `data:` 子框架; Rust 的 realm 记着
    `from_app`, `origin.rs`) 读不了应用的文件 (没有可读的资源目录, `readAsset` 是 null), 但它发往 `http://acde.local` 的请求由上一条的 `Served`
    答 (`backend.rs` `policy`, 包目录是 realm 的 `dom::package()`); 网络上的文档 (远程页面) 不带, 照旧到不了 `http://acde.local`. 只有应用自己
    源的文档 (和它的 worker) 拨得了应用后端的端口 (`backend.rs` `dial` 查 realm 的 `is_app_owned`, 不管页面怎么路由), 不透明源的文档和导航到别的源的页面都拨不了.
    acde-dom 里这种文档的 `ownOrigin()` 是 `null` (`net.opaque`,
    `install` 按 `opaqueOrigin` 设), 应用的地址当别的源路由 (`route` 给远程目标, 不读文件、不走后端), Worker 照规范拒同地址的脚本.
  - 地址空间 (照 Private Network Access): 本机 (环回、`0.0.0.0`、IPv4 映射或内嵌的环回) > 私有网络 (RFC 1918、链路本地、ULA、CGNAT 等) > 公网.
    一个源能到它自己那一层和更公开的: 主机是 `localhost` / `*.localhost` 或环回地址的页面能到本机和私有网络; 主机是私有地址的页面只能到私有网络和
    公网; 别的源 (含域名, 不管解析到哪) 和不透明源只能到公网. 应用自己的源 (`http://acde.local` 和应用的标准 scheme) 当本机看, 什么都能到 (应用要连
    本机的开发服务器、局域网设备). 判断的是解析出来的地址: 不能全到时 Rust 自己解析主机名, 有一个地址不许就拒, 然后连这个查过的地址
    (`fetch/address.rs`), 不会被 DNS 重绑定绕过.
    `localhost` 和 `*.localhost` 不查 DNS, 在哪个地址空间都一样: 先过上面的判断, 再直接连 127.0.0.1, 不行再 ::1 (`fetch/web.rs` `Pinned`), 不经代理
    (glibc 本身会把 `x.localhost` 送去 DNS).
  - 应用自己的 scheme 的地址 (`acde:window` `serveScheme`, 见 `web-apps.md`「应用自己的 scheme」) 也到自己应用的后端: 原生层把整个地址拆成路径和 `Host`, 加上
    `acde-scheme: <scheme>`, 页面写的同名头去掉; 不带这个头的请求就是 `http://acde.local` 的.
  - 到自己应用后端的请求 (HTTP、同步 XHR、EventSource) 由原生层 (`src/host/backend.rs` `stamped`) 加上 `acde-window: <窗口号>`, 即发请求的应用窗口的
    `acde.window.id` (worker 用开它的页面的; 桌面页不加); 页面自己设的同名头先被去掉, 所以后端可以信它分辨请求来自哪个窗口. 发往网络的请求不加.
    窗口向后端要自己的文档时 (后端渲染的入口、不是资源的同源地址) 还带 `acde-document: 1`: 运行时跟重定向, 文档的地址是落到的那个 (同源时),
    见 `web-apps.md`「入口」; 这个头是页面也能设的普通头, 只说运行时会这样做, 不说请求是谁发的.
  - 到自己应用后端的请求 (HTTP、同步 XHR、WebSocket) 的 `Host`、`Origin`、`Referer` 由原生层写 (`backend.rs` `outgoing`), 页面给的不算 (胶水可被页面改):
    先去掉页面给的被禁的头 (同网络请求那张表), 再加 cookie、scheme 和窗口头. `Host`: scheme 的地址照地址; 路径请求是 `localhost`, 页面要的是
    `localhost:<拨的端口>` 时用它. `Origin`: 非 GET/HEAD 和 WebSocket 总带, GET/HEAD 只在页面带了时带 (CORS); 值是 realm 真正的源, 应用主页
    (`http://acde.local`) 的路径请求写成后端眼里的自己 `http://<Host>` (页面要 `http://acde.local` 也行), 页面要 `null` 就是 `null`, 别的值一律不认;
    导航到别的源的页面 (和它的 worker) 根本到不了后端 (见上, `dial` 拒), 也就冒充不了 `http://localhost`. `Referer`: 页面带了才带, 值是 `<源>/`.
    `Access-Control-Request-Method` / `-Headers` 只在 `OPTIONS` 上留, 且要是合法的 token (列表), 别的请求上去掉. 响应的 CORS 检查仍在胶水里.
  - 被禁的请求头 (Host、Cookie、Origin、Referer、Accept-Encoding、`Sec-*`、`Proxy-*` …) 页面设了也不发. 同步 XHR: 包里的文件当场读; 到自己应用后端的 (同源非资源路径、`localhost:<port>`) 走阻塞的 `requestSync` (`js/dom/src/core/net/xhr.ts` `#backendSync`, 同 `exchangeSync`:
    重定向、Cookie、CORS 都照异步的走), 页面线程一直等到响应完 (等的时候不算忙, 卡死检测不报; 窗口关掉或页面线程要停时放弃, 抛 `NetworkError`), 响应上限同 worker 的 `importScripts`;
    页面的同步请求不发到网络 (`src/host/backend.rs` 拒绝 `Dial::Url`, 抛 `NetworkError`). 用途: Electron 应用的 `ipcRenderer.sendSync`.
  - body (acde-dom `core/net/index.ts` `Body`): 读 body (`text()` 等) 用流的 reader 读完且不放锁 (规范的 fully read), 之后 `body.locked` 是 true;
    null body 读了不算 `bodyUsed`. `Response.clone()` 保留 `error` / `opaque` 的 status 0 和 type. URL 带用户名或密码的 `Request` 抛 TypeError.
  - 请求体边读边发, 不整块攒 (libacde#59): 页面交给运行时的是 `Upload` (runtime `fetch/upload.rs`): 内存里的字节 (字符串、`ArrayBuffer`、全在内存的
    `Blob` / `FormData`) 一块给; 按需读的 `File`、含它的 `FormData` 和 `ReadableStream` 给流, 有大小的 (`File`、`Blob`、`FormData`) 带长度,
    `ReadableStream` 没有. 页面 (acde-dom `net/index.ts` `pump`) 切成最多 1 MiB 的块经 `write` 交出, 同时最多 2 块在途, 一块被对端取走 `write` 才
    兑现, 所以读文件的速度跟着对端; 发完 `finish`, 流出错 `finish(id, 原因)`, 请求失败. 网络上有长度的发 `Content-Length`, 没有的分块
    (`chunked`). 应用后端: 不超过 1 MiB 的体直接给, 更大的在后端里是按需拉的 `ReadableStream` (`readBody` / `dropBody`, 后端读一块才取一块),
    没有大小上限 (以前超 128 MiB 回 413); 后端不读就答了的, 页面那边停发. 体比声明的长或短、流半路断都让这次请求失败, 下一次照常.
    307 / 308 重发请求体时 `Blob` 重新打开, `ReadableStream` 只能发一次 (`TypeError`, 同浏览器). 同步 XHR 仍整块发, 不收按需读的和流的体.
    XHR 的 `upload` 照 Chrome 发 `loadstart` (send 里, 带总长) → `progress` (至多每 50 ms) → 发完 `progress` / `load` / `loadend` (在响应的
    readyState 2 以前); 发送中中止、出错、超时是 `abort` / `error` / `timeout` + `loadend`, 带已报过的字节数 (还没报过是 0/0); 空体只有 `loadstart`.
    内存: 用过的块在页面和后端里要到下一次回收才放. j8 把 `ArrayBuffer` 的字节记进堆 (页面一侧从应用共用的预算里领, 见 web-apps.md),
    后端没有共用的预算, buffer 和对象合用它 384 MiB 的堆上限: `arrayBuffer()` 整读 256 MiB 的体就抛 `RangeError`
    (128 MiB 的能读; 拼的时候块和整块同时在), 大的体经 `request.body` 按块读、读完就丢 (macOS 上 1 GiB、2 GiB 都读得完).
  - 经典 `<script src>` 从别的主机取时不查 CORS (和浏览器一样, 不带 `crossorigin` 的脚本照样执行): `page.ts` 经 `core/net/` 的内部 `scriptSource`, 不是页面能用的接口.
