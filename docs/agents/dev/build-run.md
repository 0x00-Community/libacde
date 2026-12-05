# 构建、运行、平台

本仓库只出库 (rlib + `libacde.so`), 没有可执行文件. 跑起来用前端: 开发机上是 acdev (`0x00-Community/acdev`) 的 `acdev` (`acdev dev`, 窗口模拟器 `acdev-win`), Dopame OS 上是 acdes.

```sh
cargo check -p libacde
cargo test -p libacde
```

页面包和单应用启动器构建时打进二进制 (见 `docs/agents/runtime/layout.md`「js」), 不读外面的 `broker.js`、`web.js`, 也不看 `ACDE_APP`.
验证平台: macOS 和 Windows 11 LTSC x64 (宿主窗口); Linux 的会话在有 GPU 的真机上, Linux 的宿主窗口只写不验.

**Windows**: 只出一个 x64 binary, MSVC v143 编. 要 VS 2022 17.11 以上 (MSVC 14.41+) 的 C++ 工具和 ATL 组件
(`Microsoft.VisualStudio.Component.VC.ATL`): 静态 DXC 的预编译库要新版 STL 的 `__std_*` 和 `atls.lib`, v142 链接不了, 不支持.
CRT 静态链接 (`.cargo/config.toml` 的 `+crt-static`). arm64 暂不做 (没有静态 DXC 的预编译库). `WGPU_VALIDATION=1` / `WGPU_DEBUG=1` 打开
D3D12 调试层 (要装「图形工具」可选功能). 没有: 通知、WebGPU、network / office / 语音. 依赖里不要 winapi
(fslock、async-dnssd 现在是 crates.io 原版, 经 v8 / sspi 会带进 winapi).

在有 GPU 的机器上用 `ACDEV_RUNTIME=<用本仓库编出的 acdev-win> bash scripts/standalone/check.sh` 验证单应用 (`serve --app <id>`): 铺满宿主窗口、从后端取数据、重载时后端重起、
关窗口后以 0 退出且后端和它的子进程都结束; 找不到的应用、没有 `apiLevel` 和级别过高的包以 2 退出. 无窗口模式 (`--headless`), 经开发通道 (`--dev`, 见
`docs/agents/dev/dev-ipc.md`) 观察和操作, 测试包和日志写到 `logs/standalone.*`.

`ACDEV_RUNTIME=<acdev-win> ACDE_MEDIA_FILE=<一个大的 MP4> bash scripts/media-stream/check.sh` 验收后端放的视频边下边读 (libacde #22, 见 `docs/agents/web/web-apps.md`
「从后端和网络读」): 无窗口跑一个带后端的应用, 后端 (`node:http`, 按 `Range` 回 206, 数着发出的字节) 放这个文件, 页面经开发通道建 `<video>`,
运行时照 `scripts/standalone` 以 `serve --app … --headless --dev …` 起. 量到 `loadeddata` 的时间、进程的 RSS (每 50 ms 采一次的峰值和各阶段的值)、播几秒、
seek 到倒数 `ACDE_MEDIA_SEEK_BACK` (60) 秒到新位置交出一帧 (`totalVideoFrames` 加了且 `currentTime` 到了) 要多久、这期间后端发了多少字节,
以及 `buffered` / `seekable` / 事件顺序, 结果写到 `logs/media-stream.*/report.json`. `ACDE_MEDIA_RANGES=0` 时后端不认 `Range` (总回 200 和整个长度),
`ACDE_MEDIA_SOURCE=asset` 时视频作为应用包里的文件放 (对照组: 硬链接进包目录, 所以文件要和产物目录在同一个卷上), `ACDE_MEDIA_PLAY=<秒>` 播多久 (每秒记一次 RSS), `ACDE_MEDIA_LENGTH=0` 时回答不带长度 (分块传输; 和 `ACDE_MEDIA_RANGES=0` 一起才真没有长度). `ACDE_MEDIA_KIND=audio` 用 `<audio>` 放 (只量时间、内存和 `seeked`),
`ACDE_MEDIA_WINDOW=1` 开真窗口 (不带 `--headless`), `ACDE_MEDIA_RSS_LIMIT=<MB>` (默认 4096) 播放时 RSS 超过就暂停、记下第几秒停的 (免得把机器拖垮).
seek 之后还对出现在屏幕上的画面: 每次取 `shot`, 视频中心 32x32 的平均色和 ffmpeg 在目标时间解出的差 24 以内算到了 (`pictureMs`), 最后再记
`drawImage(video)`、`shot` 和 ffmpeg 在当前时间的中心色 (`picture`).

