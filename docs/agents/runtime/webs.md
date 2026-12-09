# desktop web / window web

每个 web 有自己的 DOM、CSS、JS 堆、render 文档和 surface.

- **渲染 (会话)**: 每个 web 一个 xdg_toplevel, 自己光栅化 (acdes 的 `crates/paint`, 三块轮转的 GBM 画布, 见它的 `docs/agents/window-paint.md`), 经 linux-dmabuf 交给合成器. 窗口 id:
  桌面 0, web 窗口从 `1<<20` 起 (Broker 发), 和原生窗口同一空间. 应用窗口先是居中的 `free` 窗口, 页面尺寸是清单的 `size` (默认 800x600),
  Broker `grant` 时加上窗框的高 (`Frame.windowSize`), 整个窗口不超过屏幕.
- **输入**: 合成器按 z 找到指针下的窗口; acdes 的 `crates/window` 转成 shell 事件; 滚轮的默认滚动、:hover 和光标在 render 线程上. pointermove 对齐到帧
  (acde-host `host.ts`: 两次派发之间的样本都留着, 下一个 `frame` 或别的事件前派发一次, 最后一个样本是派发的事件, 全部样本给
  `getCoalescedEvents()`, 每个样本带自己的 `pen` (数位笔的压力、倾斜), 见 `docs/agents/web/web-apps.md`「指针事件」; model 的 `Inbox` 也不再合并移动).
- **记住位置** (`src/places.ts`): 窗口没了时合成器发 `windowgone`, Broker 按应用 id 记最后的 rect (全屏的记进全屏之前的) 到
  `$XDG_STATE_HOME/acde/windows.json` (`ACDE_STORAGE` 为空时只在内存); 下次打开且没有别的窗口开着时摆回 (露出屏幕不到 48 像素或标题栏
  在屏幕上沿之外时照旧居中). 只有桌面能隐藏 / 显示 / 提前 (`acde.windows.hide` / `show` / `focus`); 应用的 `minimize` 由运行时最小化 (见 `docs/agents/runtime/window-model.md`「窗口状态」;
  会话里由合成器执行, 发 `windowstate`).
- **窗框**: 应用窗口 (清单 `frame` 不是 false; 桌面和面板没有) 有一条标题栏, **不在页面的文档里**: `<html>`、`innerHeight`、`100vh`、`resize`
  都只是内容区. 窗口表的 rect、grab hint、backdrop 是含窗框的整个窗口; 页面给的 `setGrabHint` / `setBackdrop` 是页面坐标, 加上窗框高再交出去,
  窗框的 hint (标题栏移动, 四边 4 px / 四角 10 px 改大小) 优先. 会话里是 acdes 的 `crates/window` `decoration.rs` 在页面 surface 上开的同步 `wl_subsurface`
  (`set_window_geometry(0, -H, W, 整高)`, 自己的画布 plane `usize::MAX`); 宿主窗口里见 `docs/agents/runtime/window-model.md`「宿主窗口」. 三个按钮 (样式见 render 的「窗框」, `ACDE_FRAME_STYLE`: 红绿灯或 Windows 的最小化 / 最大化 / 关闭) 按下和松开在同一个上时发
  `framebutton {key}` (`close` / `minimize` / `fullscreen` / `restore`), acde-host 调 `acde.window` 的 `close()` / `minimize()` / `requestMode`.
  标题是 `document.title` 或 `acde.window.setTitle`, 经 surface 的 `setTitle` (`webapp.ts` 的 `WindowTitle`): 页面从没给过标题时才用 `label`, 之后标题短暂变空也保留上一个. 高度由桌面经 `setWindowLook({titlebarHeight})` 声明
  (见 `docs/agents/runtime/desktop.md`), 启动器从原生 `titlebarHeight()` 取, 没有时用 `frame.ts` 的缺省 `Frame.HEIGHT` (32), 经 `WebInit.titlebar` 和
  `claimSurface(token, {frame})` 交给 surface; 画法在 render 的 `Decoration`. 全屏时窗框照旧在. `acde:inspect` 看不到窗框
  (页面坐标加 `contentOffset`).
  - **换窗框**: `acde.window.setFrame(frame, controls?)` (`js/page/src/windowframe.ts` `WindowFrames`) 查参数、调 surface 的 `setFrame` (回新的 `contentOffset`,
    inspect 和渲染报告按它换算坐标), 再把选择 (`FrameChoice`) 经 `window.setFrame` 报给启动器; 启动器记在窗口上, 页面重起 (导航、重载) 时放进 `WebInit.frame`,
    新文档的 `claimSurface` 直接按它认领 (浮层的按钮样式随后补一次 `setFrame`), 不会先闪一下清单的窗框.
    显隐同理: 本地会话里页面重起时宿主窗口的表项随旧 surface 去掉, 启动器在结束旧页面前记下窗口现在藏没藏 (`#keepShown`), 重新 grant 和
    `WebInit.hidden` 都用它, 不再按打开时的 `hidden: true` (清单 `window.hidden` 的应用, 如 Electron) 把重载后的窗口藏起来.
  - **CSS 环境变量**: 浮层窗口 (`frame: 'overlay'`) 收到 `titlebararea` 时, js/dom 的 `WindowControlsOverlay.set` 先经 DomNative `setEnvironment`
    把 `env(titlebar-area-x / -y / -width / -height)` 设成那块区域 (页面 CSS 像素, 带 `px`), 再发 `geometrychange`, 事件处理里读到的样式已是新值;
    按钮收起 (四项都没有) 时收回这四个名字, `env()` 用页面写的后备值 (没写后备时整条声明无效), 和浏览器一样. 一路是 render `Dom::set_environment` → blitz
    `BaseDocument::set_environment` → acss `Engine::set_environment`, 只有用了 `env()` 的元素重算.
  - **拖动区 (`app-region`)**: render 每次重算样式和排版后 (`Engine::resolved`) 按文档顺序走一遍元素 (`render/geometry.rs` 的 `Geometry::drag_regions`): `app-region: drag` 的元素
    的边框盒 (页面 CSS 像素, 带变换的取外接矩形) 加进拖动区, `no-drag` 的从已有的矩形里挖掉, 结果最多 256 个矩形; 和上次不同时记下并叫醒页面,
    页面下一帧经 `takeFrame` 的 `regions` 拿到, 交给 `WindowSelf.dragRegions`. 页面一侧把它和 `setGrabHint` 给的提示并成一张表 (`remote.ts`
    的 `GrabHints`): 任一边变了就在微任务里先发一条空提示清空, 再发拖动区 (edges 为 0, 即移动窗口), 最后发 `setGrabHint` 的提示 (后发的在重叠处优先,
    所以页面自己的改大小提示压过拖动区). `setGrabHint` 照旧: 宽或高 ≤ 0 清空页面给的那部分, 其余追加 (最多 256 条). SDK 里 `setGrabHint` 标为过时,
    新代码用 CSS `app-region`.
