# vendor

依赖来自 crates.io, 加上 git: `vendor/blitz` 是子模块 (`Akira-TL/blitz`, `.gitmodules` 写相对地址 `../blitz.git`, 跟着本仓库的 origin 走;
fork 自 DioxusLabs/blitz), blitz 的 taffy 照上游 Blitz 钉 DioxusLabs/taffy 的 git 提交 `4e59968`, acss 和 acde-scene 也是钉提交号的 git 依赖
(见 `docs/agents/dev/release.md`). 根 `Cargo.toml` 用 `[patch.crates-io]` 把 blitz-* 换成子模块里的. 克隆后 `git submodule update --init`.
小补丁不留: stylo、parley、vello、taffy、libseat-sys、fslock、async-dnssd 都用 crates.io 原版 (servo 版 stylo 没有的 `@container`、
`accent-color`、`field-sizing`、`prefers-reduced-motion` 和 SVG 的 `pointer-events` 取值随之没有).

| 目录 | 上游 |
| --- | --- |
| `wgpu-hal` | crates.io `wgpu-hal` 30.0.2 原样拷入, 只改 EGL 建上下文那几行, 见下 |
| `fontique` | crates.io `fontique` 0.12.0 原样拷入, 只改回退字体查询的缓存键 (4 行), 见下 |
| `blitz` (子模块) | DioxusLabs/blitz main `fb297a38` 上接我们的提交: 只留 blitz-dom / blitz-paint / blitz-traits / stylo_taffy / debug_timer (`MIT OR Apache-2.0`) |

blitz fork 和上游结构的不同: HTML 解析用 src/render 自己的 html5ever TreeSink; `build_inline_layout_into` 在 `layout/inline/build.rs`; `paint_scene`
先录进 `acde-scene` 的 `Scene` 再回放 (没有 anyrender, 它的 SVG 画法成了 blitz-paint 的 `svg.rs`); blitz-dom 重新导出 `taffy`, 以及 `style`、`style_dom`、`style_traits`、`parley`、`cssparser` (本仓库不写它们的版本, 经 `blitz_dom::` 用). 验证: 在
`vendor/blitz` 里 `cargo clippy --workspace --all-targets`、`cargo check -p blitz-dom --no-default-features`、
`cargo test -p blitz-dom -p blitz-paint`、`cargo clippy -p blitz-paint --all-targets --features scrollbars`; 再 `cargo test --release -p libacde --test render --test render_alone`
(加 `ACDE_PAINT_VERIFY=1` 再一遍).

**blitz-paint**

| 文件 | 改了什么 |
| --- | --- |
| `cache.rs` (新), `render.rs` `record` / `ensure` / `flatten`, `lib.rs` `paint_scene_cached` / `paint_scene_reference` | 增量录制: 按绘制边界 (根、stacking context、裁剪 / 滚动容器、图片、SVG、canvas、大列表的块级子元素) 缓存片段, `Dep::holds` 核对后复用, 帧按引用展开成 `Piece`; 表单控件和 iframe 每帧重录; LRU; 整页录制给 verify |
| `render.rs` `render_element_part` `border_box` | 边框盒在元素自己的坐标里 (否则挪过的片段不能复用) |
| `text.rs` `embolden` | 合成粗体: 字体没有要求的那么粗的字面 (fontique 的 synthesis `embolden`) 时照 Skia (Chrome) 加粗轮廓: 9 px 以下是字号的 1/24, 36 px 以上 1/32, 中间线性, 每边一半; 上游只有 `font-embolden` 那种给所有字都加的苹果式描粗 |
| `layers.rs`, `render.rs`, `render/background.rs`, `render/box_shadow.rs` | `push_layer` / `maybe_with_layer` 代替 `LayerManager` (上游超过 1024 层丢裁剪), 不建多余的裁剪路径 |
| `debug_overlay.rs` (删) | 去掉 devtools 叠加层和 euclid |
| `lib.rs` `paint_element` | 只画一个元素和子树, 不带祖先的变换 / 透明 / 裁剪 (拖动图标) |
| `lib.rs`, `render.rs` `flatten` / `render_element`, `cache.rs` `reuse` | `pinned` 元素 (面板) 不进帧, 单独展开返回 |
| `render.rs` `draw_canvas_background`, `render/background.rs` | 根 (或 body) 的整个背景铺满画布 |
| `render.rs` `draw_canvas_picture`, `cache.rs` `is_boundary` | `<canvas>` 画 2D 图, canvas 是绘制边界; `<video>` 画当前帧, `<iframe>` 画子文档的画面 (CSS 像素, 和内容盒一样大) |
| `render.rs`, `text.rs` | 行内元素按行画 padding / border / 圆角背景 |
| `render.rs` `draw_text_input_text` | 空输入框画 placeholder |
| `render/form_controls.rs` `draw_input` | 复选框和单选框: `appearance: none` 时不画控件 (元素自己的边框、背景、`::before` 照常); 选中时填文字颜色 (原版 stylo 没有 `accent-color`), 勾按和白色的对比度 (低于 3 用深色); 没选中的复选框边框是文字颜色 |
| `render/form_controls.rs` `draw_select` / `draw_picker`, `lib.rs` `paint_select_picker` | `<select>`: 下拉框的选中项文字和箭头, 列表框的行 (只画看得见的); 打开的选项列表 (render 画在帧的最上面) |
| `render/box_shadow.rs` | spread 加到圆角; 偏移和模糊乘缩放; 透明内阴影只跳过自己; 内阴影第一个在最上; 不模糊的内阴影一次填充 (padding box 加反向的洞, 重合的边抵消; 先填再 DestOut 挖洞时两条边落在同一像素里会剩一条淡线, xterm.js 的竖线光标) |
| `render/box_shadow.rs`, `render.rs` (滚动偏移、`draw_svg`), `render/background.rs` | 偏移在元素自己的坐标里加 |
| `render/border.rs` `draw_outline` | outline 沿中线、`outline-offset`、dashed / dotted、圆角、在内容之后、乘 opacity |
| `render/border.rs` `draw_border_unclipped` | 宽度为 0 的边不画 (圆角时它的形状全是 NaN, 增量绘制校验把这些永不相等的命令当成漏报) |
| `render.rs` `draw_svg` / `draw_simple_svg` / `draw_svg_tree` / `draw_svg_image` | 画 simple SVG 的命令; usvg 树相对元素画再放置; 没有 `viewBox` 的内联 `<svg>` 不拉伸到盒子: 用户单位就是 CSS px, 从内容框左上角画 (上游把 usvg 按内容包围盒定的尺寸拉满盒子, 偏大且偏移; 图片的 SVG 照旧拉伸, 浏览器给图片合成 viewBox); 背景和遮罩层 (`render/background.rs`) 也画 simple SVG 的命令 (图片加载时简单的 SVG 只留根元素的壳, 原先背景、`mask-image` 里的图标、下拉箭头一律不画) |
| `svg.rs` `mask_clips` / `filter` / `layered`, blitz-dom `serialize.rs` 写 `mask-type` (呈现属性也收) | 遮罩: 只有一条纯色无描边路径时按它裁剪, 不透明度是 alpha 遮罩的填充不透明度 / 亮度遮罩的颜色亮度乘它; 别的遮罩只裁到遮罩区域 (vello 没有遮罩层). 滤镜: 从 SourceGraphic 接起来的高斯模糊、drop shadow、颜色矩阵 (Figma 导出的透明 feFlood + feBlend 前缀放过) 变成合成器的滤镜层, 在组的用户坐标里; 别的原语整组不滤. 已知: 合成器里滤镜层外面的非矩形裁剪 (遮罩路径) 只按包围矩形裁 (同上面滤镜里的非矩形裁剪), Vite logo 的模糊光晕会溢出闪电形状, 在遮罩矩形内; canvas / 离屏里滤镜层不做 (vello 忽略) |
| `text.rs` `stroke_text` / `Ellipsis` / `draw_ellipsis_marker`, `render.rs` `ellipsis` | `text-overflow: ellipsis` 和 line-clamp 的 "…" (`Ellipsis.end` 是内容盒宽, 设备像素, 取 frame 的和取整前布局 (`unrounded_layout`) 的较大者: 布局取整到设备像素后, 按文字定宽的盒子可能比文字窄零点几像素, 不算溢出; Chrome 布局不取整, 只在绘制时对齐) |
| `render/gradient.rs` | 色标位置按规范; 超出渐变线的色标: 线性拉长, 径向 / 锥形夹回 |
| `render.rs` `fieldset_frame` / `element_cx`, `render/border.rs` `draw_border`, `cache.rs` `visit` | fieldset 的框从 legend 中线开始, 边框在 legend 后留空; legend 算进片段依赖 |
| `kurbo_css/css_box.rs` `corner_shapes` / `with_corner_shapes` / `insert_corner`, `render.rs` `create_css_box` / 效果图层, `render/border.rs`, `render/box_shadow.rs`, `layers.rs` `maybe_with_shaped_layer` | CSS Borders 4 的 `corner-*-shape` (`superellipse(k)`、`squircle`、`bevel`、`scoop`、`notch`、`square`): stylo 的 servo 构建本来就算这组属性 (开关是 blitz 打开的 `layout.unimplemented`), 这里按每个角的 `k` 画. 几何只在 `acde-scene` 的 `corner` 一处 (`arc_points`: 椭圆弧上同一角度的点按 `\|cos\|^(2/n)`、`\|sin\|^(2/n)` 换到超椭圆上, `n = 2^k`, 折线, 每个角 8 到 96 段; `k = ±∞` 取极限), blitz-paint 只在 `k ≠ 1` 的角改调它, `round` 照旧画椭圆弧. 背景、边框、溢出裁剪、`background-clip`、不模糊的阴影都走边框盒 / 内边距盒的路径, 自动跟上; 多色边框的分色点按同一角度换到超椭圆上; 内边缘 (padding box) 沿用同一个 `k`、半径照旧减边框宽 (规范对内边缘的定义更细, 这是近似); 描边快路 (`RoundedRect` / 椭圆) 只在四角都是 `round` 时走; outline 按外扩后的同形状; 带模糊的阴影仍是 vello 的模糊圆角矩形, 半径换成角上切掉同样面积的圆角半径 (`corner::equivalent_radius`, `squircle` 约为 0.58 倍), 四角取平均半径和左上角的形状. 带 `backdrop-filter` 的效果图层用 `push_shaped_layer` 带出 `Corners {radius, exponent}` (平均半径、左上角的 `n`), 见 `render.md` 的磨砂角形 |
| `render/glass.rs` (新) `layer_shape`, `layers.rs` `maybe_with_shaped_layer`, `Cargo.toml` 加 `log` | 带 `backdrop-filter` 的效果图层带出 `LayerShape {corners, glass, group}`: 系统玻璃来自作者自定义属性 `--acde-glass*` (计算样式的 `custom_properties`), 预设按系统档位 (`Level::preferred()`), 解析交 `acde_scene::glass`, 长度乘 scale; 写错的分项记 `log::warn`; `group` 是融合成员 (`glass_container` 找 `--acde-glass-merge` 的容器, 加 `--acde-glass-union` / `-id`, 见 `glass.md` 的玻璃组) |
| `render/element/content.rs` `draw_negative_z_children`, `render/element/tree.rs` | 层叠上下文根的负 z-index 后代紧接在根的背景和边框之后画, 在根自己画的一切 (替换内容、行内文字、列表标记) 之下 (CSS 2.1 附录 E 第 3 步); 上游只把它们排在子元素前面, 固定定位标题栏的 `z-index: -1` `::before` 盖住了标题栏自己的文字. 测试 `tests/render/paint/stacking.rs` |
| `render.rs` 开头 | `scrollbars` 下补 `Color` / `Stroke` 的 import |