Windows 上用 `bash scripts/backends/check.sh` 验收应用后端 (见 `docs/agents/web/backend.md`「Windows 后端契约」). 测试包 (`scripts/backends/`) 有 Node、Bun 两个带后端的应用和一个旧预加载的;
预加载从并排检出的 acdev (`../acde/src/listen.ts`, 或设 `ACDE_SRC` / 直接给成品 `ACDE_LISTEN`) 现场打包. 每个后端: 页面跑 GET、带体 POST、分块、8 个并发、
2 MiB 双向、WebSocket 文本和二进制 (Bun 另有 1 MiB 消息和发布订阅); 运行时、后端和后端的子进程没有 TCP 监听、UDP 端点、名字带它们 pid 的新命名管道;
Bun 的本代目录在默认 base 下, DACL 读回只有 SYSTEM 和当前用户, 启动时扫掉了预先放的残留目录; 杀后端后重起、子进程一起没了、旧目录删了、场景再跑一遍
(WebSocket 重连); 经 Broker 停止 3 秒内 (SHUTDOWN) 结束、子进程和目录没了; 关窗后运行时退 0, 进程和本代目录都不在. 旧预加载的 node 不起, 打 warn.
不设 `XDG_RUNTIME_DIR` (环境里有就沿用). 结果写到 `logs/backends.*/report.json`. 第二个本地账户打不开套接字目录这一项要手工验证, 脚本不做.

有图形会话的 Windows 上用 `bash scripts/thread-audit/check.sh` 复查双窗口的 JavaScript 与出帧进展. 脚本会调整并关闭自己的宿主窗口,
在 `logs/thread-audit.*` 保存运行时日志、线程采样、截图和各步骤用时.

## 命令

命令行由前端的 `main.rs` 解析, 两边共用的部分交给 `acde_common` / `acde::common` (见 `docs/agents/runtime/ffi.md`).
宿主窗口的 `acdev-win` 只有 `serve [<配置文件> | --config-stdin] [--control-fd N] [--<设置> …]` 和 `--version`, 设置都是参数, 不读下面的环境变量 (见 acdev 的 `docs/agents/serve.md`).
下面的 `<运行时>` 指会话的前端 acdes (Arch 包里仍叫 `/usr/bin/acdert`, 改不改由 acdes 定); `desktop` / `app` / `lock` 对应 `acdev-win serve --desktop` / `--app` / `--lock`.

```sh
<运行时>                                    # 会话: 桌面按 `docs/agents/runtime/packages.md`「桌面包」的规则选
<运行时> --desktop dopame                   # 那个桌面 (id 或包目录)
<运行时> --greeter                          # 登录页 (greetd)
<运行时> desktop <id|目录>                  # 调试桌面 (acdev dev)
<运行时> app <id|目录>                      # 调试窗口: 只跑一个应用
<运行时> lock <id|目录>                     # 预览一个桌面的锁屏页 (`package.json` 的 `lock`, 只在宿主窗口; 会话里由管家开锁屏页, 不认这个命令)
<运行时> desktops                           # 装了的桌面和外部会话 (不要显示器)
<运行时> --version                          # 发行版本和契约级别: <程序名> <版本> (contract level 1); 版本是程序自己的 (`acde::program_version`), `acde::version` 和 C 接口 `acde_version` 给的是 libacde 的
<运行时> --help                             # 用法 (main.rs 直接回, 不起 V8); 不认的选项: 一行原因加一行用法到 stderr, 退出 2
<运行时> doctor [--json]                    # 自检: 宿主文件、GPU (真画一帧)、Linux 的显示; 有错误退出 1 (见下)
<运行时> sessions DIR --package PKG         # 给包的每个桌面写 acdert-<id>.desktop
<运行时> applications DIR --package PKG     # `docs/agents/web/default-apps.md`「默认应用」的 desktop entry 和 acde-mimeapps.list
<运行时> open [--app ID] PATH|URI...        # 在运行中的会话里打开
<运行时> run FILE [ARGS...]                 # 在一个 isolate 里跑一个模块 (runtime 的 tests/ 用)
<运行时> --size 1920x1080 --scale 1         # shell 报输出之前的 CSS 尺寸
<运行时> --launch foot --seconds 10 --stats # 起一个程序; 10 秒后停; 打印 stats 和窗口表
```