- **钉住的面板** (Dock、菜单栏、弹出层): 桌面页面调 `acde.desktop.pin(element, {margin?})` → `{update(), unpin()}`, 元素成为单独的 `pinned`
  窗口, 状态和 React 树还在同一个文档里. `pinned.ts` 量元素的布局框 (DomNative `layoutRect`: 不带任何 transform 的边框盒) 和画出来的框 (DomNative `rect`, 即 `getBoundingClientRect`: 带元素自己的 `transform`、`translate`、`rotate`、`scale` 和祖先的变换), 表面取两者的并, 所以缩小、从 `scale(0)` 长出这类留在布局框以内的动画只在表面里面画, 动画期间表面的尺寸和位置不动 (只按画出来的框量时表面每帧改尺寸, 合成器又晚一帧换上, 收起、长出时会抖、会跳), 用 `translate(-50%, -50%)` 之类摆到别处的元素表面也盖得住; 输入区域是画出来的框, 点得到看见的地方 (并上 render 报的绘制范围 `panelmove`, 页面坐标由 render 用画那一帧的面板矩形算 (`Panel.reach`); 绘制范围记在当时的视口坐标里, 视口宽高或 `devicePixelRatio` 变了就丢掉重量, 并完截到视口以内是裁边不是平移), 要令牌 (`Shell.grant({mode: 'pinned', rect})`),
  再开一个 toplevel (acdes 的 `crates/window` `panel.rs`; 宿主窗口里是 owner 为桌面的表项), `Dom::set_panel` 让 render 单独画它 (`Frame.panels`). 输入区域只是
  元素画出来的框, 照命中测试的规则只在 `pointer-events: none` 或 `visibility: hidden` 时为空 (`opacity: 0` 照样收输入, 淡入的菜单一开出就能点),
  指针送回同一个文档; 主窗口或任一面板有焦点就算 `activate`. 重新量 (量不到时 `hide`) 只有两条路: 元素自己的尺寸变了 (ResizeObserver, 当时就量;
  字体、图片这类不经 DOM 改动的排版变化靠它), 以及只要有面板钉着, 整个文档的 DOM 改动 (MutationObserver, subtree) 和任何动画、过渡事件
  (在 document 上捕获, 祖先上的过渡结束也收得到) 让所有面板在下一帧重量 (按帧合并的 `#schedule`), 变了才发 `placePanel`; 最后一个面板取消钉住时停止监看.
  量的是不带 transform 的布局框, 所以 Web Animations (`element.animate`, 不发 DOM 事件) 只动 transform、opacity 时不用重量.
  要令牌之前就 `set_panel`, 元素从此不画在主窗口里: 面板生效前它哪儿都不显示, 不会出现“看得见、点击却落到下面窗口”的一段
  (桌面页的主窗口在 background 层, 应用窗口盖在它上面); 令牌要不到时取消 `set_panel`, 元素回到主窗口. backdrop-filter 转成 `set_backdrop`.
  `pin(element, {keyboard})`: `'on-demand'` (默认, 点到面板时才给键盘) 或 `'exclusive'` (面板开着时独占键盘, 菜单这类用键盘打开、要立刻接按键的);
  别的值在页面里抛 TypeError. 它经 surface 的 `openPanel(…, exclusive, userOnly, popup, parent)` 进 `SurfaceCommand::OpenPanel { exclusive, user_only, popup, parent }` (弹出窗口见 `docs/agents/runtime/desktop.md`) (C 接口是
  `OPEN_PANEL` 的 `flag` 和 `number`), 由前端决定怎么做 (acdes 的 layer 面: Exclusive / OnDemand; `user_only` 的面板报给会话管家, 见 `docs/agents/runtime/desktop.md`「面板与占边」).
  `pin(element, {reserve: {edge, thickness?}})` 让面板在输出的一条边上占一条 (像 layer-shell 的 exclusive zone; 不给 thickness 时是从那条边到面板远端的距离,
  跟着量的结果变), 经 surface 的 `reservePanel(id, edge, thickness)` 交给运行时. 占边的面板沿那条边的矩形补成关于视口中线对称 (`#measure`: 窄的一侧补到和另一侧一样宽,
  输入区域仍是元素的盒子): acdes 的 layer 面只锚在那条边上、由合成器沿边居中 (矩形从 0 起时当成占满整条边), 绘制范围只往一侧多出去时不补,
  元素在屏幕上就整个偏到另一侧. `reserve(r)` 改了边就按新的边重量一次. 宿主窗口 (`State::work_area`) 用输出减去显示着的面板占的边得到工作区,
  面板隐藏、挪动、改尺寸、取消钉住或输出变了时重算 (`refill`): `filled` 的窗口跟着改 rect, 全屏不管工作区; 工作区变了给 Broker 发
  `workarea {x, y, width, height}`, 启动器把它放进发给每个 web 的 `screen` 消息和 `WebInit.screen.workArea`
  (`acde:window.output.workArea`). 不写 reserve 的面板什么都不占. 钉住后用句柄的 `reserve({edge, thickness?} | null)` 就地换占的边或厚度 (不用 unpin 再钉,
  工作区只变一次, 中间没有整个输出的一步; `null` 不再占, 不认识的边或负的厚度抛 TypeError). 一个宿主窗口就是一个输出. 会话里 acdes 的 `crates/window` 把面板做成 wlr-layer-shell 的面, `reservePanel` 设它的独占区, 工作区由 acompositor 算 (输出减去各面的独占区),
  变了经 `acompositor_desktop_v1.work_area` 报给桌面进程, 铺满的窗口由 acompositor 跟着改 rect (acdes 的 `docs/agents/acompositor/desktop.md`「面板」). 元素要是 stacking context, 不带祖先的裁剪和透明度.
  `acde.desktop.requestGrab(kind)` / `releaseGrab(kind)` (`'pointer'` | `'keyboard'`, 别的值抛 TypeError; 只有桌面页面有) 和应用窗口的
  `acde.window.requestGrab` / `releaseGrab` 同一条路: 经桌面页面自己的 surface 的 `request_grab`, 由会话 (acdes 转给 acompositor) 决定给不给; Dopame 的确认卡片用它抢键盘.
  `acde.desktop.setDoubleClick('fill' | 'minimize' | 'none')` (SDK `DoubleClickAction`) 声明双击标题栏做什么, 随时可以再设, 下一次双击就按新的;
  不认识的值抛 TypeError. 桌面页面和声明了 `acde:desktop` 的系统应用窗口都有 (经自己的 surface 的 `setDoubleClick`, 整个宿主一份), 服务没有;
  会话里 (acdes) 桌面页设的经管家传到每个应用进程, 系统应用设的只管它自己的进程 (acdes `docs/agents/manager/apps.md`「窗框设置」).
  `acde.desktop.setFrameTheme(theme | null)` (SDK `FrameTheme`: `active` / `inactive` 各 `{background?, title?, line?, buttons?}`, 颜色是
  `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa` / `rgb()` / `rgba()`; `buttonStyle: 'dots' | 'glyphs'`, `buttonSide: 'left' | 'right'`,
  `titleAlign: 'center' | 'start'`, `light: {active?, inactive?}`; 每次给的是整个主题, 不和上次的合并) 声明运行时画的标题栏的样子, 运行时照旧画、命中、拖动和双击.
  检查在 SDK `FrameThemes.parse` (`@acde/api/manifest`; 坏颜色和别的取值抛 TypeError; 不认识的键 (各层) 不再报错, 忽略并记一行 warn:
  以后加的可选键在旧运行时上不出错, 但这次修改 之前的 acdert 仍会抛, 桌面要先探测), 转成 19 个数交给 surface 的 `setFrameTheme` (整个宿主一份,
  `State.theme`). 设了就重画所有开着的有窗框的窗口 (`Msg::Theme`), 焦点变化时窗口换 `active` / `inactive` (`Msg::Active`); `null` 回到
  今天的样子. 谁有它、会话里怎么传同 `setDoubleClick`.
  `acde.desktop.setWindowLook(look | null)` (用户同意的跨仓接口; SDK `WindowLook`, 类型在 `acde-api/src/types/window-look/`):
  `{corners: {radius, shape?}, shadows: {focused: ShadowLayer[], unfocused: ShadowLayer[]}}`, `ShadowLayer` 是 `{x, y, blur, spread, color}`,
  含义同 CSS `box-shadow` 的一项外阴影 (逻辑像素; 颜色同 `setFrameTheme`, 一般写 `#rrggbbaa`), 每档按 CSS 列表的顺序 (写在前面的画在上面), 最多 4 层;
  `radius` 0–256; `shape` 用 CSS `corner-shape` 的写法: `round` (默认, 圆弧)、`squircle` 或 `superellipse(k)`, k 取 1–3; 胶水把它解析成 k 交给原生层
  (`WindowLook.superellipse`), 换成合成器的超椭圆指数 `n = 2^k` 只在 `acde_scene::corner::exponent` 一处做 (acdes 发给合成器时), 别处不写 `2^k`. 声明窗口的外圆角和聚焦 / 不聚焦两档阴影, 由合成器画;
  每次给整套, `null` 回到直角、没有阴影. 检查在 js/page `frametheme.ts` 里的 `WindowLookReader` (和窗框主题无关, 只因 `js/page/src` 文件数已到阈值暂放这里, 整理该目录时挪出; `WindowLookReader.parse`: 缺键、越界、坏颜色、超过 4 层抛 TypeError,
  不认识的键忽略并记一行 warn), 转成一串数 (`radius, k, 聚焦层数, 每层 x y blur spread 颜色, 不聚焦层数, …`; `null` 不带参数) 交给
  surface 的 `setWindowLook`, 原生 `WindowLook::from_numbers` 还原 (每档超过 4 层或数目对不上时整套丢弃, 不靠 JS 一侧的检查) 后发 `SurfaceCommand::WindowLook(Option<WindowLook>)`. 只有 acdes 的桌面进程用它
  (经 `acompositor_desktop_v1` 版本 6 交给合成器, 只管窗口外圆角与阴影, 磨砂的角形按各元素自己的 CSS 带出, 不取这里的指数; 见 acdes `docs/agents/acompositor/desktop.md`「窗口外观」); acdev 宿主窗口
  和 C 接口 (`ffi.rs`) 不处理. 桌面要先探测 (`desktop.setWindowLook?.(…)`): 可选方法, 不提契约级别.
  **页面不支持深色时用 `light`**: 主题带了 `light` 的配色时, 页面没声明支持深色的窗口改画 `light` 那套 (缺的项用运行时默认, 不借深色主题的);
  声明了的照旧用 `active` / `inactive`. 规则同浏览器: 根元素计算后的 `color-scheme` 含 `dark`, 或根元素没写 (`normal`) 而 `<meta name="color-scheme">` 的内容含 `dark`;
  页面同时声明了 `light` 时, 还要 `prefers-color-scheme: dark` 成立 (系统是深色, 或 `emulate` 成深色) 才算深色, 也就是页面此刻画成深色时.
  **没有主题时** (单独跑的应用, 没有桌面设 `setFrameTheme`) 深色页面的窗口画运行时的深色默认 (`FrameTheme::DEFAULT_DARK`), 别的画浅色默认.
  禁用的最小化按钮按标题文字的颜色取 16% 不透明度 (深色标题栏上也看得见).
  web (acde-host `frame.ts` `Frame.followScheme`, 只给有窗框的应用窗口) 在页面载入后判断一次, 之后只在影响配色的地方变了时 (50 ms 合并一次)
  再判断: 文档节点的子节点、根元素的属性和子节点、`<head>` 的子节点, 以及 `<head>` 每个子元素的 `name` `content` `rel` `href` `media`
  `disabled` 属性和 `<style>` 的文字; 每次判断时按当前的 `<head>` 重新挂. 一个观察器都不带 `subtree`: acde-dom 只要文档里有带 `subtree`
  的观察器, 每次 DOM 变动都要取目标的全部祖先逐个查 (`mutation.ts` `interested`), 改样式会慢约 25%; 也不观察 `<body>`.
  照 CSS 的规则先读根元素计算后的 `color-scheme` (每次判断读一次), 它是 `normal` 时才看 meta (应用自己切到深色时在根上写 `color-scheme: dark`, meta 还是 `light dark`); 另外监听页面 `matchMedia('(prefers-color-scheme: dark)')` 的 `change`. 结果变了才经 surface 的
  `setPageDark(dark)` 交给 hostwin (`Entry.dark_page`, `Msg::PageDark`, 画在 `Bar.dark_page`). 只经 CSSOM (`insertRule`) 改的
  `color-scheme`, 以及 `<body>` 里的 `<style>` 不触发重新判断. 回归基准 `bash scripts/dom-perf/bench.sh` (无头, 有窗框的应用里 1 万个
  节点的创建和改样式, 每边多轮中位数); 设 `BASE_ACDERT` / `BASE_APP` 时与基准版本交替跑, 任一项比值超过 `DOM_PERF_LIMIT` (默认 1.1, 即不超过基准版本的 110%) 退出码非零. 还没判断时当作不支持. 会话侧待实现 (会话的标题栏还没有主题).
  `acde.desktop.on('edge', fn)` (SDK `ScreenEdgeEvent` `{type: 'screenedge', edge: 'top' | 'right' | 'bottom' | 'left', entered, output}`):
  指针进入、离开屏幕的一条边时各发一次 (角上是两条边各一次), 给桌面藏起菜单栏和 Dock 时用; 只发事件, 不动焦点和输入. 边的判断在 acde-model
  `ScreenEdge::touched` (离边不到 1 个逻辑像素, 且那一侧外面没有别的输出; 边的变化 `ScreenEdge::changes`). 会话里 acompositor 不报屏幕边 (旧合成器的 `screen_edge` 随 repo-split 删掉, Dopame 没有用它); 宿主窗口 (hostwin `App::moved`) 按宿主内容区算, 指针离开宿主窗口时离开所有边, `output` 是 `host`, 宿主窗口不论是否全屏都发
  (运行时不抓窗口外的输入). 宿主窗口给 Broker 推 `edgeenter` / `edgeleave` (`key` 是边, `title` 是输出), Broker 转给桌面和声明了 `acde:desktop` 的系统应用.
  调试端点 `pointer {x, y}` 把指针移到屏幕坐标 (经 `Shell.inject` 的 `move`, 和真的移动走同一段), 用来模拟指针到边.
  `acde.desktop.on('gesture', fn)` (SDK `GestureEvent` `{type: 'gesture', action, phase, fingers, dx, dy, scale}`, 只给桌面): 触控板上系统留给桌面的手势,
  照 macOS 的触控板手势: `action` 是 `desktops` (左右轻扫, 默认四指, 切虚拟桌面)、`fullscreens` (左右轻扫, 默认三指, 在当前桌面的全屏窗口之间切换; 没有全屏窗口时桌面什么也不做)、`overview` (向上, 调度中心)、`app-windows` (向下, App Exposé)、`launcher`
  (拇指加三指捏合, 启动台)、`show-desktop` (拇指加三指张开)、`notifications` (两指从右边缘向左, 通知中心). 一次手势是一个 `begin`、若干 `update`、一个 `end`
  (手指离开: 桌面按走了多远决定做完还是退回) 或 `cancel` (又落下手指或锁屏: 退回); `dx` / `dy` 是从开始到现在手指走的逻辑像素 (手指的方向, 不受自然滚动影响),
  `scale` 是捏合相对开始时张开的倍数 (小于 1 是捏拢), 轻扫恒为 1, 桌面据此让动画跟手. 哪些手势归桌面、几根手指由 `acde:input` 的触控板设置定 (`swipeDesktops`、`swipeFullscreens`、
  `swipeOverview`、`swipeAppWindows`、`pinchLauncher`、`spreadDesktop`、`swipeNotifications`), 没归桌面的手势交给指针下的应用 (`zwp_pointer_gestures_v1`).
  会话里来自 acompositor 的 `acompositor_desktop_v1.gesture` (版本 21; `fullscreens` 动作从版本 22 起), 由 acdes 的窗口客户端转成 `gesture` 通知; 宿主窗口没有.
  `acde.desktop.on('windowmenu', fn)` (SDK `WindowMenuEvent` `{type: 'windowmenu', window, x, y}`, 只给桌面): 用户在某扇窗的标题栏或页面拖动区上按了右键 (原生程序的标题栏右键同样算),
  桌面在 `x`、`y` 弹它的窗口菜单; `window` 是窗口表的窗口号, `x`、`y` 是全局逻辑坐标, 与窗口表的 `rect` 同一坐标系. 会话里来自 acompositor `acompositor_window_v1.window_menu`
  (桌面协议版本 23, 窗口对象版本 11; 客户端发 `xdg_toplevel.show_window_menu` 时), 由 acdes 的窗口客户端转成 `windowmenu` 通知; 宿主窗口没有.