**blitz-dom**

| 文件 | 改了什么 |
| --- | --- |
| `node/element.rs` `SpecialElementData::ColorInput`, blitz-paint `render/form_controls.rs` `draw_color_swatch`, `assets/default.css` | `<input type=color>`: 50 × 27 的按钮 (UA 样式, 照 Chrome), 内容框缩进 2px / 4px 画值的颜色, 1px `#777777` 的边; 不看 `appearance` (Chrome 在 `appearance: none` 时也画色块); 值由 render 净化后放进 `ColorInput` |
| `node/element.rs` `SpecialElementData::RangeInput`, blitz-paint `render/form_controls.rs` `draw_range` / `accent_color` | `<input type=range>` 画轨道和滑块 (`appearance: none` 时不画); 复选框、单选框和滑块都用 `accent_color` (文字颜色) |
| `mutator.rs` `set_attribute` | 不在文档里的 `<img>` 设 `src` 也取图 (HTML 的 update the image data; `new Image()` 预加载): 上游在文档外不做任何特殊处理, 图一直不来; render 的 `image_state` 也不再把文档外的图一律当作加载中, 取不到就报失败 |
| `layout/mod.rs` textarea / 文本类 `<input>` 的叶子布局, `document.rs` `with_text_input` | textarea 排完版把文字的高度 (加上下内边距) 算进 `scrollable_overflow_rect`, `scrollHeight` 是整段文字 (聊天输入框按它长高; 上游只有 rows 那么高) |
| `document.rs` `svg_with_document_refs`, `node/svg.rs` `missing_local_refs`, `node/serialize.rs` `write_svg_raw` | usvg 只在它解析的那份 SVG 里找 `<use href="#id">` / `url(#id)`; 页面常把 `<symbol>`、渐变放在另一个 `<svg>` (藏起来的雪碧图): 这份里没定义的 id 按文档找到 SVG 元素, 抄进 `<defs>`, 再找它引用的; 没算过样式的 (在 `display: none` 的 `<svg>` 里) 按原属性写 |
| `document.rs` `svg_box`, `node/serialize.rs` `write_svg_marked` / `SVG_BOX_ID`, `stylo.rs` SVG 呈现属性 | 内联 SVG 里的元素没有布局盒: `svg_box` 把所在的最外层 `<svg>` 再序列化一次, 目标元素包进 `<g id="__acrender_box">`, 交 usvg 解析 (文字排成路径), 取这个组在画布上的包围盒, 按画的时候的变换 (`SvgImageData::inline_viewport_transform`) 放进内容框, 换成内容框的比例; render 的 `rect` / `clientRects` 按 `<svg>` 的内容框换成页面坐标 (getBoundingClientRect). `font-size="20"` 这样不带单位的呈现属性按用户单位补 `px` (CSS 的 font-size 不收纯数字, 原先这一条被丢掉, 计算样式回到页面字号) |
| `node/svg.rs` `BaseDocument::svg_bbox`, `node/serialize.rs` `svg_element` (根的空边) | getBBox 里文字、图片、use 的框: 把所在的最外层 `<svg>` 序列化 (目标元素包进 `<g id="__acrender_box">`), 交 usvg 解析, 取元素在自己用户坐标里的对象包围盒 (元素有 `transform` 时 usvg 给它单独一个组, 取组里的框), 和 `<svg>` 的大小无关, 所以 svg.js 这类在宽或高为 0 的 `<svg>` 里量文字的库能量到. usvg 不收宽或高为 0 的根, 序列化时根上为 0 的 `width` / `height` 写成 1 (内联绘制按树的大小把它放进盒子, 结果不变); 不在 `<svg>` 里的元素 (还没挂进文档) 没有框 |
| `node/svg.rs` `SvgHits` / `BaseDocument::svg_hits`, `node/serialize.rs` `SvgMark::Hits` / `SVG_HIT_ID` | 内联 SVG 的命中测试: 命中只会落在 `<svg>` 上 (里面的元素没有布局盒). `svg_hits` 把这个 `<svg>` 再序列化一次, 每个画在原处的图形元素 (不在 defs、clipPath、渐变这类资源里的 g、path、rect、circle、text、use ...) 包进 `<g id="__acrender_hit_<节点号>">`, 交 usvg 解析, 从上往下测: 填充按填充规则, 描边在半个线宽以内, 图片按包围盒, 文字测排成的路径; 只画出来的部分算数 (和浏览器默认的 `pointer-events: visiblePainted` 一样), 剪裁路径不管. 解析结果 (`SvgHits`) 由 render 的 `Engine::svg_hits` 留着, `is_for` 按 `<svg>` 当前画用的 usvg 树判断还能不能用, 重画之后才重建. render 的 `hitTest` 命中 `<svg>` 时用它换成里面的元素 (按 `Geometry::unmap` 换回 `<svg>` 内容框的比例), `hitTestAll` 还把这个元素到 `<svg>` 之间的祖先加进去 |
| `layout/svg/mod.rs` `construct_inline_svg` / `layout_foreign_objects`, `node/svg.rs` `ForeignObject`, `node/serialize.rs` `write_svg_foreign_object` / `SVG_FOREIGN_ID`, `layout/damage.rs`, `resolve.rs` `resolve_transforms`, `node/node.rs` `is_stacking_context_root`, `layout/taffy_style.rs` `layout_flags` (acss_taffy `StyleFlags::SPAN_ABSOLUTE_CB` / `SPAN_FIXED_CB`, 现在也指节点本身), blitz-paint `cache.rs` `Dep`, `assets/default.css` | `<foreignObject>` 里的 HTML 照常排版和绘制 (上游整个丢掉, usvg 不认 foreignObject). 序列化时 foreignObject 换成一个隐藏的组 `<g id="__acrender_fo_<节点号>" visibility="hidden">`, 带它的 `transform`, 里面一条落在 (x, y) 的零长线段和一个同 x / y / width / height 的 rect (宽或高为 0 时 usvg 丢掉 rect, 线段留下位置); usvg 解析后 `ForeignObject::collect` 按组号取出每个 foreignObject 的大小和从它自己的框到 usvg 树的变换 (单位、百分比、外层 `<g>` 和 CSS 变换都由 usvg 算). 构造内联 `<svg>` 时这些 foreignObject 成为 `<svg>` 的布局子元素 (`construct_inline_svg`, 原 `construct.rs` 里的那一段搬过来), 清构造损伤时跳过 foreignObject 的子树, 里面的 HTML 照常构造; `<svg>` 排版后 (`layout_foreign_objects`) 每个 foreignObject 按自己的 width × height 当块容器排版, 位置在 `<svg>` 边框盒原点, 变换 (内容框偏移 × `inline_viewport_transform` × usvg 里的变换) 直接写进它的 `transform`, `resolve_transforms` 不再按 CSS 改它; 于是绘制、命中、`getBoundingClientRect` (render 的 `Geometry::matrix`) 都按这个变换走. foreignObject 是层叠上下文, 也是绝对定位和固定定位的包含块; UA 样式给它 `overflow: hidden` (同 Chrome / Firefox), 宽高没写时是 0, 什么也看不见, 但里面照样排版 (图表库常先量里面元素的大小再设宽高). 带 foreignObject 的 `<svg>` 有损伤时向上传 RELAYOUT (只传 REPAINT 的话 Taffy 不会下到它); 绘制缓存的 `Dep` 也比较元素的变换 (foreignObject 的变换不随样式变). 局限: foreignObject 画在整个 `<svg>` 的图形之上, 不按文档顺序和后面的图形交错; 外层 `<g>` 的 opacity、clip-path、mask、filter 不作用于它; 映射按 `inline_viewport_transform`, 和 `svg_box` 一样不管 `object-fit` / `object-position` |
| `stylo.rs` `match_non_ts_pseudo_class`, `assets/default.css` | `:popover-open` / `:modal` 看元素状态 (由 render `Dom::set_open_state` 设, 上游一律 false), `:open` 是 `details` / `dialog` 有 `open`; popover 的 UA 样式 (定位、边框) 搬出 Gecko 的 pref, 没有 top layer, `:popover-open` 和 `dialog:modal` 给最大 z-index 代替 |
| `has.rs` (新), `document.rs` 打开 `layout.css.has-selector.enabled` / `snapshot_node_and`, `mutator.rs` `set_attribute` / `clear_attribute` / `remove_node` / `remove_and_drop_all_children` / `add_children_to_parent`, `stylo.rs` `each_custom_state` | `:has()` (上游在 servo 里关着, 选择器不解析). 快照失效只看元素自己和右边的选择器, `:has()` 的锚在左边 (祖先、前面的兄弟), 所以状态变化、属性变化 (class / id / 其他属性名, 新旧值都算)、插入和移除前各调一次 Stylo 的 `RelativeSelectorInvalidator` (照 Gecko glue 的 `MaybeInvalidateRelativeSelector*`): 改之前调, 不带快照, 找到的锚记 restyle 并把祖先标脏; 样式里没有 `:has()` 时属性那条直接返回. `each_custom_state` 原是 `todo!()` (失效时会走到), 没有自定义状态, 什么也不做 |
| `animation_events.rs` (新), `stylo.rs` `resolve_stylist_pass`, `document.rs` `take_animation_events` / `has_css_animations` | 推进 CSS 动画和过渡时记事件 (animationstart / iteration / end / cancel, transitionrun / start / end / cancel; elapsedTime 照 Servo 的 `script/animations.rs`, 取到微秒): 上游 Servo 在 script 里发, Blitz 没有. 事件一直记 (现在由 acss 记, 队列上限 4096, 按预定时间排), 谁要、要不要由嵌入方取的时候定 (render 见 `runtime/layout.md` 的 CSS 动画事件); 离开文档的元素上没结束的动画和没结束的过渡记 cancel, 已结束的动画被样式去掉不记 |
| `stylo.rs` `match_element_lang` / `lang_attr` / `own_lang` | `:lang()` (上游一律 false): 元素的语言是自己或最近的祖先的 `xml:lang`, 或 HTML / SVG 元素上不带命名空间的 `lang`, 按 RFC 4647 扩展过滤比 (Selectors 4); 都没有时语言未知, 不匹配. `DocumentConfig::default_lang` (本仓库缺省 zh-Hans) 是给字体回退和 `-x-lang` 用的界面语言, 不算页面声明的语言; `<meta http-equiv="content-language">` 和 HTTP 头还没接; `lang_attr` 给 Stylo 的快照失效用 |
| `stylo.rs` `synthesize_presentational_hints_for_legacy_attributes` 的 `align`, `assets/default.css` | `align` 只在 HTML 说的元素上映射成 `text-align` (`div`、`p`、`h1`–`h6`、表格的行组、行、单元格); `<table align=left/right>` 是浮动, `<table align=center>` 由 UA 表的 `table[align="center" i] { margin-inline: auto }` 居中 (上游对所有元素都映射成 `text-align`) |
| `node/node.rs` `NodeFlags::IN_XML_DOCUMENT`, `stylo.rs` `is_html_element_in_html_document` | 上游写死 `true` (类型选择器和属性名全按小写比); 改成 HTML 命名空间且所属文档不是 XML 文档 (这个标记由 src/render 在 adopt 时设). SVG 的 `linearGradient` 这类名字在 HTML 文档里也按原样比 |
| `layout/damage.rs` `propagate_damage_flags` | 内联 `<svg>` 后代的损伤只重建这个 `<svg>`, 往上只传 REPAINT |
| `mutator.rs` `set_attribute` / `clear_attribute` / `restyle_for_attribute`, `document.rs` `snapshot_attribute` | 只影响选择器的属性只重算元素自己 (快照让后代失效; 有 `:has()` / nth-of 时重算父子树); 值没变直接返回 (`value`、`style` 和 `<img>` 的 `src` / `srcset` 除外: 同值也照常处理, `<img>` 会重新加载) |
| `mutator.rs` `set_attribute` / `load_image` / `process_added_subtree`, `node/element.rs` `ElementData.image_tried` / `image_loads`, `document.rs` 取图失败和 `apply_loaded_image`, blitz-traits `net.rs` `NetProvider::reused` | `<img>` 不在文档里时设 `src` 也加载 (上游只在文档里加载); 插入文档时当前 `src` 已经开始取过 (成功、失败或还在取) 就不再取 (克隆体没取过, 插入时取); 取自图片缓存或并入进行中的请求时调 `reused` 让提供者照样上报; 每次取图结束 (取到、失败、取自缓存) `image_loads` 加一, render `take_loaded` 按它每次结束报一次 (页面各触发一次 load / error, 和浏览器一样), 不再只在状态变了时报 |
| `node/simple_svg.rs`, `svg.rs`, `element.rs`, `layout/svg/mod.rs` | 基本图形 + 纯色的 SVG 直接转 kurbo 路径, 不经 usvg (`<text>` 和嵌套 `<svg>` 走 usvg; `svg_text_only`; `ACRENDER_SVG_PATH=1` 打印) |
| `node/serialize.rs` `svg_source`, `assets/default.css` | 序列化内联 SVG 时写进算好的样式和字体, CSS 几何算成属性; 后代的 CSS `transform` / `translate` / `rotate` / `scale` (类、动画) 按视口算成矩阵写进 `transform` 属性, 盖过原属性 (根 `<svg>` 的随它的盒子画). SVG 元素 (除最外层 `<svg>`) 的 `transform-origin` 默认 `0 0`, 同 Firefox; 内联 `<svg>` 默认 `overflow: hidden` (同 Chrome / Firefox 的 UA 样式), 画出盒子的内容被裁掉; `color` / `fill` / `stroke` (和替换 currentColor 的值) 写成 sRGB 的 `rgb()` / `rgba()`, 超出色域的截到边上: usvg 不认 `oklch()`、`lab()`、`color-mix()` 等 (Tailwind 4 的调色板全是 oklch, 图标原先看不见或成了黑色) |
| `node/svg.rs` `external_uses` / `inline_external_uses`, `document.rs` `svg_with_sprites`, `net.rs` `SvgSpriteHandler` | 内联 SVG 里指向别的文件的 `<use href="icons.svg#id">` (usvg 只认同一文档里的): 文件经 net provider 取一次 (按去掉片段的 URL 记, 取不到不重试), 到了把等它的 `<svg>` 重建; 序列化后把目标元素原样抄进根下的 `<defs>`, 改成 `acde-sprite-<n>-<id>`, `<use>` 指向它. 只抄目标元素本身, 它再引用文件里别的 id 不跟 |
| `node/svg.rs` `SvgFit` / `SvgImageData::for_inline` / `fitted`, `layout/svg/mod.rs` `fit_inline_svg`, `layout/mod.rs` (固有尺寸的兜底) | 没有 `viewBox`、`width` / `height` 没写或是百分比的内联 `<svg>`: 它的视口就是 CSS 内容框 (用户单位是 CSS px), 里面的百分比和没写宽高的 `<use>` 引用的 `<symbol>` (默认 100% × 100%) 都按内容框算. usvg (0.50) 不知道盒子, 按 100 × 100 算 (`Options::default_size` 在这条路上不起作用), 22px 的雪碧图图标画成 100px, 只露出左上角 (libacde-next #55, react 模板首页). 现在构造时按上次排版的内容框、排版后 (`fit_inline_svg`, 在放 foreignObject 之前) 内容框一变就把根上的 `width` / `height` 换成内容框重新解析 (源码留在 `SvgFit` 里, 不再序列化、不再取文件); 根声明的尺寸 (`intrinsic_dimensions`) 和没有固有尺寸时的兜底大小 (`natural`) 都取第一次解析的, 盒子不会反过来变成 `<svg>` 的固有尺寸 |
| `stylo.rs` `synthesize_presentational_hints_for_legacy_attributes`, `SVG_PRESENTATION` | SVG 的呈现属性 (fill / stroke / opacity / font-* 这 18 个, 和序列化写回的一样) 按 CSS 解析成 PresHints: `stroke="var(--x)"` 能解析, `getComputedStyle` 也读得到; 含 `url(` 的值不映射 (照旧原样交给 usvg) |
| `svg.rs` `group` / `pattern` / `pattern_tile`, `tiles.rs` | usvg 树按相对变换画 (同 resvg): usvg 事后加的组 (pattern 的单位和 viewBox、COLR 字形) 不更新后代的 `abs_transform`, pattern / mask / clipPath 的内容相对自己的根. `<pattern>` 填充和描边 (原先画成半透明红块): 图块内容每棵树录一次 (按 pattern 地址), 裁到图块, 在和图形相交的每个图块位置回放, 外面一层按填充 (描边用 `kurbo::stroke` 的轮廓) 裁剪, 透明度是填充 / 描边的; 图块下标整数计数, 超过 1e9 不画; 回放的工作量 (路径元素、字形、命令数) 整棵树共用一个 2^18 的预算, 嵌套 pattern 也从里面付, 不够就不画 (打 warn); pattern 里的 pattern 最多 8 层 |
| `render/background.rs` `draw_svg_image_layer`, `tiles.rs` | SVG 的背景层和遮罩层照 `background-repeat` 平铺 (原先只画一格): 没有位图给图片画刷重复, 按渐变层的方式显式铺 (`gradient_axis_tiling`, 尺寸和位置用 `compute_layer_position_and_size`, 含 round / space), 图片录一次、裁到自己的格子 (图片不画出具体对象尺寸之外), 每格回放; 每层一个 2^18 的工作量预算, 超了整层不画 (打 warn) |
| `node/svg_image_css.rs`, `net.rs` `ImageHandler::new` (带图片的 URL 和文档是否偏好暗色) | 当图片用的 SVG (`<img>`、背景、遮罩) 在 usvg 解析前按它的文档改写 simplecss / svgtypes 不认的两样: URL 片段 (`sprite.svg#c`) 指的元素 (id 等于解码后片段的第一个元素) 加 `acde-target` 属性, 样式表选择器里的 `:target` 改成 `[acde-target]` (特异性相同); `light-dark(a, b)` 按用到的配色方案换成 a 或 b: 属性 (`style`、呈现属性) 按所在元素, 样式表按全部元素共同的 (不同时取根的). 元素的配色方案来自继承的 `color-scheme` (样式表按 usvg 的方式匹配, 再 `style` 属性) 和文档的 `prefers-color-scheme` (同 Chrome 对 `color-scheme: normal` 的嵌入元素; 嵌入元素自己的 `color-scheme` 不参与). 只改源码里写的正是解析结果的地方 (在文档元素里, 解码后相等; DTD 实体来的不改), 改不成就用原样的 SVG; 块和 `light-dark()` 嵌套超过 32 层的原样留下. `@media` 规则 (simplecss 一律跳过并警告) 只问媒体类型 (`all`、`screen`、`print`, 图片算 screen) 和 `prefers-color-scheme` 的, 按文档的 `prefers-color-scheme` 先判: 满足就换成里面的规则, 不满足就删掉; 问别的 (尺寸、hover 等) 的原样留给 simplecss (create-vite 模板的图标带的就是这种规则, 11-27). 图片缓存按带片段的 URL, 解析缓存按改写后的源码. 没做: 片段指向 `<view>`、`svgView(...)`; `prefers-color-scheme` 之后变了, 已加载的图片不重新解析 |
| `assets/default.css` (Gecko 的 html.css) | 只有 Gecko 认的写法换成 HTML 规范渲染一节的: `pre` / `listing` / `code` / `kbd` / `samp` / `tt` 用 `monospace` (原 `-moz-fixed`, acss 当成字体名), `bdo, bdo[dir]`、`[dir=auto i]` 的 `plaintext` (原 `:-moz-has-dir-attr` 等), `dialog` 的 `fit-content`、`marquee` 的 `stretch`, 表格里的 `form` 不显示 (去掉 `:-moz-is-html`); 永远不会生效的 Gecko 内部规则和声明删掉 (`:-moz-native-anonymous`、`::-moz-html-canvas-content`、`-moz-alt-content`、`-moz-top-layer`、`-moz-min-font-size-ratio`、`-moz-user-input`、`@media (-moz-bool-pref)` 那块, 它的规则上面已有, `::backdrop` 搬上去). `:-moz-table-border-nonzero` 留着: acss 只在 UA 表里认它 (HTML 对 `border` 属性「不是 0」的要求). blitz-dom 的测试守着: UA 表在 acss 里没有被丢的规则 |
| `hints.rs` `html_hints`, `acss_sync.rs` `acss_cell_table` / `acss_table_cells_changed`, `acss_sync/feed.rs` | 表格的 `border` (四边宽度, 出错算 1px; 样式由 UA 表给, `frame` / `rules` 在那里盖过它)、`cellspacing` (`border-spacing`)、`cellpadding` (按 HTML 的表格模型属于这个表的 `td` / `th` 的内边距, 不管嵌套表格的) 当呈现提示 (上游都没有). 单元格的提示依赖它的表: 表的 `cellpadding` 变了, 行组、行、单元格插入或移走时, 相关单元格重新交给 acss |
| `fonts.rs` `prefer_browser_generics` | macOS 上 `monospace` 先用 Menlo (同 Chrome / Safari), fontique 默认的 Courier 等排在后面当回退 |
| `acss_to_parley.rs` `font_variations` / `style` / `canvas_families`, `document.rs` `layout_canvas_text` | `font-optical-sizing: auto` (初始值) 把 `opsz` 轴设成用到的字号 px (`font-variation-settings` 自己写了 `opsz` 时不加), 同 Chrome: macOS 系统字体在正文字号以前用的是大字号的字形, 窄约 15%; 字体列表里没有通用族时末尾补 `serif` (用户代理的默认字体, 同 Chrome / Firefox), 一个都没有的字体不再落到系统给拉丁文的回退 (Helvetica); canvas 文字 (`ctx.font`) 的字体列表和 `opsz` 照元素文字的办法算 (系统字体的别名、末尾补 `serif`) |
| `font_loading.rs` (新) `register_font_face` / `unregister_font_face` / `font_face_bytes_valid` | CSS Font Loading 的 `FontFace`: 页面加进 `document.fonts` 的面 (字节或取到的 `url()`, WOFF / WOFF2 先解开) 照 `@font-face` 的方式注册进文档的字体集合 (族名、weight、style、stretch 用面的描述符), 文字重排; 拿出集合时按注册时每个字体的属性注销 (上游没有这个 API, 页面这边只标成已加载, PDF.js 的字全成了方框); SVG `<text>` 的字体库 (`svg_fonts`) 也装这些面, 按 `font_generation` (每次注册、注销都加一) 重建 |
| `util.rs` `parse_svg_image` / `parse_svg_with` | 按源文本缓存 usvg 解析 (512 条); 没有 `<text>` 用空字体库 |
| `net.rs` `ImageHandler::parse` / `best_icon_entry`, `Cargo.toml` image 的 `ico` 特性 | ICO / CUR 图片 (上游没开 `ico`, favicon 报错): 照浏览器取面积最大的一项, 同样大时取色深最大的 (image crate 自己先比色深), 抄成只有这一项的 ICO 再交给 image 解 (PNG 和 BMP 项都认); CUR 的项里第 4–7 字节是热点, 只按面积比, 抄出来写成 1 个平面、色深 0 (image 遇到超过 256 的值会报错); `ico` 带上 `bmp`, 单独的 BMP 图片也能解了 |
| `util.rs` `FONT_DB`, `document.rs` `svg_fonts` | fontdb 的通用字族用 fontique 选的; SVG `<text>` 能用 @font-face |
| `webkit_compat.rs` (新), `document.rs`, `net.rs`, `node/element.rs`, `cssom.rs` | 解析前改写 `-webkit-line-clamp` / `-webkit-box` / `-webkit-inline-box` |
| `layout/inline/*.rs`, `node/text.rs` | ellipsis 另排一个 "…"; line-clamp 截到第 N 行 |
| `node/inline_edge.rs` (新), `layout/inline/build.rs` / `layout.rs` | 有边距的行内元素两端各放一个零高行内盒 |
| `layout/construct.rs` `flush_inline_pseudos_recursive` | 按子元素自己的 display 决定是否往下走 |
| `resolve.rs` `needs_layout` / `resolve_layout_children`, `layout/damage.rs` | 没有布局损伤不跑 taffy; 只走有构造损伤的子树; hover 有变化才刷新 |
| `layout/inline/layout.rs` | min / max-content 宽度缓存; shrink-to-fit 断行宽度放宽 0.01 |
| `layout/inline/layout.rs` `compute_inline_layout`, `node/text.rs` `TextLayout::performed` / `PerformedLines`, `layout/inline/build.rs` | 测量 (`RunMode::ComputeSize`) 不留下自己断的行: taffy 的缓存命中时不重跑 `PerformLayout`, 上游下一次画的是最后一次测量的行 (按 min-content 测过的行内根在一行高的盒子里画成两行); 断行的测量在上次排版的行上做完再换回, 行内盒和浮动只在 `PerformLayout` 里放. 测试 `layout::inline::tests::a_relayout_*`、`tests/render/text/relayout.rs` |
| `layout/inline/layout.rs` 首末基线, `layout/inline/boxes.rs` (新, 从 `layout.rs` 拆出行内盒的定尺寸) | 首末基线只取有内容的行 (CSS2 §9.4.2 空行框视为不存在): parley 0.12 在行首放不下的行内盒后立即断行, 它是最后的内容时后面多出一条空行, 上游拿那条空行的基线, 只装一个更宽行内块的行内块被顶到文字上方 |
| `stylo.rs` `resolve_stylist` | 被取消的动画 / 过渡, 元素再遍历一次 |
| `stylo.rs`, `layout/construct.rs`, `node/text.rs` | placeholder 排版, `::placeholder` 按需计算 |
| `config.rs` `default_lang`, `tree.rs`, `document.rs`, `iframe.rs`, `stylo.rs` | 根没有 lang 时用默认语言 (-x-lang 继承, 传给 parley) |
| `fonts.rs` (新) `system_font_ctx` / `seed_fallbacks`, `document.rs` 建文档, `layout/inline/build.rs` | 文档的字体上下文是进程里建一次的那份的克隆 (上游每个文档 `Collection::new` 一次, 系统字体扫一遍, macOS 上 ~25 ms、几 MB; 克隆共用扫描结果和 `SourceCache`, `@font-face` 注册在各自的克隆里); 各书写系统的默认回退 (不带 locale) 先求好: 拉丁文在模板里, 别的在一段文字排版之前按其中的书写系统补 (`TextScripts`, 系统没有字体的也记成空). 原因: 文档语言是 zh-Hans 时 (script, locale) 对拉丁文不在 fontique 跟踪的组合里, fontique 按默认键查却从不把系统的回答存进默认键, 每个文字节点都问一次系统 (CoreText `CTFontCreateForString`、fontconfig `FcFontMatch`). 补上这两处, 1 万个节点的排版 74 → 50 ms (Mac) |
| `fonts.rs` `cascade` / `seed_language` / `TextScripts` / `seed_text_fallbacks` (render 的标题栏、菜单、HUD 用), `layout/inline/build.rs` `add_text_scripts`, `layout/list.rs` 外侧标记, `layout/select.rs`, `layout/construct.rs` 和 `node/text.rs` 的文本框, `document.rs` `note_language`, `mutator.rs` (`lang` 属性), `Cargo.toml` (macOS 上的 objc2-core-foundation / objc2-core-text, 版本同 fontique) | macOS: 页面字体栈和书写系统的字体都没有的字 (拉丁文里的 ⌘ ⌥ ✓ ☀ 这类 Common 符号) 按系统的级联列表回退, 同 Chrome / Safari, 不再画成方块 (#60). 回退键的字体 = 系统给该书写系统的字体, 后面接 `CTFontCopyDefaultCascadeListForLanguages` (Helvetica, 键的语言) 里的字体族, 去重; parley 取第一个覆盖得了的字体, 原来覆盖得了的字不换字体. 给键的时机都在排版之前 (parley 的 builder 排完版才放开字体上下文): 一段文字不全是 ASCII 时补其中书写系统的默认键, 有非 ASCII 的 Common 字符 (符号) 时外加拉丁和 Common (私用区字符再加 Unknown); 文档默认语言、`lang` 属性、canvas 的语言补该语言自己的键 (日文、韩文汉字等, 不是默认键的那些). 不一开始补全部书写系统: 系统没有字体的书写系统第一次问要 ~4.5 ms, 全部 ~130 ms; 级联列表每个进程读一次 ~4 ms. 列表里的字体族按模板的 collection 取 id, 页面 `@font-face` 同名不顶替; `lang` 来自页面, 列表按 fontique 规范化的 locale 存 (`ja`、`zh-TW` …), 语言自己的键只记最近 16 个短标签, 不随页面里不同的值增长. 代价 (Mac, 首次排版): 1 万个中文块 59.7 → 61.5 ms, 拉丁不变, 2000 个没有字体的私用区字符 0.5 → 2.4 ms. 别的平台没有级联列表 (Linux 上 fontconfig 已经会找), 只是补默认键从排版后挪到排版前. 改在这里而不在 vendor 的 fontique: 尽量少改 vendor |
| `document.rs` `flush_pending_device_changes` | 设备变了只在 acss `set_device` 说生效的规则可能变了 (视口以外的项变了, 或有媒体查询翻转) 时才把各表的 `@font-face` 重读一遍; 上游每次都读, 拖窗口边改大小时每帧都重新解析每个字体的 `src` (内嵌 `data:` 字体的页面一帧几毫秒). 要 acss 0.0.17 |
| `node/node.rs` `hit_inner` | transform 不可逆的元素命中不到 |
| `document.rs` `hover_is_text`, `refresh_hover` | 不给 shell 发光标 (上游 `get_cursor` / `set_cursor` 去掉了); 公开 hover 是不是命中在文字上, render (`src/render/cursor.rs`) 据此定 `cursor: auto` |
| `config.rs` `skip_iframe_content`, `mutator.rs` `load_iframe` | `<iframe>` 不由 blitz 加载 (子文档在自己的线程上, 见 `docs/agents/web/web-apps.md`「iframe」) |
| `document.rs` `set_canvas_picture` / `layout_canvas_text` | 存 `<canvas>` 的 2D 图; canvas 的文字排版 |
| `node/element.rs` `paint_epoch` / `repaint`, `node/text.rs` `generation`, `layout/list.rs` | 绘制缓存用的代数 |
| `document.rs` `cache_image` | 图片缓存 256 张 / 64 MB 淘汰最旧 |
| `document.rs` @font-face, `net.rs` `FontSources` | 同一字体只注册一次 |
| `document.rs` `geometry_generation`, `memory` / `MemoryStats` | 公开几何代数和内存统计 |
| `document.rs` `create_node` / `forget_layout_child` | 不记 `changed_nodes`; 删节点时从布局父节点的子节点列表去掉 |
| `mutator.rs` `flush`, `document.rs` `add_stylesheet_for_node` / `tree_order` | 跳过已删的节点; 样式表按文档顺序插进 stylist; 只有在文档里的 `<style>` 才加 |
| blitz-traits `net.rs` `NetHandler::destination` / `cors` / `failed` / `opaque`, blitz-dom `net.rs` `SheetLoad` / `SheetLoadState`, `document.rs` `fetch_link` / `unload_linked_stylesheet` / `stylesheet_load` / `take_settled_stylesheets` / `stylesheet_source` / `media_list_of` / `update_stylesheet_media`, `mutator.rs` | 请求带 destination 和 `crossorigin` 的 CORS 设置; 取不到 (`failed`) 和空响应分开, 上游都当空表; 响应不透明 (`opaque`) 时记在 link 的表上, 连同取它的地址. `<link>` 的取表挪到 `BaseDocument`: 每个 link 记当前这一次取和它 `@import` 的表还差几个没答, 都答了报一次成败; 不是当前这次的答复丢掉 (上游后到的旧答复会盖掉新表); 取失败时去掉旧表; link 离开文档、没了 `href` 或 `rel` 里没了 `stylesheet` 时表和这次取一起去掉 (上游只在删 `href` 时去, 没有表就 panic); `rel` / `crossorigin` 变了也重取. `<link>` / `<style>` 的 `media` 属性是表的 media list (上游一律空 list), 改了即时生效 |
| `preload.rs` (新), blitz-traits `net.rs` `NetHandler::preload`, blitz-dom `net.rs` `PreloadHandler`, `document.rs` `fetch_link`, `mutator.rs` (`as` / `type` / link 的 `media`) | `<link rel=preload>` (上游不取): 不链样式表的 link 若是 preload, 按 `as` 定 destination (`fetch` 是空的, 只认 style / script / font / image / track), `type` 不支持、`media` 不匹配或 `href` 空时不取; 取的记录和样式表 link 是同一个 (`SheetLoad`, `sheet_loads`, `settled_sheets`), 答复只结算这次取、不用也不留, 不挡首帧. `as` / `type` / `media` 变了重新判定, 样式表 link 不受影响 |
| `document.rs` `repair_after_panic` | panic 后去掉对已删节点的引用, 全部标脏 |
| `layout/damage.rs` `repaint_inline_root` / `clear_damage_and_dirty_flags` | 行内元素的损伤让 inline root 重画; `display: none` 子树的构造损伤留着 |
| `document.rs` `physical_unrounded_geometry` | 只减包含块的滚动偏移 |
| `layout/fieldset.rs` (新), `layout/mod.rs`, `layout/construct.rs`, `node/node.rs`, `layout/taffy_style.rs`, stylo_taffy `wrapper.rs` | fieldset 是 flow-root; rendered legend 是块级的直接布局子节点, 居中压在上边框上, 上边框占 max(边框宽, legend 高); 不建匿名 content box. 不做竖排、`align`、百分比定高 |
| `layout/list.rs` | outside 的列表标记按 `white-space: pre` 排 |
| `layout/table.rs` `fixed_up_children` / `with_fixed_up_children`, `layout/construct.rs` `create_anonymous_box_node`, `node/node.rs` `IS_ANONYMOUS_TABLE_ROW` / `IS_ANONYMOUS_TABLE_CELL`, `acss_sync/styles.rs` | 表格修正 (CSS Tables 3 §3.3 / CSS 2.1 §17.2.1, libacde#42): 表、行组、行里不是它该有的子盒子 (块、行内、文字、`::before` / `::after`; 表和行组里的单元格) 连续一段包进一个匿名行 (表、行组里) 或匿名单元格 (行里), 段里的空白留着 (规范和 WPT anonymous-table-ws-001 这么要求; Chrome 连段里的也丢, 两个行内元素之间的空格在 Chrome 里没有); 段外只有空白的文字不生成盒子 (不看 `white-space`, 同 Chrome); `display: contents` 换成它的子节点, 绝对定位的不包. 匿名盒的 `parent` 是被包的子节点所在的那个盒子, 样式从它继承; 表直接下面的归表的 `anonymous_blocks`, 行组、行里的归行组、行自己 (表重建时释放旧的), 拥有者改样式时连同嵌套的匿名盒一起刷新. 上游丢掉这些子节点 (高 0, 不画; Radix ScrollArea 的 `display: table` 内容整个看不见). 还没有: 表格标题 (`caption`) 不排版; 行、行组的 `visibility: collapse`; 单元格的盒子不拉到行高 |
| `assets/default.css` | `::placeholder` 54% currentcolor; 表单控件默认黑字; `select` 是 inline-block, 列表框 (`[multiple]` / `[size]`, `size` 是 0 / 1 的除外) 纵向能滚 |
| `document.rs` `element_from_point` | 命中测试前加上视口的滚动偏移 (`hit` 从根元素的盒子算起, 是页面坐标): 上游整页滚动之后 `elementFromPoint` 回的是滚动前那个位置上的元素 |
| `resolved_style.rs` `css_supports_condition` / `css_supports_declaration` | `CSS.supports(条件)` 和 `CSS.supports(属性, 值)` 交给 stylo 的 `@supports` 求值; 两个参数的那种属性名要原样是标识符 (先过 `Declaration::parse`: stylo 的 `Declaration::eval` 对不是「标识符 + 冒号」开头的文字会 panic), 值里不许 `!important` |
| `resolved_style.rs` `register_custom_property`, `css_property_is_supported` | `CSS.registerProperty(定义)`: JS 照 WebIDL 字典按成员名的字母序读 `inherits`、`initialValue`、`name`、`syntax` (缺 `inherits` / `name` 抛 `TypeError`, `syntax` 默认 `*`), libacde 的原生调用 `cssRegisterProperty` 交给 acss 的 `register_property`, 回 0 (成功) / 1 (名字、语法或初始值不对, `SyntaxError`) / 2 (已注册, `InvalidModificationError`) / 3 (这个文档注册数到了 acss 的上限, `QuotaExceededError`); 注册后 acss 重算用到它的元素, JS 那边记一次改动让计算值的缓存失效. `CSSStyleDeclaration` 上有哪些属性名 (`'webkitBoxOrient' in el.style`) 问 `css_property_is_supported` (`cssPropertySupported`) |
| `node/select.rs` (新), `layout/select.rs` (新), `layout/construct.rs`, `layout/mod.rs`, `node/element.rs` `SpecialElementData::Select` | `<select>` 是叶子: 构造时按 list of options 给每个 option 和 optgroup 标签排一行 (select 的字体, 组标签加粗), 选中看 option 的 `CHECKED` 状态 (嵌入方设); 下拉框宽是最宽的标签加箭头, 高一行; 列表框高 `size` 行, `scrollable_overflow_rect` 含全部行; `SelectPicker` 是打开的列表的几何 |
| `scrolling.rs` `clamp_scroll_offsets`, `resolve.rs`, `document.rs` `scrolled_nodes` | 布局后把超出新滚动范围的偏移拉回来 (节点和视口; CSSOM View), 只看偏移不是 0 的节点; 上游内容变短后一直停在末尾之外, 顶上空着又滚不回去 |
| `layout/damage.rs` `propagate_damage_flags`, `document.rs` `rebuild_select` | select 下面有损伤 (option 的文字、属性、状态) 时重建它; 样式看不出的变化 (selectedness) 由嵌入方 `rebuild_select` |
| `assets/default.css`, `node/node.rs` `has_native_appearance`, `layout/construct.rs`, `layout/mod.rs`, `layout/damage.rs` | 复选框和单选框默认 `appearance: auto`, 不带 input 的边框、内边距和背景 (控件的边框盒仍是 20px / 18px); `appearance: none` 时是普通的盒子: 不当叶子、`::before` / `::after` 照常构造和排版, `appearance` 变了重建盒子 |
| `layout/paint_tree.rs` `build_paint_tree`, `node/node.rs` `paints_as_layer` / `used_z_index` | 定位盒 (`z-index: auto` 也算) 和层叠上下文是最近层叠上下文的层, 不画在父节点里 (CSS 2.1 附录 E): 负 z 在根的背景之后, auto / 0 按树序, 再是正 z. 上游只提 z-index 不为 0 的层叠上下文, 定位盒画在父节点里, 被父节点之后的块盖住 (libacde#21). 盒都在布局父节点处访问, 先压条目再访问子树, 列表就是树序; z-index 只对定位盒和 flex / grid 项生效. 测试 `tests/render/paint/stacking.rs` |
| `node/node.rs` `style_forms_stacking_context`, `layout/damage.rs` `style_damage` | 成层叠上下文的样式: opacity、transform / perspective / 3D、filter / backdrop-filter、clip-path、mask、isolation、mix-blend-mode、layout / paint 包含、`will-change` 点名这些; 尺寸类 `container-type` 不算 (同 Chrome). 这个判断翻转时损伤至少是 REBUILD_STACKING_CONTEXT (acss 把 `mask-image` 只算重画) |
| `layout/paint_tree.rs` `hoisted_child_position` / `HoistedPaintChild::clips` / `LayerClip`, blitz-paint `render/element/content.rs` `draw_layers` / `push_layer_clip` / `layer_culled` | 层的位置和裁剪按包含块链: 偏移相对根算 (链到不了根时按文档坐标, libacde#14); 链上根和层之间 overflow 不是 visible 的盒按内边距盒 (圆角) 裁剪它, 连续同一组裁剪的层共用裁剪层, 这些盒记成片段依赖. 层先按裁剪和剔除矩形剔除, 剔除的不成为片段引用 (滚出滚动容器的行不必每帧重录) |
| `HoistedPaintChild::escapes_overflow_of`, blitz-paint `render.rs` `OwnPaint`, `content.rs` `draw_own_scrollbars` | 根从外面的包含块收下的层 (滚动的 fixed 菜单里的 fixed 子菜单, 包含块是视口) 按列表位置画, 画时退出根的溢出裁剪, 仍在根的透明度 / filter / clip-path 里. 根自己的覆盖滚动条画在它包含的最后一个层之后, 收下的层可以盖住它 (同 Chrome) |
| `HoistedPaintChild::scrollbars`, `Node::hoisted_scrollbars`, blitz-paint `cache.rs` `Dep` | 不是层叠上下文的滚动容器包含层时, 它的覆盖滚动条由层叠上下文里紧跟这些层的滚动条条目画 (条目的 z-index 取这些层里最高的, 至少 0), 命中测试在同一处记下滑块, 片段依赖记这个标志 |
| `node/node.rs` `hit_inner` / `hit_layer`, `document.rs` `forget_layout_child` / `remove_node_from_tree`, `mutator.rs` `remove_node` | 命中测试走同一份列表, 顺序与绘制相反: z >= 0 的层、流内子节点 (浮动在块之上)、行内文字、负 z 层、自己; 层先过 `clips_contain`, 点在根的裁剪外时只试收下的层. 命中测试可跑在改动和下一次 resolve 之间: 删除或摘下节点时几何代数加一, 读列表里的节点号一律经 `get`; 删掉的层从层叠上下文的列表去掉 |
| `render/background.rs` `draw_box_text_mask` | `background-clip: text` 的文字遮罩按布局子节点收文字 (定位的后代不在绘制子节点里) |
| 删掉的 | `events/`、`form.rs`、`debug.rs`、devtools、parallel-construct、`<canvas src=数字>`、CSS 光标、custom-widget |
| `acss_sync.rs` (新), `acss_sync/shadow.rs` (新), `acss_sync_off.rs` (新), `document.rs`, `mutator.rs`, `resolve.rs`, `layout/construct.rs`; 特性 `acss` (缺省关, 本仓库的同名特性打开它) | 接 acss (我们自己的 CSS 引擎, 仓库 `Akira-TL/acss`, blitz 以钉提交号的 git 依赖取; 计划见那个仓库的 `docs/agents/roadmap.md`). 样式仍然由 stylo 算; 开了特性后 acss 的元素表跟着 DOM 的每次改动走. `ACSS_AUDIT=1`: 每次重算后拿元素表和 DOM 对账, 不一致记日志. `ACSS_SHADOW=1`: 每次重算后 acss 也算一遍, 逐元素 (含 `::before` / `::after` / `::selection`) 逐属性和 stylo 的计算值比, 不同的按原因归类记日志 (`blitz_dom::acss_sync` 的 info), 文档销毁时记总数. 特性关着时这些钩子是空函数 (`acss_sync_off.rs`), 不编进 acss. 编: 在 acdev 里 `cargo build --release -p acdev --features libacde/acss` (acdev 的锁文件不用改, 带 `--locked` 也能编) |
| `adopted.rs` (新), `document.rs` `adopted` 字段 (死节点清扫、设备变化时重取字体), `sheets.rs` `set_node_sheet` 的 `before` | `adoptedStyleSheets`: 构造的表 (`new CSSStyleSheet()`) 以 JS 给的键存文字、media、disabled、base URL (`set_constructed_sheet`); 每棵树 (文档是 `None`, 影子树是宿主) 收养的表按顺序在 acss 里各加一份, 排在这棵树所有 `<style>` / `<link>` 的表之后 (`set_adopted_sheets` 只换掉和上一次不同的后缀; `set_node_sheet` 新加的节点表插在第一份收养的表前面). 同一张表收养两次就有两份, 改它的规则、media、disabled 时每份都改 (`set_sheet_text` 等, 不重建), 其中的 `@font-face` 照常取. 键被 JS 回收时 (`drop_constructed_sheet`) 从所有树里拿掉; 宿主死了它那棵树的收养表也拿掉 |

**`src/webgl/glsl/preprocessor`**: pp-rs 0.2.1 (Corentin Wallez, BSD-3-Clause, `LICENSE.BSD`), 这个 GLSL 前端的预处理器, 连它的测试一起搬进来
(只有这里用它, naga 没开 `glsl-in`). 改动处加 `acde:` 注释: GLSL ES 没有 16 / 64 位字面量, 数字后面的 `s` / `h` / `l` 是下一个记号
(标识符), 不再在词法阶段报错, 没展开的宏里写什么都不出错 (three.js 把材质名写进 `#define SHADER_NAME`, `bridge-stone-2s` 在上游编不过), 用在代码里照样
是语法错误. 原版的 `std::usize::MAX` 和省掉的生命周期写全了.
上限 (照 ANGLE): 标识符最多 1024 个字符 (WebGL 2 的规定; WebGL 1 是 256, 这里也按 1024, 超了是 `IdentifierTooLong`), `#if` 里一元运算符和
括号最多嵌套 256 层, 宏参数的展开最多嵌套 256 层, 一份源码 (连 `#if` / `#line`) 从宏里展开出来的一共最多 16 MB (标识符按长度算, 宏参数每复制到一层都再算一次),
超了是 `RecursionLimitReached` 编译错误; `#if` 里展开成空的宏之后接着往下读.

**`src/webgl/glsl`**: naga 30.0.1 的 GLSL 前端整个搬进来 (原 `front/glsl`, MIT OR Apache-2.0), 跑在 crates.io 原版 naga 的公开接口上
(naga 私有的几样在 `glsl/compat.rs` 重写); 改动处加 `acde:` 注释. 加的是 WebGL 方言 (`Frontend::parse_webgl`、`WebGlOptions`: `front/glsl` 的 `Frontend::parse_webgl`、`WebGlOptions`: ES 1.00 / 3.00、attribute / varying、组合采样器拆开 (数组按常量下标、采样器参数带隐藏的采样器参数)、散 uniform 成块、`gl_FragColor` / `gl_FragData` / int `gl_VertexID`、矩阵 attribute 按列、出口翻 y 改 z、宽点、丢掉的接口变量), 另外 `const in` 参数、`modf`、精度语句接受采样器、嵌套深度上限 128 (表达式和语句; 深的源码报错而不是栈溢出)、数组层数 / 采样器数组长度的上界.
std140 下比步长窄的 scalar / vec2 数组元素包进 16 字节的结构体 `acde_padded { value }` (`offset::PADDED`), 取元素时自动接上 `.value`,
webgl 枚举 uniform 时 (`shader.rs` `unpadded`) 解开这层; 这样各后端 (MSL 没有自己的数组步长) 都保持 std140 布局, 不用改 naga 后端.

**wgpu-hal (`vendor/wgpu-hal`, 只建 OpenGL ES 上下文)**

- 上游: crates.io `wgpu-hal` 30.0.2 (gfx-rs/wgpu 的 v30.0.2), 整个包原样拷入 (含 LICENSE.MIT / LICENSE.APACHE), 根 `Cargo.toml` 的
  `[patch.crates-io] wgpu-hal = { path = "vendor/wgpu-hal" }` 换上. cargo 的 patch 只认根工作区: acdes、acdev-next 编 libacde 时也要在它们的根
  `Cargo.toml` 写同样的 patch (acdes 写 `../libacde-next/vendor/wgpu-hal`, acdev-next 写 `vendor/libacde-next/vendor/wgpu-hal`), 否则用的是 crates.io 原版.
- 改了什么: `src/gles/egl.rs` 的 `Inner::create` 里 `supports_opengl` 恒为 false (上游是 EGL 1.4 以上且 `EGL_CLIENT_APIS` 含 `OpenGL` 时为真),
  于是只走 `create_context(OPENGL_ES_API, …)`, 并打一行 debug 日志. 其余一字未改.
- 为什么: 原版只要 EGL 给桌面 OpenGL 就先建桌面上下文, 没有选项可以关掉 (`GlBackendOptions` / `WGPU_GLES_MINOR_VERSION` 只管 ES 的小版本,
  用了桌面 GL 时还会被忽略). virgl (acdev 客户机, 宿主 D3D12) 同时给桌面 OpenGL 4.2 core 和 OpenGL ES 3.1: 选了桌面 4.2 时 naga 出
  `#version 420 core`, vello 的 binning / coarse / fine_area 计算着色器要 `ARB_arrays_of_arrays` 而 virgl 在计算着色器里不支持, 管线建不出,
  并且 vello 多线程建管线时这个错误被 wgpu 当致命错误 panic, 桌面全黑; 走 OpenGL ES 3.1 时 naga 出 `#version 310 es` (ES 3.10 本身有数组的数组),
  vello 管线 0 报错. 桌面 OpenGL 路径因此删掉, 不留开关.
- 升 wgpu 时: 拷新版 wgpu-hal 进来, 重做同一处改动, 改这里写的版本号; 上游接受补丁 (草稿,
  发之前给用户看) 后改用上游的选项, 删掉 `vendor/wgpu-hal` 和 patch.

**fontique (`vendor/fontique`, 回退字体查询按脚本的默认键缓存)**

- 上游: crates.io `fontique` 0.12.0 (linebender/parley 的 fontique), 整个包原样拷入 (含 LICENSE-MIT / LICENSE-APACHE), 根 `Cargo.toml` 的
  `[patch.crates-io] fontique = { path = "vendor/fontique" }` 换上; 和 wgpu-hal 一样, acdes、acdev-next 的根 `Cargo.toml` 也要写同样的 patch
  (路径同上, 换成 `vendor/fontique`).
- 改了什么: `src/collection/mod.rs` 的 `CollectionInner::fallback_families` 开头, 不在 fontique 跟踪表里的 (脚本, 语言) 键 (`is_tracked()` 为假)
  换成这个脚本的默认键 `FallbackKey::new(script, None)` 再查, 改动处有 `acde:` 标记. 其余一字未改.
- 为什么: 不跟踪的键本来就把语言规范成空, 问系统 (CoreText `CTFontCreateForString`, 不带语言) 的参数和默认键完全一样, `FallbackMap::get`
  也把它当默认键读; 但 `FallbackMap::set` 对不跟踪的键什么也不存, 于是默认键还没被查过时, 每次都重新问 CoreText. 拉丁、西里尔、希腊等大多数脚本
  都不在跟踪表里, 文档有 `lang` (比如 `zh-CN`) 时, 拉丁文的键就是不跟踪的; 再加上 `Query::set_fallbacks` 每次都另查一次汉字键, 单项缓存
  `fallback_cache` 来回换, 每段文字布局 (DOM 文字、canvas `fillText` / `measureText`) 都要走一遍 CoreText 的描述符匹配. 换成默认键后结果不变,
  只是第一次之后命中 `data.fallbacks`. 独立小程序 (fontique 0.12.0, 本机系统字体): 拉丁 + zh-CN / ja / en 的键与汉字键交替查一对,
  原版每对约 2.2 µs, 改后约 32 ns, 查到的字体族相同 (Helvetica).
- 升 parley / fontique 时: 拷新版进来, 重做同一处改动; 上游修好后删掉 `vendor/fontique` 和 patch.