前端的 `doctor` 子命令见 acdev 的 `docs/agents/acde-doctor.md`「运行时自检」.

**设置从哪来** (`src/settings.rs`): 运行时库读的设置是进程级的 `acde::settings::Settings` (开发通道、包目录、网页存储、places、配色、后端用的 bun / node、
后端调试端口、页面调试目录、空声音、假摄像头、标题栏样式、绘制校验、canvas 命令上限、web 帧率、profile、代码缓存、GPU 缓存、允许 CPU 设备、JS 目录).
前端在读之前用 `acde::settings::give` 给一份 (`acdev-win` 按 `serve` 的参数给, 之前若已有读过就拒绝, 防止环境里的值先被缓存); 没给的前端 (acdes、本仓库的测试)
第一次读时按下面的环境变量名从环境取 (`Settings::from_env`, 每次读都重新取, 和以前直接读环境一样). 给了设置时, 页面和启动器看到的环境 (`sys.env()`) 里没有
`ACDE_*` / `ACDEV_*`; 启动器经 `sys.settings()`、页面经 `natives.settings` 读设置, 再按需交给子进程 (桌面后端的 `ACDE_DEV`、`ACDE_STORAGE`, 应用后端的 `ACDE_PLACES`).
日志过滤由前端定: `acde::log::init_with(过滤)`, `init()` 用 `RUST_LOG`.

环境变量 (没给设置的前端): `ACDE_PATH`、`ACDE_DESKTOP`、`ACDE_STORAGE` (网页存储的根目录, 默认 `$XDG_DATA_HOME/acde/storage`, 空: 只在
内存, 见 `docs/agents/web/storage.md`「网页存储」)、`ACDE_AUTOSTART=1/0`、`ACDE_DEBUG_DIR`、`ACDE_BUS_NAMES=1/0`、`ACDE_COLOR_SCHEME=light/dark`、`ACDE_SIZE`、
`ACDE_DEV`、`ACDE_HOST_DUMP`、`ACDE_HOST_FAULT`、`ACDE_HUD=1` (宿主窗口开着帧率面板起来, 见 acdev `docs/agents/hostwin.md`「帧率面板」)、`ACDE_GPU_ALLOW_CPU=1` (只为开发和测量: 会话设备 `vello::Device` (acdes) 没有硬件 GPU 时也收 lavapipe 这类 CPU 设备; 宿主窗口和 `Offscreen` 的 `Gpu::open` 不看它, 软件适配器本来就排最后可用, 所以 acdev-win 的 `--gpu-allow-cpu` 不起作用; 见 `docs/agents/graphics/gpu.md`)、`ACDE_GPU_CACHE_DIR` (按用户共享的 GPU 管线缓存目录, 绝对路径, 由启动方给, 默认 `$XDG_CACHE_HOME/acde/gpu`; 见 `docs/agents/graphics/gpu.md`)、`ACDE_CODE_CACHE_DIR` (页面脚本的 V8 代码缓存的根, 绝对路径, 默认 `$XDG_CACHE_HOME/acde/code`; `ACDE_CODE_CACHE=off` 关掉; 见 `docs/agents/web/web-apps.md`「代码缓存」)、`ACDE_HEADLESS=1`、`ACDE_INSPECT_BACKEND=<端口>` (开发模式下后端带调试器起, 0 是空闲端口, 见 `docs/agents/web/backend.md`「后端的调试器」)、`ACDE_SCALE` (headless 的缩放)、`ACDE_AUDIO=null`; shell 的见 `docs/agents/graphics/shell.md`「shell」.