- **帧**: `requestFrame` 之后, 上一帧交出去就给下一帧, 两帧之间至少隔最快输出刷新周期的 0.9 倍; 页面没出新帧时退回 wl_surface 的
  frame 回调. `ACDE_WEB_FPS` 指定帧率. 节奏由 `model::Pacer` 管: 默认按定时器 (`wait` / `tick`); 前端有显示器 vsync 时
  `set_synced(true)`, 由 `vsync` 在每个 vsync 出帧 (`wants`: 页面要帧或有动画), 定时器只在停了一阵后的第一帧和 vsync 4 个周期没来时出帧;
  设了 `ACDE_WEB_FPS` 时不跟 vsync. 现在只有 acdev 的宿主窗口 (macOS, `CVDisplayLink`) 用 vsync, 见 acdev-next `docs/agents/hostwin.md`「出帧节奏」.
- **通信**: acde-host `remote.ts` 的 `RemoteBridge` 按 Broker 给的能力建代理 (注入的能力直接用 natives), `define` 登记成内置模块
  `acde:<名字>` (`modules.rs` 用 V8 合成模块, 导出 `{<名字>, default}`). 事件不派到 `window` 上: 页面用模块上的 `on(类型, fn)` 订阅 (返回退订
  函数, 不认识的类型抛 TypeError, 文字是 `acde:<模块> has no <类型> event (<有的类型>)`; `acde:window` 也一样, `WindowSelf` 里的事件名表按 SDK `WindowEventName`
  逐个写, 少一个多一个都编不过, 另加 `shortcut`). 事件和结果都有 SDK 类型 (`types/events.d.ts`、`types/office.d.ts`): 事件按 `type` 区分 (`acde:windows` /
  `acde:launch` 的 `on(短名)` 收 `{type: 'window<短名>', window, …}`, `appschanged`、`download`、`notification`、`screenshot {path, width, height}` 或
  `{path, error}`、`shortcut {key, title: 作用域, window}`、终端的 `output` / `cwd` / `exit`); `acde.window` 的 `grab {kind, granted}`、
  `grablost {kind: 'lost', reason}`, `suspend` / `resume` 没有参数 (运行时还不发). 公共事件、请求和结果里没有 `unknown` 和 `[字段: string]: unknown`
  (SDK `test/types.test.ts` 遍历检查, 也查第 0 级的无类型重载和旧事件都不在了). 产生这些事件的地方用 `satisfies` 对 SDK 类型. 其余调用经 `rpc.ts` 到 Broker (错误原样回来, 回调函数可以跨). 各文档里的
  `acde.<名字>.<方法>` 指 `acde:<名字>` 导出的值.
  - **窗口状态和输出 (页面)**: `acde.window.state`、`requestState(state)` (不行就什么都不变, 没有回答)、`on('state', {state, previous})`.
    状态由运行时决定, 页面没请求的变化 (桌面最小化、窗框按钮、给最小化的窗口焦点) 也发 `state`, 页面必须照事件更新自己, 不能只记自己请求过什么.
    `acde.window.output` 是窗口所在输出的 `{width, height, scale, workArea}` (逻辑像素), 变了发 `on('output')`; 合成的桌面里所有窗口一样
    (Broker 的 `screen` 消息带上 `scale`, `WebInit.workArea` 没给时是整个输出). 窗口位置只是相对当前输出的提示, 应用接口里没有绝对屏幕坐标.
    `acde.window.hostControls` 为真时宿主 (平台) 提供窗口控件, 页面应藏起自己的最小化 / 最大化 / 关闭按钮. 换窗框能让它变 (宿主窗口去掉系统标题栏而又没有浮层按钮时为假):
    宿主发 `hostcontrols` 事件 (`code` 1 / 0), acde-host `host.ts` 交给 `WindowSelf.hostControlsChanged`, 变了才发 `on('hostcontrols')`.
    `requestActivate` 可能被拒或变成提醒用户 (attention), `requestGrab` 可能以 `denied` 拒绝, `animate` 可能立刻做完 (照样发 `windowanimated`).
    桌面 / 系统应用经 `acde.windows.requestState(id, state)` 改任何窗口 (不认识的状态 400, 会话里 501), 收 `on('state')`; `list()` 的每一行都带 `state`
    (SDK `NativeWindow.state` 必有; web 侧 `remote.ts` 的 `WindowList.deliver` 按 `window` 快照 (和 `windowclose`、`windowcrash`) 维护行, 先发 `window`, 再按快照的 `first` / `changed` 推出已过时的 `open` / `title` / `state` / `activate` / `parent` / `desk` / `geometry` 照发,
    没收到过 `windowstate` 的窗口是 `normal`, 换标题不丢状态; `key` 是桌面页重载后也不变的窗口键 (acompositor_window_v1 v4 的 identifier, acdes 原样转成 `key`),
    `window` 快照和 `windowopen` 带了就记在行上, 后来的事件不带时保留, 推出的 `open` 也带上; 合成器不给时没有这个字段), `acde:inspect` 的窗口 (driver 用的) 带 `state`.
  - window web: 清单给的服务和能力; `acde.window` (标题、菜单、关闭、最小化、`requestMode` / `setGrabHint` / `setBackdrop` / `setMaterial` (背景材质, 经 surface 的 `set_material` 交给宿主, 见 `docs/agents/acde-api.md`) /
    `requestActivate` / `requestGrab` / `releaseGrab`、app 级 `shortcut(combo)`; `beforeclose` 返回 false 留住窗口; `request` 是别的应用
    `acde.open(<id>, {…})` 要它打开的东西, 要对方清单的 `open` 允许, 为一个请求开的窗口把它交给第一个 `request` 处理函数, 只给一次:
    这个请求在启动器的 web 初始化里 (`init.request`), 页面第一次注册 `request` 处理函数、把它交出去时先发 `window.requestTaken`, 启动器从初始化里去掉它,
    整页加载 (刷新、导航、devtools 重载) 后的新页面不再收到 (libacde #60); 交出前页面就导航走了的, 请求留着给下一页的第一个处理函数.
    还没有: 窗口开着时后来投递的请求 (`window.request`) 到得比页面注册处理函数早、页面又在注册前导航走了, 这个请求就丢了;
    `acde.window.id` 是自己的窗口号). **系统请求** (SDK `SystemRequest`): `{kind: 'open-link', url}` 和 `{kind: 'open-file', url}`
    (`url` 是 file URL 或绝对路径). `acde.open(request)` 不写目标时运行时挑应用 (`open.ts` `Opener.request`): 链接先给清单 `schemes` 里有这个
    scheme 的应用, 再按今天的 `x-scheme-handler` 默认和原生程序, http / https 最后交给系统默认程序; 文件按 `mimeTypes` 和今天的默认. 要调用方声明
    `openFiles` (桌面不用). `acde.open(<id>, request)` 写了目标时要 `open` 允许, 目标不接受 (链接的 scheme 不在 `schemes`, 文件的类型不在
    `mimeTypes`) 时 409 `not_accepted`. 收到的请求带 `kind`: 链接是 `{kind: 'open-link', url}`, 文件保留今天的字段 (没有 `fs` 的应用
    `{kind: 'open-file', url}`, 有 `fs` 的 `{kind: 'open-file', root, path, file}`). 不带 `kind` 的 `open(<id>, {…})` 回 400 `untyped_request`.
    页面还没 `on('request', …)` 时到的请求 (起窗口的那个和之后推来的) 按到达顺序排着, 第一个处理者装上后在一个微任务里依次交给它 (`remote.ts`
    `WindowSelf.#opening`), 不只留最后一个: 访达一次打开两个文本文件时编辑器冷启动, 两个都要到.
    **私有请求** (SDK `AppRequest<K, Fields>`: 接收方声明自己收的 `kind` 和字段, `on<Task | Page>('request', …)` 按 `kind` 收窄; 和系统请求合成
    `WindowRequest`): `acde.open(<id>, {kind, …})`, 运行时只查目标清单的 `requests`
    有这个 `kind` (没有时 409 `not_accepted`, 不交给对方), 内容由接收方自己查; `open` 照旧决定能叫哪些应用. 目标没写 `requests` 就什么私有请求都不收.
    `open(<id>, request, {parent, modal})` 给新窗口一个父窗口 (应用只能写自己应用的
    web 窗口, 桌面可以写任何开着的窗口; 不存在 404, 别人的 403, 不是窗口号 400); 新窗口居中在父窗口上方, 不用记住的位置; 已在运行的单例应用只收请求,
    不改父窗口. `{newWindow: true}` 要求给已在运行的应用再开一个窗口, 回答的 `running: true` 表示应用本来就在运行; 页面运行时把这些选项原样交给会话管家,
    什么时候真的另开由管家 (acdes) 定. 父窗口、模态记在合成器的窗口表 (hostwin `Entry`、会话 model `Window`), `acde.inspect` 的窗口带 `parent` / `modal`;
    应用拿不到 `acde:windows`; 起原生程序和嵌进 slot 用 `acde:launch` (`start` / `embed` / `close`, 要清单的 `launch` / `slots`).
  - desktop web: 全部服务; `acde.apps` (`list` / `open`), `acde.packages` (`refresh` / `install` / `natives()` / `runNative(id)`), `acde.launch`; `acde.windows` (所有窗口, 加 `kill`、
    `invokeMenu`、`stats`、`focus` / `hide` / `show`、`animate`、session / desktop 级 `shortcut`); `acde.session`; `acde.inspect`. 另收
    `windowmenus`、`windowready`、`windowcrash {reason}`、`windowhang` / `windowresponsive`、`windowshow`.
  - 不在清单里的调用拒绝 (403, `forbidden`).
  - **按调用者层级注入** (外壳模块名单是清单规则 `@acde/api/manifest` 的 `SHELL_MODULES`; 会话里按管家 welcome 的 `tier` 给, 宿主窗口的单应用会话见 `js/launcher/src/local/session.ts`): 外壳模块 (`SHELL_MODULES`: `windows`、`packages`、`session`、`desktops`、`inspect`、
    `desktop`、`setDefault`) 只给桌面页面、声明了它的桌面服务和声明了它的系统应用 (与某个已安装桌面同包的应用); 应用模块 (`APP_MODULES`: `launch`、
    `apps` 只有 list / open、`open`、`openPath`、`handlers`、`window`, 以及管家自己给每个应用页面的 `icons`、`sounds` (按名查图标和声音, acdes
    `docs/agents/manager/system.md`「主题」; 这两个名字也因此不许桌面服务占用, 和管家的保留名单一致)) 给所有应用, 不用声明, 也不用列服务. 声明外壳模块的第三方应用启动时拒绝 (403, `shell_module`).
    没给的模块经 `host.refuseModule` 记下原因, import 时报模块名和缺的声明. 哪个模块要哪条声明只在 SDK `Manifest.importRule(name, app, origin)`
    (`{allowed, missing, reason, unverified}`, app 为 null 是桌面; acde-host 的 `Tiers` / `CapabilityCheck` 和 acdev 的检查都用它).
    **服务的命名空间** (不是系统模块的名字): 运行时按服务名授权, 应用列了 `clock` 就拿到这个服务 `api` 的每个键 (`DesktopServices.start` 把每个键记到服务名上,
    `ServiceCalls.#allowed` 先把命名空间换成服务名再查 `app.services`), 而命名空间是工厂函数的返回值, 静态规则看不到. 所以规则是: 名字在 `app.services` 里 → 许;
    不在但应用列了别的服务 → 许, `unverified` 带一句说明 (`acde:timer resolves only if the service <应用> lists ("clock") provides the "timer" namespace`,
    acdev 把它打成 `note:`); 一个服务都没列 → 拒绝, `missing` 是 null (缺的是提供它的那个服务的名字, 规则不知道), 原因让人写服务的名字
    (`acde:timer is not a system module; if a desktop service provides it, list that service's name in the services of <应用>`; 拼错的模块名也落在这里), 不再让人把命名空间当服务名写进去
    (那样应用要求一个不存在的服务, 启动时 `needs "timer" (service not running)`). 别的名字 `unverified` 都是 null. 新的 `acde:packages` (refresh / install / natives / runNative)
    和 `acde:launch` (`start` 要 `launch`, `embed` 要 `slots`, `close` 只关自己起的窗口: 按窗口的 pid 认 `start` 起的, `embed` 走 claim) 桌面也有.
    系统应用拿到 `acde:windows` 时也收全局窗口事件 (`Tiers.listens`). **窗口列表靠快照补齐**: 启动器不填 `WebInit.windows`, 页面的 `WindowList` 开局是空的. 窗口客户端连上 acompositor 时把现有窗口逐个报成 `first: true`
    的 `window` 快照. 启动器 (`js/launcher/src/main.ts` 的 `#toDesktop` / `#catchUp`、`app/events.ts` 的 `WindowSnapshots`) 在桌面页线程没起来或正在重载时不丢事件:
    - acdes (`native.Windows`): 进程内重载时旧页面的 Surface 放掉、窗口线程结束, 新页面 claim 时重新绑 `acompositor_desktop_v1`, acompositor 重报全部窗口, 窗口号是新的 (整个进程往上数, 不复用),
      `key` 不变, 旧号失效. 所以启动器不重放: 首次起来前的事件按序暂存; 重载期间到的 `window` / `windowclose` / `windowcrash` (旧号) 丢掉, 其余暂存; 线程起来后交暂存的, 再等 acdes 重报.
    - acdev 宿主窗口 (`native.Shell`, 不重报): 启动器记着每个窗口的最新快照, 线程起来后先把开着的窗口按 `first: true` 重放 (`replay()`, 关掉的、崩溃的不算), 再交暂存的其余事件.
    所以页面重载后 `list()` 和事件里的 `key` 都齐. 每个包都按这里注入 (没有 `apiLevel` 的包根本不加载).
    SDK 类型分层: `@acde/api/app` 只声明应用层, `@acde/api/shell` 再加外壳层; 包根声明全部.
- **原生应用** (`launcher.ts`, 只有桌面和声明了 `packages` 的系统应用能调): `acde.packages.natives()` 列可见的 `.desktop` (`{id, name, comment, icon (绝对路径, 按 hicolor /
  breeze / Adwaita 找; `Icon=` 写的绝对路径不在图标目录里时是管家读出来的 `data:` 地址, 因为 `/acde-icons` 只放行图标目录), keywords, wmClass}`, 缓存到 applications 目录的 mtime 变了), `runNative(id)` 用 `gio launch` 起.
- **应用清单** (`acde.apps`, 解析 acde-host `apps.ts`, 校验 acde-api `validate.ts`): `id`、`label`、`icon`、`entry` (默认导出 `WindowApp` 的
  模块, 或 HTML)、`fallback` (HTML 入口的应用在包里没有文件的地址上显示的 HTML 文件, 写法同 `entry`, 缺省是入口, 见 `docs/agents/web/web-apps.md`「入口」)、`capabilities` (只放系统能力: `SYSTEM_CAPABILITIES` 加外壳模块; 不认识的名字和服务名都是错误)、
  `optional` (capabilities 里可以缺的几项, 每项也要在 capabilities 里)、`services` (用到的桌面服务名, 不能是 `RESERVED_NAMES`)、
  `mimeTypes`、`schemes` (打开哪些 URL scheme 的链接, 小写不带冒号, 不能是 `file`)、`requests` (接受哪些私有请求, 小写词, 不能是 `open-file` / `open-link`)、`window` (`{material, preload, hidden}`: `hidden: true` 是应用的窗口一开就藏着, 等页面 `acde.window.show()`; 默认的窗口背景材质, 名字或 `{name, role, group, spacing, overrides, region}`, 清单规则 `Manifest.material` 查形状, 解析后是 `window.material` 或 null; `preload` 是每个文档先跑的模块, 见 `docs/agents/web/web-apps.md`「预加载模块」)、`heapMb` (默认 256, 最小 32)、`size` (页面尺寸, 默认 800x600, 窗框另算; 单应用模式的主窗口铺满宿主窗口, 设了 `size` 时它是宿主窗口内容区的初始尺寸)、`multiple`、`frame` (默认 true)、`backend`、`lifecycle` (`{suspendable?, endsAnytime?}`, 缺省都为 false, 见「挂起与恢复」)、
  `actions` (声明式操作, 见下).
- **声明式操作** (J2): 清单 `acde.apps[].actions` 每项和插件的“工具”同形:
  `{name, description, inputSchema, outputSchema?, annotations?: {readOnly?, destructive?, toolRisk?}, longRunning?, target?: {type}}`. 校验在 `manifest/actions.ts`:
  `name` 同插件工具名 (plugin-api 的 `TOOL_NAME`, 类型和常量都取自副本, 见 `docs/agents/acde-api.md`「plugin-api 副本」: 小写字母开头, 小写字母、数字、`_`、`-`, 至多 64), 同一个应用里不重名; `description` 非空、至多 1024 个字符 (同插件工具说明的上限); 两个 schema 都是 `type: "object"`
  的 JSON schema; `toolRisk` 是 `readOnly` / `risky` / `destructive` (`TOOL_RISKS`); 解析后缺省为 `[]`. 声明是静态的, 管家不运行应用就能列出;
  `readOnly` 只对系统包里的应用生效, `destructive`、`toolRisk` 只能调高档位 (由管家和系统总管执行). 应用在页面里用 `acde:actions` 的
  `handle(名字, (args, call) => 结果)` 注册处理函数 (`page/src/actions/`), 名字必须是清单里声明过的, 返回值用来撤销. `call` 带调用方
  `caller` (`{id, session, run}`, 同插件的 `Caller`, 由管家填写)、`target?`、取消信号 `signal`、`progress(done, text?)`. 结果是 `{ok: true, output?}`
  或 `{error: {code, message}}`; 处理函数抛错记 `failed`, 返回别的形状记 `bad_result`, 没声明 `no_action`, 取消后 `cancelled`.
  帧 (libacde-next#90, 管家一侧 acdes#75): 管家在页面问候后发 `{type: 'operate', id, name, args, caller}` (id 是字符串, 首版不带 `target`) 和
  `{type: 'cancel', id}`, 启动器把这两种事件转给页面 (`APP_PAGE_EVENTS`); 处理函数还没注册时页面先把调用存着, 注册了再交出去,
  每次交出都先发 `pending`, 之后发 `progress` (`done` 是 0 到 1 的比例) 和结果, 都经 rpc `actions.event` 回管家;
  管家发出 operate 后 10 s 没等到 `pending` 就回调用方 `no_handler` 并发 `cancel`, 页面丢掉存着的那条. `result_too_large`、`denied` 只由管家回.
  宿主上没有管家, 本地会话照同一条路做 (`local/dev/operate.ts`, 见 [layout.md](layout.md)「本地会话」), 结果带 `approved: false`.
  参数仍按不可信输入在处理函数里校验; 64 KiB 上限和 `untrusted: true` 由管家加.
- **必需与可选能力** (`broker/access/capabilities.ts` `CapabilityCheck`, 由 `Launchable` 用): 声明的能力 (capabilities 和 services) 默认都是
  必需的, 逐个查状态: `available`、`not-declared`、`unsupported` (平台表不支持或运行时没开起来, 如 fs 的 Finder、office)、`service-not-running`、
  `shell-only` (第三方应用的外壳模块), 要批准的能力 (见「批准」) 另有 `not-asked` (还没问过用户)、`asking` (提示已经弹出, 在等回答)、`denied` (用户拒绝或撤销);
  要批准的能力只有批准了才是 `available`. `reason` 是这个状态的一句话 (`not asked for yet`、`waiting for the user's answer`、`denied by the user` …).
  必需的既不是 `available` 也不是批准的那几种状态 (`not-asked` / `asking` / `denied`, 使用时才问, 被拒只让调用失败) 时应用不进 `acde:apps` 列表和打开方式, 启动报
  `<label> needs "network" (not available on Windows host windows); list it in "optional" to run without it` (平台缺的系统能力写出平台和运行方式,
  404 `unsupported_app`; 有服务没在跑时 503 `service_not_running`, 原因照 `reason`).
  `acdev dev` 重载时新清单要的能力不可用: 记一行这个错误, 开着的窗口留在旧版本, 会话不退出, 改好清单再存就照常重载. 可选的照常启动;
  声明了但不可用的 fs / terminal / network / office 在 import 时报原因.
- **平台支持表** (SDK `src/runtime/platforms.js` 的 `PLATFORM_SUPPORT` / `platformSupport(platform, mode)`, 从包根和 `/manifest` 导出, 运行时、acdev 的
  平台检查和本仓文档都以它为准): 按 `process.platform` × 运行方式 (`session` Linux 会话、`desktop` 完整桌面的宿主窗口、`standalone` 单应用宿主窗口) 给
  `unsupported` (不支持的能力) 和窗口特性 `window.backdrop` (`full` / `approximated` / `unsupported`). 现在 (`manifest/platforms.ts`): Linux 宿主窗口缺 `slots`; Windows 缺
  network、system、bluetooth、audio、devices、power、input、display、idleDetection、office、camera、microphone、slots, 单应用再缺 notifications; macOS 缺
  bluetooth、audio、devices、power、input、display、idleDetection、office、slots (完整桌面不缺 display); 窗口背景滤镜都是 `full`. Linux 会话和 macOS 的行没有实测.
- **`acde:capabilities`** (总是注入所有 web, 桌面和应用窗口都有, 服务没有; 类型 `AcdeCapabilities`): `level` (SDK 的 `API_LEVEL`)、`platform`、`mode`、`window`
  (窗口特性)、`get(name)` / `list()` (所有系统能力、`WEB_CAPABILITIES` 加声明的服务, `{name, kind, state, reason, optional}`)、`request(name)` (状态是 `not-asked` / `asking`
  时经 rpc 问用户, 已经在问的并进同一个提示, 回答之后的状态; 别的直接回当前状态, 不问). 快照在 web 起来时由 Broker 算好放进 `WebInit.tier.capabilities`; 欢迎里没有快照时 (acdev 的宿主会话、
  acdes 的管家都不给) 页面自己算 (`RemoteBridge.#ownCapabilities`, 在 `define` 时): 用 `CapabilityCheck` 按自己清单里的能力、`WebInit.host`
  (启动器的 `process.platform` 和运行方式: 宿主完整桌面 `desktop`、连着管家 `session`、单应用 `standalone`) 和欢迎里的批准算, 一项能力有同名模块的
  (`CAPABILITY_MODULES`) 只有这一页真装上了那个模块才算有, 所以说 `available` 的一定导入得了; 之后批准变了按同样的办法重算那一项. 之后 Broker 发 `permit`
  消息更新 (`{capability, approval, status}`): 提示弹出时 (`Approvals.ask` 调 `changed(…, 'asking')`) 变 `asking`, 回答或撤销后变 `available` / `denied`, `get` 和 `list` 都跟着变.
  应用按状态做事: `not-asked` 调 `request`, `asking` 等, `denied` 告诉用户, `available` 直接用.
- **批准** (`broker/access/approval/permissions.ts` `Approvals`, SDK `APPROVAL_CAPABILITIES`): **仅 `camera`、`microphone`、`idleDetection` 需要用户同意** (`manifest/index.ts`; 同浏览器:
  摄像头和麦克风第一次 `getUserMedia` 时问, 空闲检测 `IdleDetector.requestPermission()` 时问, `broker/access/approval/permits.ts`), 可撤销; 其余能力 (`launch`、`slots`、`terminal`、`network`、`fs.roots` 点名的公共位置、自己的窗口、能力查询、列出和打开应用、
  按类型打开、桌面服务、`office`) 声明即有, 不问.
  系统应用 (和任一已装桌面同包) 不问. 启动时不问, 必需的和可选的一样 (同浏览器): 第一次 `getUserMedia`、`IdleDetector.requestPermission()` 或 `acde:capabilities` `request(name)` 时问,
  是同一个提示 (`reason: 'request'`); 回答「否」、还没答或撤销都只让这些调用失败 (`NotAllowedError` / 403), 应用照常启动、照常在列表里
  (`CapabilityCheck.missing` 不把 `not-asked` / `asking` / `denied` 算缺); 平台不支持的不问, 照旧按 unsupported 拒绝. 没批准的模块不定义, 批准后 web 收 `permit` 再定义, `load()` 拿得到.
  **没批准时的话按当时的状态说** (`Approvals.approval` 四态 `granted` / `not-asked` / `asking` / `denied`, 文字只在 `Approvals.reason`; Broker 自己的 `permit` 仍是
  `granted` / `denied` / `ask` 三态, 管该不该问): import 报 `acde:terminal: "terminal" is not asked for yet; ask for it with acde:capabilities request("terminal")`、
  `… is waiting for the user's answer` 或 `… is denied by the user` (`Permits.reason`, 一个模块有几道门时 (`acde:launch` 的 `launch` / `slots`) 每道没批准的各说一句;
  状态变了 `RemoteBridge.permit` 重新 `refuseModule`, 所以拒绝之后的 import 说的是拒绝); 调用报 `AcdePermissionError` (403, 带 `capability`),
  `code` 是 `denied`、`not_asked` 或 `asking`, 文字是 `<label>: ` 加同一句: `acde:fs` / `acde:office` 里还没问过的公共位置 (`FileAccess.guard`)、
  `acde.launch` / `acde.windows.launch` (`Approvals.allow`)、撤销后的 terminal / network 都走这里 (camera / microphone 走标准接口: `getUserMedia` 自己弹提示, 见 `docs/agents/web/web-apps.md`「摄像头和麦克风」). 决定按应用持久 (`$XDG_CONFIG_HOME/acde/permissions.json`, `{"<app>:<能力>": "granted" | "denied"}`, 不看 `ACDE_STORAGE`);
  拒绝也记 (不影响列表), 桌面收 `appschanged` (`acde:apps` 的 `on('changed')`): 每次决定变了 (`Approvals` 的 `changed`) 都经
  页面胶水 (`js/page/src/host.ts`) 比一次, 列表和桌面上次拿到的 (桌面页面起来时、`list()` 的结果或上一次事件) 不一样才发; `refreshApps` 也走它 (清单变了一定发). 撤销 (`revoke`) 删掉记录: 这一次运行里当作拒绝 (同一次运行不问第二次), 下次运行再问. 撤销后的调用报同样的
  403 `denied`: Broker 侧 (`acde.launch` / `acde.windows.launch`) 当场查, web 侧 terminal / network 的模块和 camera / microphone 的 capture 经
  `broker/access/approval/permits.ts` `Permits` 包一层. 外壳模块 `acde:permissions` (桌面和声明它的系统应用): `pending()`、`answer(id, allow)`、`list(app?)`、
  `revoke(app, capability)`、`on('prompt' | 'answered')` (`permissionprompt {id, app, label, capability, reason: 'request'}`、
  `permissionanswered {id, app, capability, allowed}`). 用户选给应用的文件夹 由管家记 (见 `docs/agents/web/fs.md`「临时借出的根」), 权限界面经管家 `fs.lent({app})` 列出、`fs.unlend({app, name})` 收回;
  下面是 Broker 时期的旧说明, 只剩 `broker/access/approval/permissions.ts` 的接口形状: 每个一行 `{app, label, capability: 'fs.folder-<令牌>',
  decision: 'granted', folder: {label, exists}}` (只给文件夹名, 不给路径; Broker 经 napi `Finder.folders(app)` 读授权文件), `revoke(app, 'fs.folder-<令牌>')`
  经 `Finder.revokeFolder` 删掉授权 (回有没有删到) 并给这个应用的 web 发 `permit` 拒绝: 它离开 `roots()`, 以它为 root 的调用 403 `denied` (`FileAccess.guard`).
  进程里所有 `Workspace` 和 `Finder` 共用一份授权 (`fs/mod.rs` 的 `GRANTS`), 撤销对正在运行的 web 立刻生效. 页面里已有的这个文件夹的句柄活到页面结束;
  同一个页面撤销后再选同一个文件夹, `acde:fs` 仍报 `denied` 到页面重开. 开发、无头和 driver 照常问: dev 请求 `permissions` (待答和已有决定)、`answer {prompt, allow}`、`revoke {app, capability}` (和 `acde:permissions.revoke` 同一份记录和效果,
  回 `{app, capability, revoked}`, 没有决定过的回 `revoked: false`; 桌面和 `<运行时> app` 都能用)
  给 acdev 用 (driver、MCP, 和命令行的 `acdev permissions` / `allow` / `deny` / `revoke`); 每个提示记一行 info (`waits for the user to allow … answer it with acdev allow or acdev deny, …`: 这一行出现在 `acdev dev` 的输出里, 是没有对话框的会话里用户和 agent 知道该做什么的地方), 没人答就一直等, 不自动批准.
  **单应用模式的原生对话框** (`<运行时> app`, 宿主窗口): 提示同时交给宿主的
  `approve(title, message)` (hostwin `Cmd::Approve`, Windows 是 `platform/win32/approve.rs` 的 `MessageBoxW`, 以宿主窗口为 owner, 是 / 否, 默认否),
  一次只开一个, 其余排队; 答案经 `Approvals.answer` 写进同一份 `permissions.json`, 和桌面答的一样. driver 或别处先答了, Broker 调
  `dismissApproval` 关掉还开着的对话框 (它不算回答), 排队的直接丢掉. macOS 是宿主窗口上的 `NSAlert` sheet (`system/approve.rs`, 「Don't Allow」在前、是默认,
  「Allow」), `dismissApproval` 经 `NSOperationQueue.mainQueue` 回主线程 `endSheet` (`NSModalResponseAbort`, 回 null); Linux 是 `org.freedesktop.Notifications`
  的常驻通知 (urgency critical, 不过期), 带 `deny` / `allow` 两个动作, 关掉或点了别处回 null, `dismissApproval` 调 `CloseNotification`; 通知服务没有
  `actions` 能力、没有会话总线或 5 s 内不应 (`CALL_TIMEOUT`, 只管方法调用, 不管等用户) 时回 null. headless 没有对话框 (`approve` 回 null); 回 null 的提示照旧等 driver 或 `acdev allow` / `acdev deny`.
  `devReload` 对主窗口用 `Launchable.app` 重新查一遍 (应用没了、级别不对、平台不支持、服务没在跑各报各的话), 查不过时结束会话, 那行错误是
  `Launchable.ended`: `<运行时> app <id>: <原因>`. **`<运行时> app` 里之前拒绝过的会再问一次** (`PermissionsHost.asksAgain`, 单应用模式为真): 记录里是
  `denied`、这一次运行还没问过的能力, `permit` 当作 `ask`, 问的时候删掉旧记录并记一行 `was denied … in an earlier run: asking again`; 这一次运行里答了「否」照旧不问第二次.
  单应用模式是开发者点名要跑这个应用, 又没有桌面的权限界面; 不这样的话拒绝一次之后这个应用在 `acdev dev` 里再也问不到, 而 `acdev revoke` 要有会话才能用, 只剩手改 `permissions.json`. 桌面和会话里记下的拒绝照旧有效.
  `icon` 是 freedesktop 图标名 (Icon Naming Specification, 和 `.desktop` 的 `Icon=` 同一语义, 如 `accessories-calculator`; 由当前图标主题画), 或 assets 下以
  `.svg` / `.png` 结尾的同源 URL; 运行时原样交给桌面 (`acde.apps.list()`、`windowopen` 的 `icon`).
  过渡 (只留一个版本): 旧的 Dopame 自己的 29 个名字 (`files`、`calc` …) 照收, 清单校验给一条弃用警告并说出对应的标准名; 对照表只有一份,
  `acde-api/legacy-icons.json` (随 SDK 发布), TS 的 `LEGACY_ICONS` / `Manifest.icon(name)` (`@acde/api/manifest`) 和 Rust 的 `acde::icons::standard`
  都读它, 管家 (acdes) 交给桌面前用 `acde::icons::standard` 换成标准名, 所以桌面只认标准名. 名字的字符集按图标规范: 小写字母、数字, 用 `-` `.` `_` 分段.
  对照的取法: 旧的是应用名, 就对到图标命名规范 (Icon Naming Specification 第 4 节) 里应用 (表 4)、类别 (表 5) 或设备 (表 6) 的名字, 不对到文件类型图标 (`*-x-generic`); 规范没有音乐、视频、照片应用的专名, 而 `paint` 已占了 `applications-graphics`, 为让每个旧名各得一个不同的标准名 (桌面主题按标准名画应用插画), `music` 取类别 `applications-multimedia`, `video`、`photo` 取设备 `camera-video`、`camera-photo`.
- **沙箱**: 每个 web 是独立的 isolate, 页面和 acde-host 的 web.js 在同一个 realm. ⚠ 这不是安全边界: 页面碰得到宿主给 web 的原生接口
  (`sys`: 环境变量、读写文件、spawn), 能 import `file:` 模块; 系统调用级的沙箱 (Landlock / seccomp) 还没加.
- **内存和生命周期**: 堆超了只停这个 web (窗口的发 `windowcrash {reason: 'memory'}`, 桌面的重起). 关闭先问 `beforeclose` (3 秒不答就关),
  再停线程、放掉 surface, 它起的原生窗口一起关. 当前任务超过 5 秒报 `windowhang`, 回到循环报 `windowresponsive`, 桌面可以 `kill`.
  desktop web 停了 Broker 重起它 (一分钟最多 3 次). 隐藏的窗口不出帧、画布放掉; 隐藏久了丢弃还没有.
- **挂起与恢复** (J3): 启动器的 `lifecycle('suspend' | 'resume')` 是宿主信号的入口 (会话进程经管家通道发来的帧接到这里, 帧格式定了再接线),
  给页面发 `{type: 'suspend', freeze}` / `{type: 'resume'}`; `freeze` 取清单 `lifecycle.suspendable`. 页面先发 `acde:window` 的 `suspend` 事件, 再交 acde-dom
  `setLifecycle`: 没声明 `suspendable` 的只节流 (`throttled`: 计时器至少隔 1 秒 (`THROTTLED_MS`), 不跑 `requestAnimationFrame`、不要帧), 声明了的冻结
  (`frozen`: 计时器一个都不跑, 留着到恢复); `resume` 先回到 `running` (到期的计时器马上跑, 有帧要就要帧) 再发 `resume` 事件. 进程层面的 cgroup 冻结和降调度优先级
  由 acdes 做. “要结束了”不另造接口: 沿用关窗的 `beforeclose` / `beforeunload` / `pagehide`. 卡死照旧是 `windowhang`.
- **调试**: 每个 web 有名字 (`files#1048576`, 也是事件循环和日志里的名字); 运行中的会话经 acdev 的会话命令 (`acdev eval`、`acdev inspect` 等, 见 `docs/agents/dev/dev-ipc.md`) 调试.
