# render: 文档、DOM 与出帧 (`src/render`)

`src/render` 是 Blitz 包成的渲染引擎: 文档、DOM 原生接口、出帧、canvas、窗框. 改接口先改这里; 模糊与系统玻璃见 [glass.md](glass.md).

- `Document::new(width, height, scale, &Options {base_url, resources: [Resource {prefix, dirs}], default_lang, verify_paint, svg_text_path,
  dark, name})`: 尺寸是物理像素. 同源资源按最长前缀在 dirs 里找 (`render/net.rs` `LocalNet::path`; 前缀表在 `Place` 里, 引擎和 `LocalNet` 共用一份, `Dom::set_resources` 整张换掉, 桌面页收到管家的 `resourceschanged` 时经 DOM 原生方法 `setResources` 换它和页面读资源的那份 `adopt_resources`, 已经取到的不动, libacde#104): 路径先百分号解码, 只许普通的段 (挡 `..`), 也不给以 `.` 开头的段 (`.env`、`.git` 这类); 页面 fetch / XHR / 模块走的 `Assets::file` 用同一个 `resource_file`, 再把文件和借出的目录都解开符号链接 (`canonicalize`), 解开后的文件不在那个目录里就当没有 (2026-11-22: 借出的文件夹里指向外面的链接, 如 `~/Pictures/x` → `~/.ssh/id`, 原来照读); 系统图标走内置前缀 `/acde-icons/`: 地址是 `/acde-icons` 加图标的绝对路径 (acde:icons 的 `icons.lookup` 返回的就是它), 只认解开符号链接后落在图标目录里的文件 (`$XDG_DATA_HOME` 与 `$XDG_DATA_DIRS` 下的 `icons`、`pixmaps`、`swcatalog/icons` (AppStream 的应用图标, 商店用), 加 `~/.icons`; 地址本身在图标目录下、解开后落在 `/nix/store` 里的也认 (`in_store`): NixOS 的 profile 里每个图标都是指向各自包的链接, 解开后不在 profile 的图标目录里, 原来系统里原生应用的图标全取不到; store 谁都能读, 交不出私有文件, 链到别处 (如 `~/.ssh`) 的照样不认; 路径先按百分号解码再核对; 清单只在 `net.rs` 的 `icon_dirs`, acdes 应用沙箱把这几处只读绑进去); 前缀不叫 `/icons/`, 免得和应用自己的资源前缀撞名. 系统声音同法走 `/acde-sounds/` (给 acde:sounds 的 `sounds.lookup` 返回的路径用): 只认 `$XDG_DATA_HOME` 与 `$XDG_DATA_DIRS` 下的 `sounds`; 两个前缀共用 `net.rs` 的 `system_file` 一处核对 (同一套数据目录、同样先解码再解开符号链接), 页面的 `<img>`、CSS 经渲染的取资源走它, fetch、XHR 和媒体 (`<audio>` 等, 经 `Assets::file`) 也走它. `file:` 只在开发模式 (`dev_mode`) 读借出的目录, 平时一律当没有, 和浏览器一样 (用户定: 原来任何页面写 `<img src="file:///…">`、CSS `url(file:…)` 都能读到本机任意文件; 中间一版放行过图标目录); 不联网, 读不到回空. `Document` 发句柄:
  `dom()` (JS 线程)、`handle()` (出帧方).
- 线程: 文档由 JS 线程和 `acde-render` 线程共用 (一把锁). 出帧时损伤、切段和面板 (`Finish::run`) 在这把锁外做, 用的绘制缓存和损伤状态在另一把锁 (`Framer`) 里; JS 线程上要清它们的调用 (钉面板、换玻璃偏好、`recover`) 等这一段做完.
- DOM: `Dom` 实现 acde-dom 的 `DomNative` (契约 `js/dom/src/native.ts`, 同名 snake_case). 节点 id 是 u32 不复用, `<html>` 是 0;
  查询是 CSS 像素; 错误说明以 DOMException 名字开头. 改了文档还没 `Dom::commit` 时 render 不出帧, 期间的指针和滚动在 commit 时按顺序放回.
  连在文档上的节点一直活着, 断开的子树有 JS 包装 (pin) 才活; 包装对象按树同生同死, 回收时 unpin, 见 [../web/wrappers.md](../web/wrappers.md).
  `hit_test` 返回节点 id (坐标是视口的, 整页滚动过也对: blitz 的 `hit` 要页面坐标, `element_from_point` 加上视口的滚动; `inert` 的子树不被命中, 点穿到下面的元素: render 的 UA 样式 `UA_EXTRA` 里 `[inert], [inert] *|* { pointer-events: none !important }`, 作者样式改不回来); `metrics` 对根元素照 CSSOM View 给: `clientWidth` / `clientHeight` 是视口的大小 (不是内容的), `scrollWidth` / `scrollHeight` 不小于视口 (acde-dom 的 `scrollIntoView` 靠这个判断整页能不能滚); `caret_rect` / `caret_from_point` / `text_rects` (偏移是 UTF-16). `caret_from_point` 只给 DOM 里的位置: 落在生成内容上 (`::before` / `::after` 的框在 blitz 里是宿主 `before` / `after` 指着的 AnonymousBlock, `parent` 是宿主, 但不在宿主的 `children` 里, 文字是它的子节点) 时换成宿主元素上的位置, `::before` 是 (宿主, 0), `::after` 是 (宿主, 子节点数) (空宿主上的 `::after` 和 Chrome 的 `caretPositionFromPoint` 对过, 都是 (宿主, 0); 宿主有内容时还没对过). 生成内容的节点交给 JS 会被包装成一个不是元素的 `HTMLDivElement`, 读 `tagName` 就抛 InvalidNodeTypeError (MarkText 空段落的 `:empty::after` 占位提示, 点一下再打字就报错). `<select>`: `options` / `option_selected` /
  `set_option_selected` / `selected_index` / `set_selected_index` / `reset_select` / `list_box_option_at`; 选项列表 `open_picker` /
  `close_picker` / `picker_state` (`[select 或 -1, 高亮的选项序号或 -1, 一页几行]`) / `picker_option_at` (-2 在列表外, -1 在列表里但不是
  选项) / `picker_option_rect` / `set_picker_active`; 列表画在 `Frame.plane` 的最后. `Dom::highlight(id)` (`NONE` 去掉, DevTools 的高亮,
  `engine/highlight.rs`): 每帧按当时的布局在整页 (含选项列表) 之上画这个元素的 margin / border / padding / content 四块 (CSS 像素的
  `getBoundingClientRect` 当 border 盒, 按 taffy 的 margin / border / padding 宽度外扩内缩, 颜色是 Chrome 的默认半透明配色), 所以滚动、
  缩放和布局变化都跟着走; 元素不在文档里、`display: none` 或不是元素时不画. 改了就标脏并叫醒出帧线程, 不需要 `Dom::commit`. `scroll_at` 落在打开的列表上时滚列表, 落在外面先关掉它.
- 光标: `RenderHandle::on_cursor(listener)` (`CursorListener`, `Fn(&'static str)`): 指针下的光标变了时在 render 线程上调, 值是 CSS 的关键字
  (`auto` 已经定成 `default` / `text` / `pointer`, 见 `docs/agents/web/web-apps.md`「光标」); 装上时已经有值就先调一次. `Engine` 在每次 `pointer`
  和每次重算 (`resolved` 里真的 resolve 了) 之后取一次, 出帧线程每轮末尾比较, 变了才调.
- 出帧 (物理像素): `RenderHandle {tick(now_ms), frame(), scroll_at, pointer, commit, invalidate, set_waker, on_cursor}`. `scroll_at` 真的滚动了时记下滚过的节点, 并经页面的唤醒回调 (建文档时 `Dom::wake_page_with` 挂上, 往页面线程投任务调 `webnative::request_frame_now`) 给页面要一帧, 页面在那一帧开头 `takeFrame` 取到并发 `scroll` (照规范在下一次更新渲染时发; 不等页面自己要帧). CSS 动画的时钟是单调墙上时间,
  tick 只对齐到 vblank. 脚本的一个任务里 (从任务里第一次经 `Dom` 读写引擎到任务末的 `Dom::commit`) 动画时钟不走: 任务里第一次重算记下当时的时间,
  之后这个任务里的重算都用它 (照 HTML, 文档时间线只在「更新渲染」时前进; 不然一个任务里先起的动画到后面读 `getComputedStyle` 时已经多走了几十毫秒,
  WPT 插值测试的「100s 时长、-50s 延迟」会差 0.01px). 出帧线程的重算不在任务里, 照旧用墙上时间; 时间只进不退. `Frame {plane, panels, size, scale, animating, commit, trace}` (size 是物理像素, scale 是画这一帧时的缩放: 前端靠这两个认出改尺寸或缩放之前画、晚到的帧): plane 是整页 (含画布背景, 不含面板); `panels` 是
  `Dom::set_panel` 钉住的元素 `Panel {id, size, plane, extent, reach}`: extent 是面板里实际画到的范围 (物理像素, 相对这一帧的面板矩形), reach 是同一块换成页面坐标 (CSS 像素, 用这一帧画面板时的矩形和缩放算, 前端报 `panelmove` 用它, 不拿自己记的矩形去拼: 缩放切换时两边不同步, 拼出来的位置是错的; 尺寸或缩放和窗口现在的不一样的帧是改之前画的, 前端不报它的范围, 不然页面会拿旧布局的范围去并新的盒子). `Plane {drawing, layers, damage, damage_rects (最多 8 块), bounds}`;
  layers 是有 backdrop-filter / filter 时切成的段, 每段 `{drawing, bounds, backdrop, filter}` (`Drawing` 出 `scene` / `scene_for`): backdrop 先处理画布上已画的那块再画这段, filter
  先画进临时纹理再合成. 光栅化方 (src/vello) 做 filter 的 drop-shadow、模糊、颜色矩阵, backdrop 的模糊和所有颜色函数 (`Backdrop::effect`:
  按顺序合成一个颜色矩阵, 几个 blur 按平方和开方合并); backdrop-filter 里的 drop-shadow 不做 (同一组滤镜只记一次 warn, 最多记 64 组). 只切最外层; 已有 filter 的元素 (或并进滤镜段的遮罩) 里面再有
  filter / backdrop-filter 时, `Split` 把里面那棵子树交给 `render/layers/flatten.rs` 的 `Flatten` 就地画成图: filter 的子树 (去掉滤镜和混合模式的那层加里面的内容,
  更深的嵌套先展开) 经 `render::gpu::filtered` 离屏画进「内容盒加滤镜外扩、截到视口」的纹理再套滤镜 (参数乘设备缩放), 换成一条画这张图的 Fill
  (有混合模式时外包一层带它的图层); backdrop-filter 的背景按规范只到最近的滤镜祖先 (Backdrop Root): 把这棵子树里它之前已画的部分 (补齐没关的层) 离屏画出、
  套滤镜, 裁到元素的形状, 画在元素内容下面. 外层滤镜段里有嵌套效果时整段一次展开. 离屏图按 (命令、滤镜、区域) 留最近 24 张, 合计不超过 32 M 像素 (`KEPT_PIXELS`, 约 128 MiB, 超了先扔最旧的, 最新的一张总留着), 内容没变的帧不重画.
  嵌套最多展开 8 层 (`MAX_DEPTH`), 更深的滤镜照旧不画; 一帧的分段 (`Split`) 共用一个 `Flatten`, 合计最多新画 32 张离屏图 (`MAX_RENDERS`, 用上留着的不算), 超出的照原样画; 两种各记一次 warn.
  这样页面写几千层带滤镜的嵌套元素也不会把栈压爆、不会一帧画几千张离屏图.
  嵌套的 backdrop-filter 只做滤镜本身, 不带系统玻璃 (`--acde-glass`) 的形状和折射; 超过 4096² 的区域不套滤镜, 照原样画.
  带 `mask-image` 的元素 (隔离层的不透明度略小于 1, 直接子层里有 DestIn 遮罩层) 里面的后代有 filter / backdrop-filter 时, 整棵带遮罩的子树一次展开成图, 留在同一段里
  (后代各自切成段的话遮罩只落在最后一段, 前面几段不受遮罩: dopame 启动台的应用图标带 drop-shadow, 网格底部的淡出整个不见),
  遮罩照规范盖在滤镜之后 (遮罩元素自己的 filter 仍走上面的 `masked_after`). 测试在 `tests/render/frame/layers.rs`.
  同一元素既有 `mask-image` 又有 filter: 规范的顺序是先滤镜、再遮罩、最后 clip-path, 但段模型里滤镜由前端在合成时套用, 没有"滤镜之后
  再套遮罩"这一步 (滤镜层一弹出就切段的话, 遮罩的 DestIn 落进下一段新开的空隔离层, 遮罩丢掉, 整块显示: dopame 菜单栏充电闪电成白方块). 所以 `Split` 在滤镜层之后紧跟着
  DestIn 层时 (`masked_after`) 把这层遮罩并进滤镜那一段 (段到遮罩层弹出为止), 并去掉滤镜里的 drop-shadow (`unshadowed`; 只剩 drop-shadow 时不切段).
  内容在遮罩内不透明时 (按规范投影全被遮罩裁掉) 和规范逐像素相同. 和规范不一致的两处: 模糊在遮罩之后做, 遮罩边缘会被柔化; 内容在遮罩内半透明时看不到本该透出的投影.
  按规范的完整修法 (跨 libacde、acdes、acdev: Part 加滤镜之后的遮罩, 各合成器先把阴影和内容画到临时图上再套遮罩), 留作后续.
  回归测试在 `tests/render/frame/layers.rs` (遮罩外的像素和没有这个元素时相同; 模糊保留、遮罩在段内).
  `text-shadow` (vendor/blitz `blitz-paint/src/text/shadow.rs`): 每个阴影是同一段字形按偏移再画一遍, 颜色用阴影的, 写在后面的画在下面, 都在文字之前;
  有模糊时这段字形放进一个 GaussianBlur 滤镜图层 (标准差为模糊半径的一半, 同 box-shadow 和 drop-shadow), 所以带模糊的文字阴影也走上面的 filter 段
  (已有 filter 的元素里面同样就地画成图); 装饰线和 "…" 不带阴影, `background-clip: text` 的蒙版不画阴影.
  窗口之间的毛玻璃 (`setBackdrop`、面板的 `backdrops`) 仍只带 blur / saturate / brightness.
  磨砂的角形: blitz-paint 推带 `backdrop-filter` 的图层时用 `push_shaped_layer` 带上元素的 `Corners {radius, exponent}`
  (`acde-scene` 的 `corner`; `exponent` 是超椭圆指数 `n = 2^k`, 2 是圆弧, CSS `squircle` 是 4), `render::Backdrop` 记下它: `radius()` 有声明时
  用声明的半径 (乘图层变换的缩放), 不再从背景路径猜; `exponent()` 没有声明时是 2. GPU 合成的 `gpu::Backdrop` 多一个 `exponent`, 着色器
  用 acde-scene 导出的 `corner::WGSL` (`acde_corner_coverage`, 建着色器时拼在 `compose.wgsl` 前面; acdes 的 compose 同样拼它), 和 `corner::coverage`
  逐行对应, 公式只在 acde-scene 一处; 前端把面板的磨砂交给
  合成器时带上 `exponent()` (acdes 用 `acompositor_backdrop_v1` 版本 2 的 `add_shaped_area`). 窗口级的 `setBackdrop` 也带角形 (issue 16):
  `effect.shape` 收 `round` / `squircle` / `superellipse(k)` (k 取 1 到 3, 和 `setWindowLook` 的 `corners.shape` 同一个解析 `cornerShape`, `js/page/src/frametheme.ts`),
  胶水只传 k, 原生层 (`webnative.rs` `set_backdrop`) 用 `acde_scene::corner::exponent` 换成 n, `SurfaceCommand::Backdrop` 的效果是
  `[半径, 模糊, 饱和, 亮度, 指数]`; C 接口不改结构, 指数放在 `AcdeCommand.thickness` (Backdrop 本来不用它). 没写 shape 时是圆弧 (n = 2).
- 输入法 (text-input-v3): 网页和原生应用走同一条路, 页面不直连输入法、不画候选框 (候选框由输入法自己画在合成器的输入法弹出层). 宿主的
  `platform::Window::text_input()` 返回 true 时 (surface 的 `textInput`; acdes 的窗口客户端绑到 `zwp_text_input_manager_v3` 时为 true), 页面胶水
  `js/page/src/ime.ts` 的 `InputMethod.of` 用 surface `setTextInput(text, cursor, anchor, purpose, hints, x, y, w, h)` 报焦点输入框的状态,
  不带参数是关掉. 输入框和文本域报 `value` 与选区; contenteditable 报的是整个编辑区的纯文字 (`js/page/src/text.ts` 的 `surrounding`:
  从光标起按文档顺序向前、向后各走到 4000 个 UTF-16 单元或编辑区边界为止, 不拼全文; 块级元素 (按标签名单) 之间和 `<br>` 处换行, 偏移在这个窗口里算), 选区的点可以落在元素上
  (`(行元素, 子节点序号)`, CodeMirror 打字后常这样放), 照规范按子节点边界换算; 光标矩形用 `textPoint` 换成旁边的文本节点和字符偏移,
  空行没有文本节点时取那一行元素的盒子. 原生层 (`render::TextInput::new`) 把 UTF-16 的文字和偏移换成 UTF-8 字节, 超过 4000 字节时以光标为中心截取 (落在字符边界),
  发 `SurfaceCommand::TextInput(Some(TextInput {surrounding, cursor, anchor, purpose, hints, rect}))`, 关掉是 `TextInput(None)`; 窗口客户端照此
  enable / set_surrounding_text / set_content_type / set_cursor_rectangle / commit (或 disable + commit). `purpose`、`hints` 照协议的
  content_purpose / content_hint, 由 `TextEntry.contentType` 按 `type` 和 `inputmode` 定 (密钥输入框是 password 或 pin 加 hidden_text、sensitive_data,
  不送周边文字). 输入法的结果每个 done 按协议的顺序成事件: `imedelete` (x、y 是光标前后要删的字节数, 页面按报出的文字换回字符; 输入框和文本域直接删, contenteditable 按上报时同样的走法从光标定出要删的范围, 选中后经 `deleteText` 删, 编辑器收到 `beforeinput` / `input` (`deleteContentBackward`), 不直接改 DOM)、
  `imecommit` (key 是文字)、`imepreedit` (key 是预编辑文字, 空串是清掉; x、y 是预编辑里的光标, 字节). 预编辑文字由页面画在光标处 (带下划线,
  `position: fixed` 挂在 `document.body` 上). 开着 text-input 时按键由合成器先交给输入法, 输入法不要的才回到窗口, 页面不再问输入法要不要某个键.
  `text_input()` 为 false 的宿主 (acdev 的宿主窗口) 只用 `setImeArea` 给系统输入法定位, 结果同样以 `imecommit` / `imepreedit` 进来. C 接口不转发 `TextInput`.
- 动画曲线 (`acde_scene::motion`): 合成器的窗口动画只用这一份. 两档 `Preset`: `Standard` 是临界阻尼的弹簧
  (响应 0.35 秒, 不过冲, 约 0.51 秒落到 0.1% 内, `Curve::length`), `Reduced` 是 0.15 秒线性淡入淡出且不缩放、不位移 (`moves()` 为假); 桌面只能选档, 不能给数值.
  `Ease` 是 CSS 的五个缓动关键字 (`linear`、`ease`、`ease-in`、`ease-out`、`ease-in-out`, 三次贝塞尔按 x 二分求 y), `acde:windows.animate` 的 `easing` 用它;
  两者的线上编号 (`to_wire` / `from_wire`, 按名字查 `Ease::wire_of`) 供 acdes 的合成器协议用; 弹簧落到 0.1% 内的时刻按常量算, 不在每帧求解.
  `Curve::css(n)` 把曲线按 n 段采样成 CSS 的 `linear(…)` 缓动, 时长取 `length()`:
  页面要和合成器的动画同步时 (桌面切换时滑动桌面层) 从 `acde:desktop` 拿这两个值, 不在页面里另存一份 (用户选 B).
- 嵌套文档 (`nested/`, `<iframe>` 用): 子文档在自己的线程上有自己的 `Document`; `Dom::nest(元素, 子文档的 RenderHandle, 子页面的 Inbox, 尺寸)`
  把它挂到父文档的 `<iframe>` 上, 返回 `Nesting` (子文档一侧拿着, 放下时摘掉, 画面一起清掉; 每次挂上有个编号, 摘的时候核对, 同一个 `<iframe>` 换了新子文档后旧的摘不掉新的). 父文档的 render 当子文档的出帧方:
  子文档出了新帧 (它的 waker 给父文档投 `Cmd::Nested`) 时取走, 整帧 (`Frame::whole`) 缩成 CSS 像素后当 `<iframe>` 的图 (`set_canvas_picture`,
  blitz 画在内容盒里); 父文档的 `tick` 也给子文档走钟 (子页面要帧时 (`Nesting::request_frame`) 往它的 `Inbox` 投 `frame`, 子文档在动画时转给它的
  `RenderHandle::tick`), 子文档要帧或在动画时父文档的帧也报 `animating`, 宿主就一直给父文档走钟; 父文档排版后内容盒变了就往子页面投 `resize`.
  宿主给父文档的 `pointer` / `scroll_at` 落在 `<iframe>` 内容盒里时换成子文档的坐标转给它 (父文档不滚, 子文档滚了由它自己的唤醒回调给子页面要帧), 移出时给子文档 `pointer(-1, -1)`;
  子文档的光标 (`on_cursor`, 经 `Cmd::NestedCursor`) 在指针悬在它上面时就是父文档的光标.
- `Dom::capture(id, scale)`: 单独录一个元素 (拖动图标), 单边超过 2048 缩小; JS 拿 `picture` 编号 (`dom.rs`, 每个 web 留最后一个).
- canvas 2D (acde-dom `dom/canvas.ts` 编成命令流, `Dom::canvas`): 要像素的都在 GPU 上 (render `gpu.rs`, 用 `acde::gpu::Gpu::publish` 登记的设备):
  历史太长时压平成一张图再接着记 (见下一条), canvas 当图片源是 `GpuImage`, `shadowBlur` 用 `blur.wgsl`,
  `getImageData` / `toDataURL` (`toBlob` 经它) 同步读回. 没有设备 (`Gpu::publish(None)`, 如 acdes 用 CPU 画页面时) 画布没有纹理, 这两个改由
  `acde::render::gpu::set_cpu_raster` 登记的 CPU 光栅器把画布的场景画成整张 RGBA8 (非预乘、逐行、宽 × 高 × 4 字节, 长度不对当作没画出) 再裁出要的区域;
  谁也没登记时照旧给全透明 / `data:,` (`toBlob` 得到 0 字节). 光栅器的反预乘和预乘要互逆: 它给的直通像素当直通的图 (`ImageAlphaType::Alpha`)
  原样画回去要得到同样的预乘值 (反预乘四舍五入即可); 否则每次压平都让半透明的像素漂一点 (vello 的近似反预乘反复 50 次最多漂 10).
  提交都拿 `Gpu::submit_lock`. `drawImage` 一张 SVG 的 `<img>` 时按它的自然尺寸画成场景
  (blitz-paint `svg_picture`, 和 `<img>` 同一画法). 路径在 render `canvas/path.rs` 里按变换建好; 没有子路径时 `closePath` 什么也不做 (HTML 规范; kurbo 的路径不能以 ClosePath 开头, 否则描边时 panic). `ctx.filter`: acde-dom 解析 `<filter-value-list>` (无效的值不改, 长度只认 px),
  命令 14 送效果 (blur、brightness、contrast、grayscale、hue-rotate、invert、opacity、saturate、sepia、drop-shadow; url() 不支持);
  有滤镜时每次绘制先把它的范围 (加上效果外扩, 裁到画布) 画进一张图, src/vello `Offscreen::filtered` 依次做 (`blur.wgsl` 的
  `blur_rgba` 全通道模糊、`matrix.wgsl` 颜色矩阵、drop-shadow 是 alpha 模糊再垫在下面), 再画回去; 阴影还按没滤过的形状算.
  `imageSmoothingEnabled` / `imageSmoothingQuality` 随 save / restore, 命令 16 送 0 (关) 到 3 (high), render `canvas/commands.rs` 映射成采样质量:
  关是 `ImageQuality::Low` (最近邻), low 和 medium 是双线性, high 是 `High`; `drawImage` 和图案的填充、描边、文字都按它. SVG 的 `<img>` 和没有设备时的画布当图片源是场景, 不受它管.
  画布位图的上限 (`canvas::limits`, 页面经 `dom.canvasLimits()` 拿): 边长不超过设备的 2D 纹理上限 (`max_texture_dimension_2d`, 再封顶 32767;
  没有设备时 32767), 面积不超过 2^28 = 268,435,456 像素 (同 Chromium). 规范没写上限, 浏览器各自处理: 超过上限的画布没有位图, 命令丢掉
  (`Canvas::run`), 读回全透明, `toDataURL` 是 `data:,`, `toBlob` 回 null (规范: 没有像素或序列化失败); 新建 2D 上下文时超限 `getContext('2d')`
  回 null 并在控制台警告 (同 Safari), 已有的上下文改到超限时只警告 (之后同上); `getImageData` 的区域比面积上限还大时抛 RangeError (同 Chromium
  分配 ImageData 失败). 边长超过 4096 的位图由 src/vello `Offscreen::draw` 分块画 (见 gpu.md「大画布」), 读回按 64 MiB 一段. `filter` 和
  `shadowBlur` 的范围仍限 4096² 像素, 更大时这次绘制的滤镜 / 阴影不画.
  画布本身不认文档: 命令流里的文字经 `canvas::Shaper` 排版, `drawImage` 和图案按种类与编号经 `canvas::Env::source` 找来源; 文档里的画布用 `tree.rs` 的
  `CanvasEnv` (文档的字体, 来源是文档里的 `<img>` 和 `<canvas>`).
  图案 (`createPattern`) 要的是像素: `Env::pattern` 取来源的图 (`Source::raster`), 来源是场景 (没有纹理也没留 CPU 位图的画布, 即 CPU 会话里
  用矢量命令画过的画布; SVG 的 `<img>`) 时按它的像素大小画成图, 有离屏设备用 GPU, 没有用登记的 CPU 光栅器; 画布的这张图留在 `Canvas.raster`,
  画布一变就丢. 来源找不到时这个填充 / 描边样式是透明的 (不沿用上一个样式). acde-dom 的 `createPattern` 拿 canvas / `OffscreenCanvas` 时先
  `drawImage` 进一张新 `OffscreenCanvas` 并立刻送出命令 (`canvasSources.snapshot`, `dom/bitmap.ts`), 图案用这份拷贝, 以后在原画布上画不影响图案
  (HTML 规范); `CanvasPattern` 持有它的来源对象, 否则没人引用的离屏画布被回收、节点从文档删掉, 图案就没了来源. `repeat-x` / `repeat-y`
  的条带裁剪只伸到画布外一个画布大小 (`Style::clip`), 不用 ±1e7: vello GPU 粗光栅是 f32, 那么长的边在条带上下画出零碎的横纹.
  画布的 `width` / `height` (acde-dom `dom/canvas/element.ts` `HTMLCanvasElement`) 是解析好的数, 在 `[ATTRIBUTE_CHANGED]` 里清掉、下次读时才向原生 `getAttribute`:
  2D 上下文每个绘制调用 (`#check`, 包括 `lineTo`、`moveTo`) 都读这两个属性看位图有没有变大小, 以前每次两回原生调用 (约 0.4 µs 一回),
  画路径多的页面 (选区的蚂蚁线、套索的活线) 页面线程忙的时间里有 5–9 % 花在这里. 属性的所有写法 (`setAttribute`、属性赋值、`Attr.value`、
  `toggleAttribute`、`removeAttribute`) 都经 `dom/element.ts` 的 `setAttribute` / `setAttributeExact`, 它们都调 `[ATTRIBUTE_CHANGED]`;
  只有带命名空间的写法不调, 而 `width` / `height` 属性在空命名空间.
- canvas 2D 的压平 (render `canvas/mod.rs` `settle` / `flatten`): 画布记的是命令, 页面每帧把留着的命令整段重画一遍; 历史一直不清
  (不清屏、半透明拖尾、`clearRect(0, 0, 0, 0)`) 时把它压平成一张图再接着记, 内存和每帧的开销才有上限.
  - 怎么压: 有离屏设备时画成纹理 (`gpu::draw` → `restart`); 没有时用登记的 CPU 光栅器画成整张 RGBA8, 留作画布的位图 (`restart_cpu`,
    读回和当图片源直接用它). 两个都没有时压不了, 命令留着, 警告一次, 再攒够一次的量才重试.
  - 什么时候压: 跨过帧边界还留着的工作量超过一个画布面积加 256×256 像素时, 在下一次送来的命令记完后压. 帧边界是文档出一帧
    (`Engine::paint`) 和离屏画布 present (`OffscreenCanvases::frames`), 都调 `Canvas::carry`.
  - 工作量 (`work`): 每条命令盖住的画布像素加 1024; 描边取「长度 × (线宽 + 两个 4 像素的瓦片)」和外框里小的那个, 文字是字数 × 字号².
    盖满画布的 `clearRect` / 不透明 `fillRect` 把命令连同工作量丢掉, 所以每帧清屏的画布从不压平, 一帧分几次送来 (换着写几个画布) 也一样.
  - 条数上限 20000 (`ACDE_CANVAS_MAX_COMMANDS`): 每条命令后都查, 数的是上次压平 (或压平失败) 以后新记的条数, 不算压平后重开的裁剪层;
    所以一次送来很多命令也有上限, 比上限还深的裁剪栈也不会每条都压. 设成 0 完全不压平 (只为诊断).
  - 像素: GPU 上压平按 8 位取整一次 (预乘值差 2 以内), 同浏览器的 8 位画布: `rgba(0,0,0,0.08)` 的拖尾不压平时 alpha 到 255,
    压平后停在 253 左右 (Chrome 硬件画布 249、软件画布 244). CPU 上 vello_cpu 每次合成本来就是 8 位, 光栅器换算互逆时压平不改像素.
- `createImageBitmap` / `ImageBitmap` (acde-dom `dom/bitmap.ts`): 把 `<img>`、`Blob`、`ImageData`、canvas、`OffscreenCanvas`、`ImageBitmap` 画进一个
  `OffscreenCanvas`, 支持裁剪矩形、`resizeWidth` / `resizeHeight`、`imageOrientation: 'flipY'`、`premultiplyAlpha` (WebGL 上传时按它, 不看
  `UNPACK_FLIP_Y_WEBGL` / `UNPACK_PREMULTIPLY_ALPHA_WEBGL`); `<video>` 来源报 `NotSupportedError`. 2D `drawImage` 和 WebGPU 外部拷贝收它.
  `ImageBitmap` 可以克隆 (按像素), 也可以经 `postMessage` / `structuredClone` 转移 (照样按像素复制, 源对象随后关闭).
- 画布的 origin-clean (acde-dom `dom/canvas/origin.ts`, 照 HTML 规范): 每个能画的来源 (`drawable`) 带 `clean`, 都按真正拿来画的那份像素记, 不看现在的属性:
  - `<img>`: 解码出来的图自己带 (blitz fork 的 `RasterImageData::origin_clean` / `SvgImageData::origin_clean`, 由取它的那次回答定: `NetHandler::opaque`,
    即 `loadResource` 按回答的最终地址判的不透明; 应用包里直接读盘的、`data:` 的是干净的), 页面经 `dom.imageOriginClean(节点)` 读节点现在手上那张图的;
    所以先载跨源的图再把 `src` / `srcset` 换成同源地址, 手上的还是跨源那份, 照样不干净; 同一个地址 (同一个模式) 的缓存把这个标记一起带给别的 `<img>`.
    还没有解出来的图 (没有 `src`、还在载) 照 Chrome 什么也不给, 也不污染: `drawImage` 不画、`createPattern` 是 `null`, WebGL `texImage2D` 是
    `INVALID_VALUE`, `new VideoFrame` 是 `InvalidStateError`; 坏了的图 (取或解码失败) `drawImage` / `createPattern` 抛 `InvalidStateError`
    (`surface.ts` `drawable` 的 `usable`). blitz 还不按 `srcset` / `<picture>` 选候选, 只取 `src`, 只有 `srcset` 的图算还没解出来.
    `drawImage` 记下的是命令, 原生过后才按节点取图来画, 中间图可能换了 (改了 `src`, 新回答到了): 命令带上页面查过的干净与否, 记成干净的
    `<img>` 到画的时候不再干净就不画 (render `Env::source`); WebGL 上传只取干净的图 (`image_pixels`). 图案 (`createPattern`) 照 HTML 留下
    当时的像素: `<img>` 和画布一样先复制进一块画布 (`canvasSources.snapshot`), 污染跟着复制走.
  - `<video>` / `<audio>`: 打开成功时记下 (`origins.mediaOpened`), 换源时清掉, 没打开的算不干净. 能打开的只有这几条路, 都是干净的: 网络和后端按 CORS 取
    (没过 CORS 就打不开, 重定向的每一跳都查), 包里的文件只给页面同源的地址, `blob:` / `data:` 经 `fetch`, `srcObject` 的流来自摄像头或干净画布的
    `captureStream`.
  - 画布和 `OffscreenCanvas` 看自己有没有被污染; `ImageBitmap` / `VideoFrame` 落到它们内部的画布 (建的时候是把来源画进去的, 污染跟着过去).
  - `transferControlToOffscreen` 之后的占位 `<canvas>`: 只在它的 `OffscreenCanvas` 那边交来过帧、而且没有一帧是被污染的画布交的时候才干净
    (`OffscreenCanvases::taint` → `CanvasFrame::clean` → render 记在占位节点上, `dom.placeholderClean`; 页面 JS 里污染了 `OffscreenCanvas` 时经
    `offscreen.taint` 告诉原生). 照 Chrome, 占位画布的 `toDataURL` / `toBlob` 不报 `InvalidStateError`, 但不知道干净时按被污染处理.
  画了不干净的来源 (`drawImage`、把它的图案设成 `fillStyle` / `strokeStyle`) 就把画布标成被污染 (`origins.taint`, 不能恢复); 被污染的画布
  `getImageData` / `toDataURL` / `toBlob` / `convertToBlob` / `captureStream` 抛 `SecurityError` (`canvases.pixels` / `toDataURL` 里也查一遍), 它的
  `ImageBitmap` 克隆或转移是 `DataCloneError`; 不干净的来源交给 WebGL `texImage2D` / `texSubImage2D` (`webglSource`)、WebGPU
  `copyExternalImageToTexture` 或 `new VideoFrame` 抛 `SecurityError`, 所以 WebGL / WebGPU 的画布本身不会被污染. 错误的类型和文字照 Chrome (逐条对过).
  以前没有这个标记, 跨源 `<img>` 画进画布后 `getImageData` 能读出像素.
  - `<img crossorigin>` 照 HTML / Fetch 按 CORS 取: 没有属性是 no-cors (跨源的回答不透明, 图不干净); 空值、`anonymous` 和别的值是 cors、
    凭据 same-origin; `use-credentials` 是 cors、凭据 include. CORS 检查看最终的回答 (重定向的每一跳都查), 没过就是失败: 触发 `error`, 没有图,
    不是一张不干净的图 (失败的一次让 `<img>` 没有图, 之前那次取来的也不留; 只有最新一次的回答落到它身上, 被换掉的那次晚到的回答只进缓存; 照 Chrome, `src` 设成空串立刻是 `error`,
    删掉 `src` 丢掉在取的那次和手上的图, 不触发事件). 图片缓存的键带上模式 (blitz `net::image_key`: 空模式就是地址, 否则 `"<模式> <地址>"`), 同一个地址 no-cors 取来的不透明的图
    不会顶替 CORS 的那份, 反过来也一样. 改、加、删 `crossorigin` 和改 `src` 一样重取 (blitz `mutator.rs`), 这次的结果照样触发 `load` / `error`
    (JS 的 `ATTRIBUTE_CHANGED` 带上属性真变了没有, 和原生同一条规则; 设成原来的值什么也不做); `new Image()` 设 `.crossOrigin` 同样.
    以后按 `srcset` / `<picture>` 选候选时也要经 `load_image`, 用 `<img>` 的 `crossorigin` 取 (`<source>` 没有这个属性). CSS 图片 (背景、`list-style-image` 等) 一直是 no-cors. `createImageBitmap(blob)` 干净,
    `createImageBitmap(img)` 跟着那张图. 应用包里的文件、`data:` 和同源后端的回答是页面自己的源, 不管有没有属性都干净.
  - `<video crossorigin>`: 媒体一直按 CORS 取 (见 `web-apps.md`「媒体」), 属性只定凭据 (`use-credentials` 带, 其余不带), 所以从不放出 no-cors 的帧;
    不带 CORS 头的跨源视频打不开, 比 Chrome (no-cors 照放、画布被污染) 严.
  2D `drawImage(video)` 画视频当前的帧: 有帧 (`readyState` 至少 `HAVE_CURRENT_DATA`) 时按种类 1、视频节点的编号交给原生, `CanvasEnv::source` 取节点的
  画面 (`video_image` 放的那张图), 尺寸是 `videoWidth` / `videoHeight` (`video_size`); 还没有帧时什么也不画, 照标准不报错.
  `drawImage` 和 `createImageBitmap` 经同一个钩子 `canvasSources.resolve` 把图片源换成画布; `ImageBitmap` 和 `VideoFrame` (`dom/videoframe.ts`)
  各自往上接一层, 都是接在已有钩子的后面, 不是替换: 模块有环 (bitmap → webgl → videoframe → bitmap), 谁先跑说不准, 替换会把先接上的那个丢掉.
- `OffscreenCanvas` (`dom/bitmap.ts`, 有 2D 和 WebGL 1 / 2; `webgpu`、`bitmaprenderer` 还没有, `getContext` 给 `null`): 页面和 Worker 用同一份
  2D 上下文代码 (`dom/canvas.ts` 的 `Context2d`, 对外是 `CanvasRenderingContext2D` 和 `OffscreenCanvasRenderingContext2D`) 和同一份 WebGL
  (见 [webgl.md](webgl.md)), 区别只在画布背后的「面」(`SURFACE`: 编号加原生接口).
  页面上的面是一个不挂在文档上的 `<canvas>` (经文档那条路, 能 `drawImage` 页面上的图); Worker 里是 `offscreen` 原生表 (`src/host/dom/offscreen.rs`,
  Worker 里装), 画布放在本线程的 `render::OffscreenCanvases` 里, 图片来源只有本线程的画布, 文字用起 Worker 时传进来的页面字体
  (blitz `CanvasTextShaper`, 共用页面文档的 `FontContext`); WebGL 交出的画面经 `OffscreenCanvases::show` 换成这块画布的内容 (`Canvas::image`:
  一张图的场景, 位图就是那张图), 2D `drawImage`、`ImageBitmap`、占位读的都是它. `transferToImageBitmap` 复制一份再清空 (2D 用命令 47,
  WebGL 把面按原大小重置); `convertToBlob` 经 `toDataURL`, WebGL 的给 PNG.
  没有上下文的 `OffscreenCanvas` 可以转移给 Worker (只带宽高); Worker 里 `createImageBitmap` 还不能解码 `Blob`.
  `<canvas>.transferControlToOffscreen()` 把画布变成占位 (之后 `getContext`、改宽高都报 `InvalidStateError`), 交出的 `OffscreenCanvas` 带着占位的节点编号;
  转移到 Worker 后 `offscreen.attach` 把它记在 `OffscreenCanvases` 里. Worker 每个任务结束 (`onTaskEnd`) 先送出命令再 `offscreen.present()`:
  变过的占位画布交出场景 (`CanvasFrame`), 经起 Worker 时带进来的页面线程 `Post` 回到页面, `Dom::canvas_frame` 按占位的大小缩放后设成它的图
  (和 `canvas_image` 一样记进 `gpu_canvases`, 页面 `drawImage` 这个 `<canvas>` 拿到的就是这一帧). Worker 的 `requestAnimationFrame` 跟页面出帧:
  Worker 要帧时报 `animationframe`, 页面下一帧 (页面隐藏或挂起时不发) 用 `workers.frame(id, time)` 发 `frame` 事件, Worker 跑回调.
  页面线程自己用这个 `OffscreenCanvas` 画时还不会显示到占位上.
- 选项 `default_lang` (默认 zh-Hans)、`dark` (事后用 `set_dark` 改, 都只改
  viewport, 媒体查询和 `matchMedia` 跟着变). 页面能用的偏好类媒体查询: `prefers-color-scheme` (`dark` / `set_dark`)、`prefers-reduced-transparency`
  (`set_glass` 的减少透明度, 见 `docs/agents/dev/build-run.md` 的玻璃通透度)、`prefers-reduced-motion` (acss 现在恒为 `no-preference`, 还没接系统的值). 系统颜色 `AccentColor` / `AccentColorText` 跟 `set_accent` (`Option<[u8; 3]>`, 见 `docs/agents/dev/build-run.md` 的强调色). `semantics(root, limit, offscreen, invisible)`: offscreen 时不按可见范围剪, invisible 见 `docs/agents/web/inspect.md`「看和操作桌面」. `<iframe>` 不由 blitz 加载
  (`skip_iframe_content`): 子文档另有自己的 `Document`, 经 `Dom::nest` 嵌进来, 见下「嵌套文档」一条. 增量录制见 vendor/blitz; `ACDE_PAINT_VERIFY=1` 每帧再整页录一次比对 (测试用). 图片缓存最多 256 张 /
  64 MB. 所有入口 `catch_unwind`.
- 窗框 (`decoration.rs`): `Decoration::scene(&Bar {title, width, height, scale, style, fullscreen})` → 物理像素的场景 (背景 #f4f2f7; `FrameStyle::Mac`:
  左边三个 12 px 圆点 (关闭 / 最小化 / 全屏), 标题居中截断; `FrameStyle::Windows`: 右边三个 46 px 宽的按钮 (最小化 / 最大化 / 关闭, 1 px 线画的图标,
  `fullscreen` 时最大化换成还原), 标题靠左截断; 没有悬停效果). `FrameStyle::current()`: `ACDE_FRAME_STYLE` (`mac` / `windows`), 没设或别的值时
  Windows 上的单应用是 `Windows`, 别处是 `Mac` (宿主窗口给出完整桌面时 `FrameStyle::follow_session`, 跟 Linux 会话一样). `Bar::button_at(x, y)` 是按钮命中, `FrameStyle::grab_hints` 是标题栏 (按钮区外) 和四边四角的 hint. 测试 `tests/render/paint/decoration.rs`.
  `Bar.theme` (`FrameTheme`: `active` / `inactive` 两组 `FrameColors {background, title, line, buttons}`, RGBA, 没给的用默认; 失焦的组没给的项用
  有焦点的; `style` / `side` (`ButtonSide`) / `align` (`TitleAlign`) 没给时按 `Bar.style`: `Mac` 是左边、居中, `Windows` 是右边、靠左) 和
  `Bar.active` 只改样子; 按钮放在哪一边时命中和 `FrameTheme::grab_hints` 跟着换边. `buttons` 给圆点上色 (不给是红黄绿), 给图标上色 (不给是标题色).
- 帧率面板 (`hud.rs`, 宿主窗口的调试用, 谁画、数从哪来见 acdev-next `docs/agents/hostwin.md`「帧率面板」): `Hud::scene(Option<&HudStats>, scale)` → `Hud::SIZE`
  (236 × 112 逻辑像素, `Hud::pixels(scale)` 是物理像素) 的场景: 圆角深色底, 大字 FPS (按平均帧间隔着色: 不超过预算的 1.25 倍绿、2 倍以内黄、
  更长红), 平均 / 最长帧间隔和每帧光栅化时间, 下面是最近 `Hud::BARS` (120) 帧的帧间隔柱 (同样着色, 高度到 3 倍预算封顶) 和 1 倍、2 倍预算两条线.
  `None` 是「idle」(一秒内没有新帧). 字和窗框共用 `draw_line`, 等宽字体 `ui-monospace, SF Mono, Menlo, monospace`.
- 构建失败的横幅 (也在 `hud.rs`, 宿主窗口在 acdev dev 的构建失败时画, 见 acdev-next `docs/agents/hostwin.md`「构建失败的横幅」): `Hud::banner(标题, 行, 宽, scale)` →
  宽 × `Hud::banner_height(行数)` 逻辑像素的场景: 圆角深红底、左边一条红, 13 px 粗体白色标题, 下面每行 12 px 浅红, 同一种等宽字体.
  放不下的行截断加省略号, 和窗框标题共用 `decoration.rs` 的 `fitted` (按字二分找最长的前缀).