- **配色** (launcher `js/launcher/src/app/appearance.ts`): `ACDE_COLOR_SCHEME` (light / dark), 否则 portal 的 `org.freedesktop.appearance` `color-scheme` (原生 `Appearance`, 只有 Linux; 读不到时浅色),
  进页面的初始化参数 `dark`, 变了发 `colorscheme` 给页面 (`matchMedia` 发 change). 开发通道的 `emulate` 设了值时它优先, 设回 null 时回到系统的值.
  **玻璃通透度** : 同一个门户读取器还读 acdes 自家命名空间 `org.acde.appearance` 的 `glass` (档位号, 0 通透、1 适中、2 着色, 以后加档往后排) 和
  `reduced-transparency` (0 / 1), 读不到时按 0 和否; 进初始化参数 `glass: {level, reducedTransparency}`, 变了发 `{type: 'glass', level, reducedTransparency}`; 页面交 `dom.setGlass`,
  渲染器记进进程级的 `acde_scene::glass::preference()` 并整页重画, 解析 `--acde-glass` 时按它取预设. `Preference.dark` 是页面当前的深浅
  (`setDark` / 初始化参数 `dark`, 即门户的 `color-scheme` 或开发通道的模拟), 预设里按深浅分的值 (如轮廓颜色) 按它取.
  同一个 `reducedTransparency` 也是页面的 `@media (prefers-reduced-transparency: reduce)` / `no-preference` 和 `matchMedia` 的唯一来源 :
  `engine.set_glass` 把它写进视口 (blitz `Viewport.reduced_transparency` → acss `Device.reduced_transparency`), 变了重算样式, `matchMedia` 立即看到,
  做法和 `setDark` 改 `color-scheme` 一样; 不另开读取路径.
  **减少动态效果**: 标准门户 `org.freedesktop.appearance` 的 `reduced-motion` 也由它读, 进初始化参数 `reducedMotion`, 变了发 `{type: 'motion', reduced}`; 页面交 `dom.setReducedMotion`,
  渲染器记进进程级的 `acde_scene::motion::system()` (`Reduced` / `Standard`), 玻璃出现、消失这类形状动画按它取曲线.
  **强调色** : 标准门户 `org.freedesktop.appearance` 的 `accent-color` (`(ddd)`, sRGB 0..1) 也由它读 (原生 `Appearance.accent()`, 变化随 `watch` 来),
  三个分量都在 0..1 时转成 `#rrggbb`, 否则 (门户约定 -1 或越界表示没设) 是 `null`; 进初始化参数 `accent`, 变了发 `{type: 'accent', color}`; 页面交 `dom.setAccent`,
  `engine.set_accent` 写进视口 (blitz `Viewport.accent` → acss `Device.accent`), 系统颜色 `AccentColor` 取它、`AccentColorText` 按对比度取白或黑, 变了整页重算样式,
  `getComputedStyle` 立即读到; 没设或没有门户时两者是默认值 (`#0075ff`、白; 深色 `#99c8ff`、黑). CSS 里没有对应的媒体查询; 要分清没设和选了默认色、或要在变化时做事的页面用 `acde:window` 的 `accent()` / `on('accent')` (见 `docs/agents/acde-api.md`).
  **壁纸亮暗** : 同一个读取器还读 `org.acde.appearance` 的 `wall-tone` (`a{su}`, 屏幕名 → 0 未知、1 亮、2 暗) 和 `primary-output` (`s`, 主屏名),
  原生 `Appearance.walls()` 一次取两项, 变化随 `watch` 来 (`wallTones`、`primaryOutput`). 启动器的 `WallToneOf` (`appearance.ts`) 按自己窗口在 `shell.windows()` 那一行的 `output`
  取值, 这块屏没有值时用主屏, 都没有是 `null`; 门户变了、或每批窗口事件之后 (窗口可能换了屏) 重算, 值变了才发 `{type: 'walltone', tone}`, 页面交 `acde:window` 的
  `wallTone()` / `on('wallTone')` (见 `docs/agents/acde-api.md`). 宿主会话没有门户, 一直是 `null`.
  **语言** (`language.ts`): 有 `LANGUAGE` 时它就是首选语言列表 (冒号分隔, 原样, 只去重, 不补基础语言), 没有时取 `LC_ALL` / `LC_MESSAGES` / `LANG` 那一项; 都没设时用系统的首选语言 (sys `languages()`, hostwin `system/languages.rs`:
  Windows `GetUserPreferredUILanguages`、macOS `NSLocale.preferredLanguages`, Linux 读系统区域 `/etc/locale.conf` 或 `/etc/default/locale`);
  还是没有时 `en-US` (acde-dom 的默认同样是 `en-US`). 这张列表就是 `navigator.languages`; 改语言由管家做 (`acde:session`), 宿主会话没有.
  请求头 `Accept-Language` 由它生成 (acde-dom `core/net/language.ts` `acceptLanguage`): 按顺序, q 值每项减 0.1、最低 0.1, 像 Chrome 那样给列表里没有基础语言的地区标签在同一语言的最后一项后补上基础语言 (`[zh-CN, en-US]` → `zh-CN,zh;q=0.9,en-US;q=0.8,en;q=0.7`).
  运行时自己的文字跟着页面语言 (acde-host `language.ts` `HostStrings`, 中文或英文, 别的语言用英文): `acde:fs` / `acde:office` 的根的 `label`
  (runtime 给英文, web 侧按 `source` / `place` 换: 应用数据、桌面、文档…; 选的文件夹用文件夹名不换), 文件夹 / 打开 / 保存选择器的标题.
