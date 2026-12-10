# 应用后端 (启动、Windows 后端契约、请求路由)

- **后端** (单应用启动器 `js/launcher/src/backend/backend.ts` 的 `AppBackend`, 原 acde-host `backend.ts` 改写; unix): PATH 上有 `bun` 就 `bun --preload acde-listen.js server.js`, 否则 `node --import <acde-listen.js 的 file: URL> server.js`
  (Node ≥ 22.3; 清单 `backend.runtime` (`'bun'` / `'node'`) 写了就先找它, 否则 `ACDE_RUNTIME=node` (acdev dev 按工程的运行时设) 时先找 node, 没有再 bun;
  Electron 应用的包写 `node`: Electron 的主进程就是 Node.js, VS Code 这类还要 Bun 没有的 `module.registerHooks`;
  清单 `backend.env` (变量名 → 字符串) 是后端另外带的环境变量, 在启动器自己的之后、`ACDE_*` 等之前放 (`ACDE_*`、`PORT`、`NODE_ENV`、`PATH`、`HOME`、`USER`、`XDG_RUNTIME_DIR`、`BASH_ENV`、`ENV`,
  以及会让动态加载器或后端运行时在启动器的 preload 之前跑别的代码的 `LD_*`、`DYLD_*`、`NODE_*`、`BUN_*` 不让设; 清单检查时拒, 启动器起后端时再查一遍, 有就略过并打 warn); 值里的 `${ACDE_APP_DATA}` 换成应用的数据目录 (只有启动器知道), 别的 `${…}` 清单就不收. 用处: 应用自己按家目录算数据位置时,
  用它的开关把数据放进应用目录 (VSCodium 的 `VSCODE_PORTABLE`); 两样都没有不起, 打一行 warn; 同一份构建产物两边都能跑, 见 acdev 的「和运行时的契约」), 随应用起, 应用退出时停, 重载 (`acdev dev` 的 `devreload` 和 `window.reload`) 时先停再起 (SIGTERM 进程组,
  3 秒后组里还有进程就 SIGKILL 整组, 后端自己先退了也一样, 等组里全空才算停完, `endGroup`), 只有一种例外: acdev 说后端产物没变 (宿主的 `devreload` 事件 `data.backend = "same"`, 管家的 `backend: false`) 或原地换失败后页面自己要的
  `page.devreload`, 且后端还在跑, 就只重载页面, 后端留着 (`AppBackend.running`, 启动器 `#devReload`); 意外退出时打 warn `[<app>#backend] stopped (exit N); starting it again`, 先照停止的做法结束它组里剩下的子进程, 0.5 秒后重起, 一分钟内第 4 次崩溃后打 warn 不再起, 直到下次重载.
  这些行的目标是 `acde_host`, 后端自己的输出是 `acde::host::child` (Windows `acde::host::backends`, 日志目标是模块路径) 的 `[<app>#backend] …`, `acdev dev` 都留下. `child.rs` 起: 自己的会话和进程组, 环境从零建 (`ACDE_APP_ID` / `ACDE_APP_DATA` /
  `ACDE_APP_SOCKETS` / `PORT` / `NODE_ENV=production` + 会话的 HOME、PATH、LANG、TMPDIR 等 (`BackendPlace.ENV`), 再加会话的位置: `ACDE_PLACES` 和
  `XDG_DESKTOP_DIR` / `XDG_DOCUMENTS_DIR` / `XDG_DOWNLOAD_DIR` / `XDG_MUSIC_DIR` / `XDG_PICTURES_DIR` / `XDG_VIDEOS_DIR`, 会话设了才有 (`BackendPlace.PLACES`, `BackendPlace.session`):
  后端自己算文稿、下载这些位置时 (Electron 的 `app.getPath('documents')`) 得到的是运行时给页面的同一批, 不是宿主用户真实的家目录), 工作目录 `$XDG_DATA_HOME/acde/apps/<id>/`, 输出前缀
  `[<app>#backend]`, `PR_SET_PDEATHSIG` (子进程都由 `acde-fork` 线程 fork). preload 把 listen 换成 unix socket (`<acdev 的运行时目录>/<运行时的 pid>/<id>/`, acdev 的运行时目录是 `sys/os.ts` `ownRuntimeDir`: 有 `XDG_RUNTIME_DIR` 或在 Linux 上是那里的 `acde/`, 别处 `$TMPDIR/acde-<uid>` 本身就是 acdev 的, 不再套一层 (macOS 的 `TMPDIR` 很长, 104 字节里每个字都要省; 这样应用 id 能比 0.0.9 长 4 个字): 每个会话一份, acdev dev 和 acdev test 同时跑
  同一个应用不再互相删 socket; 应用的后端停了删它的目录, 启动器退出时删整个 pid 目录, 第一次起后端时扫掉进程已不在的 pid 目录;
  `<端口>.sock` 的路径超过 `sun_path` (macOS 104 字节, Linux 108) 时不起, 打一行 warn. Linux 上没有 `XDG_RUNTIME_DIR` 时用
  `/run/user/<uid>`; `sys.pid` 给出运行时的 pid; 只扫纯数字的目录, 同一处的 `acde/` (旧布局、`exec`) 不动), 指定端口的 UDP bind 拒绝; 原生扩展开的端口管不到.