- **远程桌面**: `ACDE_BACKEND=rdp` 离屏合成用 RDP 送出 (acdes 的 shell `compositor/rdp.rs`, 见它的 `docs/agents/rdp.md`). 要 `ACDE_RDP_USER` / `ACDE_RDP_PASSWORD` 和证书
  (`ACDE_RDP_CERT` / `ACDE_RDP_KEY`, 默认 `$XDG_CONFIG_HOME/agentos/rdp/{cert,key}.pem`); `ACDE_RDP_ADDR` (0.0.0.0:3390)、`ACDE_SIZE`
  (默认 1440x900)、`ACDE_RDP_SECURITY` (tls / nla). 还没有: 光标形状、Unicode 键和剪贴板、跟着客户端改尺寸、多个客户端.
- **页面的调试方法** (`ACDE_DEBUG_DIR` 或 `ACDE_DEV` 设了时): 页面的 `debug` 服务开 `eval`、`evalOn`、`stats` (`js/page/src/worker.ts`); 往目录里放 `.mjs` 由 Broker 执行的旧做法已经没有了.
- **启动标记**: 每个里程碑一条 info (target `acde_host`) `startup: <标记> ms=<进程启动以来>`: Broker `shell created` / `services starting` /
  `services started` / `shell <里程碑>` (合成器的 `first commit` / `first vblank` / `first native window`) / `autostart`; 每个 web `page load started` / `desktop loaded` (或 `loaded`) / `shell running` / `first frame`.

## 日志和计时

Rust 一律 `log` 的宏, `src/log` (`acde-log`) 装 env_logger: `RUST_LOG` 追加在默认的 `warn,acdev=info,…` 后面; 每行
`<进程启动以来的毫秒> <级别> <线程名> <target>: <内容>`; 写 stderr 在 `acde-log` 线程上 (积压超过 8 MB 丢掉并记数), 退出和 panic 时
`acde_log::flush()`. smithay 的 tracing 进同一个 logger. JS 的 `console.*` 是 target `js`; acde-host 用 `log.ts` 的 `Log` (`Log.clock()` 和
`acde_log::now_ms()` 同一个零点).

页面错误 (`host.rs` `reportError`, 兜底 `rt.rs`) 每行以 isolate 名开头 (`[files#1048576] page error: …`); 不是 Error 的值写「类型 + 值」, 补上
`thrown at` / `rejected at:` 的位置.

计时是 debug 级、target `perf::<段>`, `RUST_LOG=perf=debug` 打开.

| target | 哪里 | 一行是 |
| --- | --- | --- |
| `perf::latency` | acdes 的 crates/window | 输入到上屏: `<kind> owner= ms=`, 分段 `queue` `js` `render` `raster` `present` |
| `perf::task` | src/host | 事件循环里超过 8 ms 的任务: `task ms= hook=`, V8 自己的 `v8` |
| `perf::script` | src/host `modules.rs` | 每个编译的脚本: `<web> module|script <url> bytes= cache=hit|miss|rejected|off cache_ms= ms=` (字符数; 读代码缓存、建字符串加编译的时间); 一次载入的模块图链接加顶层求值 `evaluated <url> ms=` (同步的部分); 写代码缓存 `cached <url> bytes= ms=` |
| `perf::sync` | src/host `backend.rs` | 页面和 worker 阻塞等后端的请求 (`requestSync`, 如后端供的模块): `<web> <路径> bytes= chunks= ms=` |
| `perf::frame` | render | `<web> commit= resolve= paint= finish= ms=`, 面板的 `panel <id> commands= damage ms=` |
| `perf::resolve` | render `engine.rs` | 页面的调用 (量尺寸、`getComputedStyle`、ResizeObserver 送之前的量) 逼着在页面线程上重算样式和排版, 且 ≥ 4 ms 的: `<web> forced ms=` |
| `perf::webgl` | src/webgl | 新建的渲染管线: `pipeline program= cached= ms= key=` (着色器缓存冷时 Metal 在这里同步编译, 一条几十毫秒) |
| `perf::audio` | src/host/audio | 每秒一行: 送到声音输出的混音 `out rms_db= peak= missed=` (`missed`: 页面占着混音器, 输出只好填静音的帧数) |
| `perf::raster` | acdes 的 crates/paint、crates/window, acdev runtime 的 hostwin, src/vello | `job surfaces= wait= record= ms=`, `surface owner= ms=`, 闲时重建 vello 的 `vello trim ms=` |
| `perf::layers` | hostwin `present.rs` | 有 layers 的页面 / 面板: `window= region= layers=重画的/全部 ms=` |
| `perf::compose` | shell | `<输出> elements= ms=`, `rdp elements= rects= ms=`, `plan inputs= layers= damage= route=`, `backdrop window= w= h= blur= ms=` |
| `perf::rpc` | acde-host | web 侧 `call <服务>.<方法> error= ms=`, Broker 侧 `serve …` |

`perf::latency` 来自 `acde_log::Trace`: 进队列 → JS 取走 → commit → 出帧 → 光栅化完 → vblank.

JS 热点: `ACDE_PROFILE_DIR=<目录>` 让每个 isolate 开 V8 采样 profiler (`profile.rs`, 250 µs), 每 `ACDE_PROFILE_SECONDS` (默认 30) 秒和结束时写
`<名字>-<n>.cpuprofile`. 原生调用的时间多半记在调用它的 JS 函数上.

## 依赖从哪来

- crates.io 和 npm, 版本都写死 (Rust `=x.y.z`, npm 精确版本); `js/bun.lock`、`scripts/wpt/bun.lock` 进 git.
- git 依赖一律钉完整提交号 (`rev`), 不跟分支: blitz fork 是子模块 `vendor/blitz` (`Akira-TL/blitz`, `.gitmodules` 写绝对地址: 本仓库在 0x00-Community, 相对地址解析不到),
  它再以 git 依赖取 acss (`Akira-TL/acss`)、taffy (上游 DioxusLabs/taffy) 和 `acde-scene` (`Akira-TL/acde-scene`); 本仓库也直接以 git 依赖取 `acde-scene`,
  和 blitz 钉同一个提交. 怎么一起升见 [release.md](release.md).
- `Akira-TL/*` 是私有仓库, 用 ssh 取: `.cargo/config.toml` 设了 `net.git-fetch-with-cli = true`, cargo 用 git 命令行和本机的 ssh 密钥取.
  检出时 `git clone --recurse-submodules`.
- rusty_v8 的预编译库 (静态库和 `src_binding_*.rs`) 由 `v8` crate 的构建脚本从它在 GitHub releases 上的发布下载.