- **后端的寿命** (清单 `backend.lifetime`, `manifest/index.ts` `Manifest.#backend`; 启动器 `js/launcher/src/backend/backend.ts` 的 `AppBackend.of`):
  - 不管哪种寿命, 同一个进程里一个应用只有一个后端 (`AppBackend.of` 一律经 `SharedBackend`, 按应用编号计数): 清单写了 `multiple` 的应用开出的几个窗口共用它, 不会有两个后端写同一个数据目录
    (两个 PostgreSQL 写坏同一个库就是这样来的, libacde#102). 最后一个窗口关掉就停.
  - `'window'` (缺省, 上面说的): 只有一个窗口时, 页面 `location.reload()` (含 `acde:window` 的 `reload()`; 应用窗口不接 F5 / Ctrl+R) 先停后端再起; 有几个窗口时一个窗口的重载不动它 (`keepsOnReload`);
    同源的跨文档导航 (`location` 赋值、链接、遍历到别的文档的条目、`acde:window` 的 `load(url)`) 只换页面, 后端留着: 页面发 `window.reload` 时第三个参数是
    `{navigation: true}` (`js/page/src/webapp.ts` `NAVIGATION`), 启动器 `BackendReload.ofPage` 认成原因 `navigation`. 否则加载页等后端就绪再跳的应用会一直转, 后端内存里的登录会话也丢.
  - `'app'`: 同一个进程里这个应用的所有窗口共用一个后端 (`SharedBackend`, 按应用编号计数): 第一个窗口起它, 页面重载和导航不动它, 最后一个窗口关掉才停;
    `acdev dev` 的 `devreload` 照旧按后端产物变没变决定重起, 几个窗口同时要重起只起一次. 测试驱动的 `win.reload()` (dev 通道的 `reload` 操作) 也算页面重载, 不动它.
    重载对后端做什么只在 `BackendReload.apply` 一处定, 启动器按原因调: `built` (acdev dev 重建了后端) 重起; `same` (只重建了页面: `devreload` 带 `backend = "same"` /
    `backend: false`, 或页面要的 `page.devreload`) 不动; `page` (没有构建: 页面自己的 `location.reload()`、`window.reload`、驱动的 `reload`) 按寿命, `'window'` 的跟页面一起重起,
    `'app'` / `'self'` 的不动; `navigation` (页面跟了同源链接) 不动. 四种原因下后端没在跑都会起 (共用的后端连崩停掉后, 页面重载也能把它起回来). 用途: 一个后端管几个窗口的程序 (Electron 应用的主进程, 见 acdev 的 Electron 框架).
    只在启动器同处一个进程时共用: 宿主上的本地会话 (`acdev dev`、Dopame.app) 是; acdes 会话里每个实例一个进程, 仍各起各的.
  - `'self'`: 同 `'app'` 共用一个, 但应用活多久由后端自己定 (Electron 应用的主进程: 关掉最后一个窗口应用还在, 退出或 `app.quit()` 才算结束). `SharedBackend` 的
    最后一个窗口关掉时后端还在跑就留着 (`SharedBackend.alone(id)` 为真, 窗口数为 0), 下一个窗口照常接上; 后端自己退出 (不管退出码, 同 Electron 主进程崩了应用也就没了)
    不再重起 (`AppBackend` 的退出策略 `ExitPolicy` 回 `'end'`), 登记删掉, 告诉会话 (`BackendHost.ended`); 起来时告诉会话 (`started`). 本地会话据此给桌面推
    `apprunning {app, running}` (见 `docs/agents/runtime/layout.md`「本地会话」), 后端结束时关掉这个应用还开着的窗口; 会话结束时 (`#shutdown`) `SharedBackend.stopAll()`
    停掉所有 `'self'` 的后端, 不管还有没有窗口占着 (启动器在 `run()` 的末尾才放掉自己那份, 晚于这一步; `PR_SET_PDEATHSIG` 只在 Linux 有, macOS 上要靠这一步).
    单应用会话只有一个窗口: 窗口关掉启动器就结束, `run()` 末尾 `SharedBackend.stopAll()` 停掉后端; 后端自己结束 (`app.quit()`) 时启动器跟着结束 (`BackendHost.ended`),
    窗口不留在一个已经没了的主进程上 (还没有「没有窗口的单应用」).
  - 启动器结束时只删自己应用的 socket 目录; 运行时 pid 目录空了才删 (同一进程里几个应用的启动器不再互相删 socket).
- **会话管的后端** (Dopame 会话; 启动器 `backend <应用编号|包目录>`, `js/launcher/src/manager/keeper.ts` `BackendKeeper`): 会话里每个窗口是一个进程、各在自己的沙箱里,
  沙箱随实例结束整个结束, 后端放在哪个实例里都会随它没掉, 所以由会话管家按应用起一个只管后端的启动器: 第一个实例起来时起它, 最后一个实例结束就给它
  SIGTERM. 它以这个应用的身份 (实例号 0, 没有窗口) 连管家, 欢迎消息的 `kind` 是 `backend`, 其余同应用的; 管家不把它当成运行中的实例 (不聚焦、不接新的请求).
  进程里只有一个 `AppBackend`: 起后端、崩了重起, 一分钟内第 4 次崩溃后不再起并以 1 退出; 后端的调用通道照旧, `choose` 经管家的 `fs.choose`, `open` 经 `apps.open`
  (`newWindow: true`), `messageBox` 经管家的 `window.dialog` (见上面 `messageBox` 一条); `devreload` 事件按 `BackendReload.ofDev` 重起或不动; SIGTERM / SIGINT / SIGHUP 或管家断开时停掉后端的进程组, 以 0 退出.
  套接字目录由管家给 (`ACDE_APP_SOCKETS`, 每个用户每个应用一个, 宿主上 `$XDG_RUNTIME_DIR/acde/apps/<应用编号>/sockets`, 沙箱里 `/run/acde/app/sockets`;
  `BackendPlace.socketDir` 有这个变量就用它, 只清里面的 socket, 不删目录). 同一应用的实例在环境里拿到 `ACDE_APP_BACKEND=shared` (`SessionBackend`): 不起后端,
  重载也不动它, 只连这个目录; 没有这个变量的实例照旧自己起. 这样清单的 `multiple` 只表示能开几个窗口, 不会有两个后端写同一个数据目录 (libacde#102).
- **后端的调用通道** (unix, `sys.spawn` 的 `calls: true` + 第五个回调, src/host `child.rs` `CallLink`; 启动器 `BackendCalls`、`launcher/src/backend/calls.ts`):
  后端不经页面直接请运行时做事 (Electron 主进程的 `dialog.showOpenDialogSync`: 页面正卡在 `sendSync` 里, 借不到页面). 运行时 (`sys().answer` 在、不是 Windows 的后端) 起后端时
  另给三个 fd, 环境里 `ACDE_APP_CALLS=fd`: 3 = 运行时 → 后端, 非阻塞调用的回答; 4 = 后端 → 运行时, 调用; 5 = 运行时 → 后端, 阻塞调用的回答. 都是 socketpair 的一端
  (Node 在 macOS 上包不了管道 fd: `new net.Socket({fd})` 报 `ENOTTY`), `pre_exec` 里先 `F_DUPFD_CLOEXEC` 到 10 以上再 `dup2` 到 3、4、5, 这样源和目标的号重了也不会互相盖掉.
  它们不带 close-on-exec, 但后端再起的子进程拿不到: Node 和 Bun 起子进程时只留标准输入输出 (实测 macOS 上 Node 26 / Bun 1.4.4、Linux 容器里 Node 24 / Bun 1.4.4 的
  `execFileSync` / `spawn`, 子进程里 `/dev/fd/3`、`/dev/fd/4` 都不在); 原生扩展自己 `fork` 的不在此列. 运行时一侧一条线程按行读 4, 两条线程写 3 和 5; 后端退出 (4 读到 EOF) 时都结束.
  每行一个 JSON: 调用 `{id, call, args, wait?}`, 回答 `{id, ok: true, value}` 或 `{id, ok: false, error: {message, code, status?}}`, `wait: true` 的回答写到 5 (后端在那里
  `readSync` 阻塞着等, 主线程不转), 别的写到 3 (后端异步读). 不是 JSON、没有 `id` 或名字的行打 warn 不答. 调用 (`BackendCallsHost`, 参数逐项查型和长度):
  - `choose {kind, title?, multiple?, filters?, name?}` → `{paths} | null`: 同页面的 `acde:fs.choose`, 只给声明了 `fs.paths` 的应用 (`mayChoose`, 和页面那条用同一个判断),
    宿主上直接 `sys.pickPaths`.
  - `messageBox {type, title, message, detail, buttons, defaultId, cancelId, checkboxLabel, checkboxChecked}` → `{response, checkboxChecked}`: `sys.messageBox` (src/host
    `picker.rs`, `Platform::message_box`, 缺省回 null = 这个宿主没有消息框, 启动器回 501 `unsupported`). acdev 的宿主窗口在 macOS 上是挂在宿主窗口上的 NSAlert sheet,
    别处还没有. 有管家的会话 (Dopame) 里不用宿主的, 改经页面对话框那条通道 (`calls.ts` `sessionMessageBox`): `window.dialog` 的 `kind: 'message'`,
    按钮序号 i 换成 id `b<i>`, `defaultId` / `cancelId` 换成 `defaultButton` / `cancelButton`, 复选框是 `checkboxes: [{id: 'checkbox', label, checked}]`
    (没有 `checkboxLabel` 就不带), `type` 换成 `icon` (推给桌面的事件自己已有 `type`), `title` 不带; 回答 `{button, checked}` 换回 `{response, checkboxChecked}`.
    管家把它挂在这个应用正获得焦点 (否则叠放最靠前) 的窗口上, 和那个窗口的 alert / confirm / prompt 一起按窗口排队; 应用一个窗口都没有时回 409 `no_window`,
    挂着的窗口关了按 `cancelButton` 回答, 这些错误原样交给后端 (libacde#103). 桌面一侧的类型在 acde-api 的 `WindowMessageDialogEvent` 和 `WindowDialogAnswer`.
  - `open {request, options}` → `apps.open` 的回答: 后端给自己的应用开一个新窗口 (Electron 应用一个窗口都没有时开 `BrowserWindow`). 本地会话以这个应用的身份 (实例号 0 的
    peer) 走 `LocalSession.call('apps', 'open', [id, request, {...options, newWindow: true}])`, 所以 `admit` 和 `#open` 的检查 (`capabilities.open`、`hidden`、`parent`) 照旧;
    单应用会话回 501.
  会话一级的处理 (`BackendHost`) 由本地会话按应用编号给 (`Seat.backend`, 同一应用的窗口共用一个, 不随开它的窗口走), 单应用会话由启动器自己给. Windows 上的后端还没有这条通道
  (那里的 fd 3 / 4 是控制帧, 见下面「Windows 后端契约」), 以后把调用作为新的帧类型加进去.
- **后端的调试器** (只在开发模式, `BackendPlace.inspector` / `inspected`): 环境里有 `ACDE_DEV` 和 `ACDE_INSPECT_BACKEND=<0–65535>` (acdev dev 的
  `--inspect-backend[=PORT]` 设, 见 acdev `docs/agents/acde-dev.md`「后端的调试器」) 时, 后端的命令行在 bun / node 后面加 `--inspect=127.0.0.1:<端口>`
  (0 是系统挑的空闲端口; bun 和 node 认同一个写法, Bun 是 WebKit inspector 协议, Node 是 Chrome DevTools 协议), `started (…)` 那行注明调试端口;
  值不是端口时打 warn `ACDE_INSPECT_BACKEND=… is not a port (0 to 65535); no debugger`, 照常起. 调试器在 preload 之前起, preload 换的 `listen` / `Bun.serve`
  管不到它, 所以这是后端唯一的 TCP 监听, 只在环回地址、只在开发者显式要的时候; 正式会话 (没有 `ACDE_DEV`) 不认这个变量.
- **后端的代理变量** (runtime `proxy::backend_variables`, Broker 经 `sys.proxyEnv()` 并进后端环境, 各平台都有): 会话设了
  `http_proxy` / `https_proxy` / `all_proxy` 中任何一个, 就原样传 `http_proxy` / `https_proxy` / `all_proxy` / `no_proxy` 这几个变量 (unix 上大小写
  两种名字各自照传, Windows 环境变量名不分大小写, 用大写名). 一个都没设时给平台的手动代理, 和页面用的同一份系统设置: Windows 是用户
  Internet 设置的手动代理和绕过列表 (`WinHttpGetIEProxyConfigForCurrentUser`), macOS 是系统配置的 HTTP / HTTPS / SOCKS 代理和例外列表
  (`CFNetworkCopySystemProxySettings`); HTTP 代理给 `http://h:p`, Windows 的 `socks=` 给 `all_proxy=socks4a://h:p`, macOS 的 SOCKS 给
  `socks5h://h:p`; unix 上大小写两种名字都设. `no_proxy` 是会话的 `no_proxy` 加上系统的例外再加 `localhost,127.0.0.1,::1` (页面那边环回地址也永远直连);
  例外换成 `no_proxy` 的写法: `*.x` → `.x`, `192.168.*` → `192.168.0.0/16`, `169.254/16` → `169.254.0.0/16`, 其他带通配符的、带协议的、
  Windows 的 `<local>` 和 macOS 的“排除简单主机名”没有对应写法, 不给. 配置脚本和自动发现 (Windows 设了配置脚本, macOS 开了自动配置或
  自动发现) 是按 URL 回答的, 变量表达不了, 这时后端不得到系统代理; Windows 只开“自动检测设置”时照样给手动代理 (和页面在 WPAD 没找到时一致).
  每次起后端时读, 改了系统设置后新起的后端生效. Linux 没有系统来源, 只有会话的变量.
- **Windows 后端契约** (运行时实现在 src/host `backends/` 和 runtime `channel/`; acdev-next 的 `docs/agents/contract-with-libacde.md` 写同一份, 两边一起发版). 不变量: 后端运行期间没有 TCP 监听、没有命名管道,
  套接字文件只有 SYSTEM 和当前用户能开; macOS / Linux 不变. argv、`ACDE_RUNTIME` 选 bun / node、环境从零建、一分钟 4 次崩溃上限、首窗起末窗停都同上.
  - **两种模式**: node 走**通道模式** (Node 在 Windows 上不能用文件系统 AF_UNIX, 命名管道的默认安全描述符给 Everyone / 匿名读、也接受远端打开);
    bun 走**套接字模式** (和 unix 一样, `Bun.serve` 语义完整). 环境: 通道模式 `ACDE_APP_CHANNEL=fd`, 不设 `ACDE_APP_SOCKETS`; 套接字模式
    `ACDE_APP_SOCKETS=<本代目录>` 加 `ACDE_APP_CONTROL=fd`, 不设 `ACDE_APP_CHANNEL`. 其余变量同 unix.
  - **进程**: `CreateProcessW`, 每个后端一个自己的作业对象 (关闭即终止, 后端派生的子进程一起在里面), 只显式继承列出的句柄
    (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`). 两种模式都另建两根匿名管道, 经 CRT 的 `lpReserved2` 交成子进程的 fd 3 (子进程读) 和 fd 4 (子进程写);
    单向匿名管道两根, 因为双工管道要有名字. 通道模式上面跑全部帧; 套接字模式只跑控制帧 (SHUTDOWN, 帧格式同下), 数据走 AF_UNIX. 运行时一侧一条线程阻塞写、一条阻塞读, 和 ntex 的 `IoStream` 之间只经互斥锁和 waker.
    Broker 用的原生接口多两个只在 Windows 有的: `sys.spawnBackend(argv, {cwd, env, prefix, app, mode, preload}, onExit)` (两种模式都用它, mode 是
    `'channel'` / `'sockets'`; 传输变量和 `SystemRoot`、`TEMP`、`LOCALAPPDATA` 等 Windows 程序要的变量由运行时补) 和 `sys.stopBackend(pid, ms)`.
    `AppBackend` 有它们就走这条路, node 是通道模式, bun 是套接字模式. 运行时退出时 `child::stop_all` 终止还在的后端并删本代目录;
    等待线程正在收尾的后端 (末窗关闭先发了 SHUTDOWN, 进程刚退出, 目录可能还要重试删除) 也等它收尾完 (`FINISHING` 锁) 再退出, 不留目录.
  - **通道帧** (大端): `type u8 | stream u32 | length u32 | payload`, 头 9 字节, payload 最多 64 KiB. 类型: OPEN 1 (运行时开一条流, payload 是
    u16 逻辑端口, 即 `listen(P)` 的 P)、DATA 2 (字节, 运行时按 16 KiB 分块)、FIN 3 (这一方向写完, 半关闭)、RST 4 (中止这条流, payload 是 UTF-8
    原因)、WINDOW 5 (payload u32, 给对方追加的信用字节数)、SHUTDOWN 6 (流号 0, 无 payload, 运行时请后端优雅退出). 流号由运行时分配, 不复用;
    每条流每个方向初始信用 256 KiB, 发 DATA 扣信用, 收方把数据交出去后发 WINDOW 补回. 不认识的类型忽略; 不存在的流上的 DATA / FIN 回 RST;
    P 上没有登记 server 时预加载回 RST. 两端都在 FIN 排空后才算关闭, RST 只用于中止. 流量控制在运行时一侧按 ntex 的读写高低水位.
  - **预加载 (acdev 的 `acde-listen.js`)**: 通道模式把每个 OPEN 交给 `listen(P)` 登记的 server 当一条连接 (HTTP 和 WebSocket 升级都走它), 不真正监听;
    读 fd 3 用专用循环, 不长期占公共线程池. 套接字模式和 unix 一样把 `listen(P)` / `Bun.serve` 换成 `<ACDE_APP_SOCKETS>\<P>.sock`
    (Bun 1.4.4 在 Windows 上 `Bun.serve({unix})` 和 `node:http` 的 `listen(路径)` 都建 AF_UNIX 套接字, 不是命名管道), 有 `ACDE_APP_CONTROL=fd`
    时读 fd 3 上的控制帧. 预加载不改目录的 ACL.
    支持通道的 `acde-listen.js` 含字符串 `acde-listen-channel/1`; 运行时起 node 前查这个标记, 没有就不起, 打 warn
    `not started: acde-listen.js does not support the Windows channel (built by an older acde: acdev build it again)`.
  - **套接字目录**: 每一代 (每次起, 含崩溃后重起) 新建一个短目录 `<base>\<运行时 pid>.<6 位随机十六进制>`, base 是 `$XDG_RUNTIME_DIR\acdev\b`,
    没设时用户临时目录下的 `acdev\b` (`std::env::temp_dir()`, 即 `GetTempPath2W`: `%TMP%` / `%TEMP%`, 一般是 `%LOCALAPPDATA%\Temp`). 建目录时就带上受保护的 DACL (不先建后改): 只有 SYSTEM 和当前用户, 完全控制, 对象和容器继承, 关闭从上级继承
    (SDDL `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;<用户 SID>)`); 套接字文件继承它 (实测 `D:AI(A;ID;FA;;;<用户>)(A;ID;FA;;;SY)`). AF_UNIX 路径最多
    108 字节 (`sun_path`, UTF-8, 含结尾 NUL): 运行时用 `65535.sock` 算最长路径, 超了不起并打 warn. 停止后删掉本代目录; 运行时第一次起后端前删掉
    base 下 pid 已不在的目录 (崩溃留下的). 被杀的 Bun 会留下套接字文件, 同一路径再 `Bun.serve` 是 `EADDRINUSE`, 所以每代用新目录.
    不用 `%LOCALAPPDATA%` 本身: 从 MSIX 打包应用 (例如 Claude 桌面版) 派生的进程 (含经 `Start-Process` / `cmd /c start` 再起的) 写
    `%APPDATA%` / `%LOCALAPPDATA%` 时被重定向到 `Packages\<包>\LocalCache`, 在那里建的 AF_UNIX 套接字连不上 (Bun 自己的客户端也一样);
    临时目录不被重定向. 实测 : 普通进程 (不在包环境里) 两处都能连, 包环境里只有临时目录能连.
  - **运行时连接**: 套接字模式和 unix 同一段: runtime `fetch/` 的 `ntex::rt::unix_connect` (Windows 上 ntex 的 IOCP 反应器用 socket2 建 AF_UNIX
    再 `ConnectEx`), 不用线程桥接; `Dial::check` 接受 Windows 的绝对路径. 通道模式经通道开流. web 初始化参数: 套接字模式照旧给 `sockets`
    (只表示有后端, 值是 base), 通道模式不给 `sockets`, 给 `channel: true` (`BackendPlace.init`). Windows 上两种 web 都按 `init.app.id` 拨
    `Dial::App`, 运行时的登记表 (runtime `channel::register`, 每代一个 `Route::Channel` / `Route::Sockets(本代目录)`) 给出当前一代, 所以重起后换了
    目录的 Bun 也能接上. 两种模式没就绪或拒绝连接时都重试 10 秒
    (通道: 还没注册; 套接字: `NotFound` / `ConnectionRefused`, 后者也是残留套接字的错误 10061), 新一代起来后接上.
  - **停止**: 两种模式都在 fd 3 上发 SHUTDOWN (预加载停止接受新连接、让在途请求做完、关 server 后退出), 等 3 秒 (`STOP_MS`), 然后终止作业对象
    (旧预加载不读控制帧, 就是等满 3 秒再终止). 后端退出时注销这一代的通道 / 目录, 上面还没完的流失败.
- **路由**: 页面的 `fetch` / `XMLHttpRequest` / `WebSocket` / `EventSource` 都由这个 web 自己的线程发 (src/host `backend.rs` 的 `natives.backend`,
  每个 web 都有 → runtime `fetch/` `FetchClient`: ntex 的 HTTP / WebSocket 客户端, I/O 在 `acde-rt` 线程; acde-dom `core/net/index.ts` 的 `route`). 去哪:
  - 同源资源 (GET / HEAD) → 按最长前缀在包目录和借出的目录里找 (src/host `dom.rs` `Assets::file`, 模块和 source map 也走它): 和渲染器的资源一样
    解开符号链接后核对仍在那个目录里 (`render/net.rs` `within`; 借出目录里指向外面的链接也这样挡住), 不在就当没有.
  - 同源非资源路径、有后端时的 `localhost:<port>` (和 127.0.0.1、[::1]、0.0.0.0) → 自己应用的 unix socket (`Dial::Socket`, `init.sockets`; 没出现或
    拒绝连接时重试 10 秒). 没有后端的 web 同源非资源路径失败, `localhost` 走下面的网络.
    响应在报文自己的长度上结束: 定长 (`Content-Length`) 的收满就发 `End`, 不等后端关连接 (后端不关也一样), 分块的到 0 长度块.
    ntex 4.11 及以前的客户端配上 ntex-io 4.10.0 (2026-11-29) 起的版本时, 定长响应的末尾要从空的读缓冲里解出来, 而 ntex-io 不对空缓冲调解码器,
    只能等读到 EOF; Linux 上 ntex 用 epoll 时 (容器里 io_uring 常被 seccomp 挡掉, 就退到 epoll), unix socket 的对端一关就报 `EPOLLHUP`,
    ntex-net 不读到 EOF 就停了这条流, 于是收满了也报 `A payload reached EOF, but is not complete` (acdev #56). ntex 4.12.0 起客户端先看
    负载是否已完 (`PlStream` 的 `is_finished`), 所以钉 4.12.3. 测试: runtime `fetch/tests.rs` 的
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
  - 和浏览器一样的规则 (页面的源是 `http://acde.local`): 跨源请求带 `Origin`、`Referer: http://acde.local/`、`User-Agent`、`Accept-Language`;
    CORS (acde-dom `core/cors.ts`): 简单请求之外先发 `OPTIONS` 预检 (不缓存), 回答要 2xx 且允许这个源、方法和头 (`*` 只在不带凭据时算,
    `Authorization` 不归 `*`); 响应没有允许这个源 (带凭据时还要 `Access-Control-Allow-Credentials: true`) 就是网络错误 (`TypeError`, `cause`
    以 `CORS:` 开头); 页面只看得到安全名单里的响应头和 `Access-Control-Expose-Headers` 列的. `Request.mode`: `no-cors` 只许 GET / HEAD / POST
    和安全名单里的头, 回不透明响应 (status 0, type `opaque`, 没有头和 body); `same-origin` 不许跨源. 重定向照常跟 (每跳都查 CORS, 换到第三个源后
    `Origin: null`). 跨源请求不带也不存 cookie (所有主机对 `acde.local` 都是第三方, 和 Safari 拦第三方 cookie 一样); 同源 (后端) 的 cookie 照旧.
  - 应用自己的 scheme 的地址 (`acde:window` `serveScheme`, 见 `web-apps.md`「应用自己的 scheme」) 也到自己应用的后端: 原生层把整个地址拆成路径和 `Host`, 加上
    `acde-scheme: <scheme>`, 页面写的同名头去掉; 不带这个头的请求就是 `http://acde.local` 的.
  - 到自己应用后端的请求 (HTTP、同步 XHR、WebSocket、EventSource) 由原生层 (`src/host/backend.rs` `stamped`) 加上 `acde-window: <窗口号>`, 即发请求的应用窗口的
    `acde.window.id` (worker 用开它的页面的; 桌面页不加); 页面自己设的同名头先被去掉, 所以后端可以信它分辨请求来自哪个窗口. 发往网络的请求不加.
    窗口向后端要自己的文档时 (后端渲染的入口、不是资源的同源地址) 还带 `acde-document: 1`: 运行时按导航跟重定向 (到别的 http(s) 源的交给浏览器, 不按 CORS 取), 文档的地址是落到的那个 (同源时),
    见 `web-apps.md`「入口」; 这个头是页面也能设的普通头, 只说运行时会这样做, 不说请求是谁发的.
  - 被禁的请求头 (Host、Cookie、Origin、Referer、Accept-Encoding、`Sec-*`、`Proxy-*` …) 页面设了也不发. 同步 XHR: 包里的文件当场读; 到自己应用后端的 (同源非资源路径、`localhost:<port>`) 走阻塞的 `requestSync` (`js/dom/src/core/net/xhr.ts` `#backendSync`, 同 `exchangeSync`:
    重定向、Cookie、CORS 都照异步的走), 页面线程一直等到响应完 (等的时候不算忙, 卡死检测不报; 窗口关掉或页面线程要停时放弃, 抛 `NetworkError`), 响应上限同 worker 的 `importScripts`;
    页面的同步请求不发到网络 (`src/host/backend.rs` 拒绝 `Dial::Url`, 抛 `NetworkError`). 用途: Electron 应用的 `ipcRenderer.sendSync`.
  - body (acde-dom `core/net/index.ts` `Body`): 读 body (`text()` 等) 用流的 reader 读完且不放锁 (规范的 fully read), 之后 `body.locked` 是 true;
    null body 读了不算 `bodyUsed`. `Response.clone()` 保留 `error` / `opaque` 的 status 0 和 type. URL 带用户名或密码的 `Request` 抛 TypeError.
  - `<video>` 的网络来源 (`backend.mediaRequest` / `mediaAccept`, 见 `web-apps.md`「从后端和网络读」) 走同一个 `exchange` 和同一个 `FetchClient`
    (同样的 `dial`、`stamped`、应用 scheme 的改写), 只是回答的体交给媒体来源、不交页面; 页面只收到头、结束和错误.
  - `Range: bytes=N-` / `bytes=N-M` (N 不大于 M) 照 Fetch 的「simple range header value」是 CORS 安全名单里的头 (`core/cors.ts`), 跨源的范围请求
    不先发 `OPTIONS`; 别的写法 (多段、`bytes=-N`、前大后小) 要预检.
  - 经典 `<script src>` 从别的主机取时不查 CORS (和浏览器一样, 不带 `crossorigin` 的脚本照样执行): `page.ts` 经 `core/net/` 的内部 `scriptSource`, 不是页面能用的接口.
