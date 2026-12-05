# SDK `@acde/api` (`acde-api/`)

> 路径相对仓库根。

`@acde/api` 是运行时删掉的 `web/` 的替代品 (群里结论): 学 workerd, npm 包是薄壳, **只有类型声明, 没有 JS 逻辑** (plugin-api 副本例外, 见下「plugin-api 副本」).
它描述运行时给应用的东西: `acde:*` 模块 (运行时注入页面, 包里只是 `declare module`)、包清单、`acde.config.jsonc`、服务、能力、页面对象和事件的类型.
来源是删除前的 `web/packages/acde-api` (acdert `91e7dd1e` 的父提交, 本仓库的历史), 只取纯类型声明. 它和清单规则 `manifest/` 原在 acdev 的
`npm/` 里, 随运行时库一起拆进本仓库: 运行时编译时要读它们, acdes 不该为此检出 acdev.

## 怎么引用

- 仓内: `js/tsconfig.json` 的 paths 把 `@acde/api` 指到 `acde-api/src/index.d.ts`; `manifest/` 用相对路径 `import type`.
- acdev-next 的命令行 (子模块): `"@acde/api": "file:../vendor/libacde-next/acde-api"` (acdev-next 的 `npm/package.json`), 用 `import type { … } from '@acde/api'`.
- 工程从 npm 取: `"@acde/api": "npm:@dopame/acde-api@^<版本>"` (npm 别名, 导入名仍是 `@acde/api`); 怎么打包、发布见下「发版」.
- 别的仓库或工程在本机: `"@acde/api": "file:<libacde 检出>/acde-api"`.
- 入口 (`package.json` 的 `exports`, 只有 `types` 条件, 没有 `default`): `.` (全部类型和全部 `acde:*` 模块)、`./app` (应用能导入的模块)、
  `./shell` (桌面和它自己的应用另外能导入的外壳模块). 页面里用 `/// <reference types="@acde/api/app" />` 拿到 `acde:*` 模块的类型.
  只能 `import type`: 包里没有 JS, 运行时 `import '@acde/api'` 找不到入口.
- 一个工程只用一个入口: 应用的类型从 `./app` 取, 桌面从 `./shell` 取; 和 `.` 混用时 `acde:*` 模块的声明重复, 类型检查报冲突 (TS6200, 原包就是这样;
  `skipLibCheck` 开着时不报).
- `acde-api/package.json` 是仓内的 `@acde/api`, 一直 `"private": true`: acdev 的 `file:` 依赖、拷贝和 `dist.ts` 认这个名字. npm 上的 `@dopame/acde-api`
  的清单由打包脚本从它生成 (见下「发版」).

## plugin-api 副本 (`acde-api/vendor/plugin-api`)

- 声明式操作和插件工具同形 (见 `docs/agents/runtime/webs.md`「声明式操作」): `AppAction`、`ActionAnnotations`、`Caller`、`ToolRisk`、`JsonSchema` 只在
  plugin-api (Dopame 与 form 共用的插件接口) 里定义一次, `acde-api/src/types/actions` 从副本 re-export; 清单规则 `manifest/actions.ts` 的
  名字规则 `TOOL_NAME` 和档位 `TOOL_RISKS` 也从副本取, `manifest/index.ts` 原样导出. 页面一侧专用的 `ActionCall`、`ActionResult`、`ActionError`、
  `ActionHandler`、`AcdeActions`、`ActionTarget` 仍在本仓库.
- 副本只读, 放在 `acde-api/` 里 (`package.json` 的 `files` 含 `vendor`), acdev 拷 acde-api 时一并带走; 发到 npm 的包里是由它生成的 `.d.ts` (见下「发版」).
  只放类型和校验用得到的源码: 从 `src/tools.ts` 出发顺着相对 import 取到的文件 (现在 4 个), 不带测试、例子和一致性用例. 这几个是 `.ts` 源码,
  仓内的包因此不再是纯 `.d.ts`, 但仍只供 `import type` 和清单规则用.
- `acde-api/vendor/plugin-api/SYNCED.json` 记源提交. 更新: 在 plugin-api 检出里提交好 (没有未提交改动), 然后 `bun scripts/plugin-api.ts sync`
  (源目录取 `PLUGIN_API_DIR`, 默认仓库旁边的 `../plugin-api`), 跑类型检查和 page、launcher 的单测后连同 `SYNCED.json` 一起提交.
  `bun scripts/plugin-api.ts check` 核对副本和记下的提交一致 (源目录不在就跳过); 不一致说明有人直接改了副本: 改 plugin-api, 再 sync. 只复制 git 跟踪的文件,
  跳过 `AGENTS.md` 和 `.gitignore`.

## 版本与兼容

- 版本号跟 `acde-api/package.json` 的 `version`; 小版本 (含补丁) 只增不删: 新增类型、方法、事件、字段可以, 不删、不改名、不收窄已有的.
- 要替换的接口先标过时并保留可用: 运行时照旧实现, 旧事件照旧发出 (可以由新事件推出来). 标法两处都要:
  - 声明文件里, 在它上方写一行 `/** @deprecated 改用 <替代者> */`, 让编辑器划线. 这是代码不写注释的唯一例外, 只限 `acde-api/` 的 `.d.ts`,
    只写这一行;
  - 登记在下面的「已过时」清单: 替代者、从哪个版本起过时.
- 升大版本时统一清理已标过时的接口, 清理清单写进发版说明.
- 从来没有发出过、也没有实现的声明不算接口, 可以在小版本里删, 在这里记一笔.

### 已过时

| 接口 | 替代者 | 起于 |
| --- | --- | --- |
| `ServiceContext.backendToken()`、`onBackendToken()` | `ServiceContext.backend` 的 `connect()`、`up`、`onChange()` (连接由管家代办, 不再交令牌) | 下一个小版本 (系统代办连接 R3) |
| `acde:windows` 事件 `open`、`title`、`state`、`activate`、`parent`、`desk`、`geometry` | `window` (每个窗口一批变化后的完整快照, `first` 表示新窗口, `changed` 列出变了的字段, `previous` 是上一个状态) | 0.1.0 之后的下一个小版本 (repo-split 04) |
| `acde:window` 的 `alias(from, to)` | `serveScheme(name, {standard})` (应用自己的 scheme 的地址本身就是文档的地址和源, 不再借 `http://acde.local` 的路径) | 下一个小版本 |

运行时照旧发这 7 个事件: page 一层收到 `window` 快照后按 `first` / `changed` 推出来再发. `backendToken()` 运行时保留, 但永远回 null, `onBackendToken()` 永不回调.

从没发出过、在小版本里删掉的: `acde:windows` 的 `minsize` (`WindowMinSizeEvent`) 与 `animated` 事件 (只有已删的旧合成器会发, acompositor 下从来没有).

## 结构

`src/index.d.ts`、`src/app.d.ts`、`src/shell.d.ts` (入口); `src/modules/` (`declare module 'acde:…'`); `src/types/` (清单、配置、服务、能力、
页面、事件、权限、软件包 (`software.d.ts`, `acde:software`)、输入法个人数据 (`types/ime/`, `acde:ime`)、office; `acde:inspect` 的类型 (`InspectNode`、`InspectWindow`、`InspectAction` 等) 在子目录 `types/inspect/` (`page.d.ts` 转出它们, 引用路径和放在 `page.d.ts` 里时一样); 窗口外观 `WindowLook` 在子目录 `types/window-look/` (它用模块扩充给 `AcdeDesktop` 加 `setWindowLook`, `page.d.ts` 不动)). 两组类型直接写成字面量联合: `types/names.d.ts` (`IconName`、`ShellModule`;
`IconName` 是任意 freedesktop 图标名的 `string`, 旧的 Dopame 私有名只在过渡用的 `legacy-icons.json` 里)、`types/places.d.ts` (`SharedPlace`、`PlaceCapability`);
`types/modules.d.ts` 的 `AcdeModules`.

## 没有进这个包的 (不是纯类型声明)

命令行要用的那部分在命令行自己的源码里: Vite 插件在 acdev-next 的 `npm/src/vite-plugin.ts`. 清单校验运行时 (`js/page`) 也用, 在本仓库的
`manifest/`, acdev-next 的 `npm/src/manifest/` 只是转出它的薄壳. 删掉的旧 SDK 文件各自的去向:

| 旧文件 | 做什么 | 去向 |
| --- | --- | --- |
| `src/runtime/load.js` (`load()`, 及各入口里 `load` 的声明) | 可选的 `acde:*` 模块: `import('acde:<name>')` 的默认导出, 拿不到时是 null | 没有: 应用直接写 `import('acde:<name>')`, 拿不到时 reject; `acdev check` 只拦可选模块的静态导入 |
| `src/runtime/level.js` (`API_LEVEL`) | 契约级别 (值 1); 运行时编译时读它, Broker 和 `acdev check/build/dev/doctor` 也用 | 值移到本包的 `api-level` (只写一个数字的纯数据, 随包发布); `src/host/mod.rs` 编译时 `include_str!` 读, `manifest/level.ts` 读同一文件 |
| `src/runtime/places.js` (`SHARED_PLACES`) | 共享位置的列表 (类型留下了) | `manifest/places.ts` |
| `src/runtime/platforms.js` (`PLATFORM_SUPPORT`、`RUNNING_MODES`、`platformSupport()`) | 各平台、各跑法下有哪些模块 | `manifest/platforms.ts` |
| `src/vite.js` (`@acde/api/vite`) | Vite 插件: 构建时把 `acde:*` 留作外部模块, dev 时换成会 reject 的替身 | acdev-next 的 `npm/src/vite-plugin.ts` (`acdev build` 用) |
| `src/validate.ts` (`@acde/api/manifest`) | 清单校验 (`Manifest`、`LEGACY_ICONS` (过渡用, 读 `legacy-icons.json`)、`SHELL_MODULES`、`APP_MODULES`、能力列表、导入规则), Broker 和 `acdev check/build` 共用 | `manifest/index.ts` |
| `src/frame.ts` (`FrameThemes`) | 窗框主题的颜色、样式解析成传给原生的格式 | 没有 (运行时一侧的逻辑) |
| `src/index.js` | 上面那些值的再导出 | 没有 |
| `scripts/build.mjs` | esbuild 打 `dist/` 并检查产物 | 没有 |
| `config.schema.json` | `acde.config.jsonc` 的 JSON Schema (编辑器补全) | acdev-next 的 `npm/templates/config.schema.json`, `acdev new` 拷进工程成 `acde.config.schema.json`, 模板的 `$schema` 指向它 |
| `test/` | 上面逻辑的测试 | 没有 |

`acde-dom` (DOM, 改用 blitz, 属系统侧) 和 `acde-host` (窗口表与策略归 acompositor; 应用登记、权限、服务宿主、应用互相打开归 acdes)
是实现, 不搬.

## 发版

SDK 发到 npm 叫 `@dopame/acde-api` (acdev#17「SDK published on npm」). npm 上现在只有旧 acdert 的 0.0.x; 1.x 能打包、检查, 还没发.
acdev 现在的 `npm/scripts/dist.ts` (`--api`) 仍把 `acde-api/` 拷进命令行的发布包, 工程里是 `.acde-sdk/` 副本; 改用 npm 包是 acdev 一侧的事.

### 版本

- npm 版本 = `acde-api/package.json` 的 `version` = 根 `Cargo.toml` 的 `[workspace.package] version`; 两处不一样时打包脚本拒绝 (发版同时改两处, 见
  `docs/agents/dev/release.md`). 小版本只增不删 (上面「版本与兼容」), 工程写 `^<版本>`.
- 每个版本带契约级别: 发布的 `package.json` 有 `"acde": {"apiLevel": N, "minApiLevel": M}`, 取自 `api-level` / `min-api-level` (两个文件也在包里).
  用来和二进制 `--version` 行里的级别比 (acdev#17「Checking that a binary is usable」); 发布后 `bun info @dopame/acde-api acde` 不下载就能查.
  读装好的 SDK 的级别时读包目录里的这两个文件: `file:` 引用的 `acde-api/` 和 npm 包里都有, `package.json` 的 `acde` 字段只在发布的包里.
- npm 上的版本删不掉、不能重发 (只能 deprecate); 发之前先查 `bun info @dopame/acde-api versions`.

### 打包

`bun scripts/acde-api/pack.ts <目录>` 写出 `<目录>/dopame-acde-api-<版本>.tgz`, 打印 integrity 和文件表. 在临时目录里摆好再 `bun pm pack`
(时间和顺序固定, 同一份源码两次打包字节相同). 和 `acde-api/` 的区别:

- 名字 `@dopame/acde-api`, 没有 `private`, `publishConfig.access` 是 `public`; `description`、`license`、`repository`、`types`、`exports` 照抄.
- 没有 `"type": "module"`: 包里没有 JS, 声明按 CommonJS 格式解析, 不带扩展名的相对路径在 `node16` / `nodenext` 下也找得到.
- `typesVersions` 照 `exports` 写一份, `moduleResolution: node10` 的工程也能用 `@acde/api/app`、`@acde/api/shell`.
- plugin-api 副本发成 `.d.ts` (用 `js/` 的 TypeScript 生成), 不发 `.ts`: 工程的编译选项会检查 `node_modules` 里的 `.ts`.
- 只带 `src/` 的声明 (都得是 `.d.ts`, 否则拒绝)、`api-level`、`min-api-level`、`README.md` (给 npm 用户看的) 和根目录的 `LICENSE`;
  不带 `legacy-icons.json`、`SYNCED.json`. 文件取 git 跟踪的, 内容是工作区的: 发版在干净的检出上打.

### 检查

`bash scripts/acde-api/check.sh` (先在 `js/` 跑过 `bun install`; 产物在 `logs/acde-api.*`):

- 打包两次, 字节相同; 文件表、发布的清单、契约级别和上面一致.
- 在本机起一个只认这个 tarball 的 registry, 在临时工程里装 (各用自己的 bun 缓存): 照工程的写法经别名
  `"@acde/api": "npm:@dopame/acde-api@^<版本>"` 装 (ESM 和 CommonJS 两种工程), 再以 `@dopame/acde-api` 本名装一次.
- `scripts/acde-api/sample/` 的 `app`、`shell`、`everything` (`.` 入口)、`direct` (本名的 `.` 入口) 在 `skipLibCheck` 关着时, 于 `bundler`、
  `nodenext`、`node10` 下都没有错误; `misuse` 必须正好报 TS2614 (应用导入外壳模块)、TS2322、TS2554, 包解析不了时这一项不会过.

### 发布

- 谁发: npm 上 `@dopame/acde-api` 的 maintainer (`bun info @dopame/acde-api maintainers` 查, npm 是 `npm owner ls @dopame/acde-api`),
  先登录 npm (`bun pm whoami` 能报出用户名). 不在任何 CI 里, 手工发; 以后并进 libacde 还是 acdev 的发版流程, spec 未定.
- 步骤 (在要发的提交的干净检出上):
  1. `bash scripts/acde-api/check.sh`, 要全过;
  2. `bun publish logs/acde-api.<…>/pack-1/dopame-acde-api-<版本>.tgz` (npm 用户: `npm publish <同一个文件>`); 要两步验证时加 `--otp <码>`.
     预发布版本 (`1.3.0-rc.1` 这种) 加 `--tag next`, 否则 `latest` 会指到它.
- 发完 `bun info @dopame/acde-api@<版本> acde` 核对契约级别; 旧的 0.0.x 留着, 要提示时用 `npm deprecate` (bun 没有这个命令).

## 成员说明 (原声明里的注释)

本仓的代码不写注释, 删除前 `types/page.d.ts` 里的说明搬到这里:

- `AcdeWindows.animate`: 在窗口上放一段短动画. 运行时做不了动画时可以立即完成, 完成事件 `windowanimated` (`on('animated')`) 照样发.
- `OpenHandler.id`: acde 应用 id; 原生程序是它的 desktop entry (`x.desktop`), Windows 上是注册名 (路径或打包应用 id).
- `OpenHandler.icon`: 图标名或 URL; Windows 程序给 `data:image/png` URL 或 `''`.
- `OpenHandler.default`: 没指定应用时 `openPath` 用它打开这个文件 (用户记住的选择, 否则第一个合适的).
- `OpenHandler.system`: Windows: 这个程序是系统自己对这个扩展名的默认程序 (只读, acdev 从不改).
- `AcdeOpenFiles.handlers`: 能打开这个文件的应用. 系统不知道它的类型时 `mime` 是 `''` (Windows); `association` 是 `setDefault` 记住选择用的键:
  MIME 类型, Windows 上是扩展名 (`.md`).
- `AcdeOpenFiles.setDefault`: 为一个 MIME 类型 (Windows 上为一个扩展名, 如 `.md`) 记住 `handler`; 不动系统自己的默认.
- `AcdeWindow.setBackdrop`: 模糊窗口某块区域后面的东西; `effect.shape` 是角形 (`round` / `squircle` / `superellipse(k)`, 类型 `BackdropEffect`). 平台画不准时可以近似 (见 `acde:capabilities` 的 `window.backdrop`).
- `AcdeWindow.setMaterial(material, options?)` / `material()` (类型在 `types/window-look/` 用模块扩充加到 `AcdeWindow`): 整扇窗口 (或 `region: 'titlebar'` 只有标题栏) 的背景材质, 画在窗口内容之下.
  `MaterialName` 内置 `glass` (液态玻璃, `role` 是 `regular` / `clear`, 可用 `group` + `spacing` 跨窗口融合)、`blur` (背景模糊加着色, 没有透镜和高光)、`none`; 其余名字留给以后的自定义效果,
  所以类型是 `'glass' | 'blur' | 'none' | (string & {})`. 名字不合规 (`[a-z0-9._-]`, 至多 64 字节)、`role` / `region` / `spacing` / `group` 写错抛 `TypeError`; 合规但没有这个材质时按 `none` 画并记一次警告,
  `material()` 回实际生效的名字 (此时是 `none`) 和给的选项. `overrides` 是"参数名 → CSS 写法"的表, 参数名同 `--acde-glass-*` 去掉前缀 (`blur`、`tint`、`outline` …), 档位、深浅、
  减少透明度仍由系统定 (减少透明度时一律不透明). 清单 `window.material` 写默认值 (名字或 `{name, role, group, spacing, overrides, region}`), 窗口一开就用.
  给开发者的建议: 长时间存在的主窗口背景用 `blur` (开销中等), 浮在内容上的工具栏和小面板窗口用 `glass` (最贵), 临时弹出用 `blur`; 页面背景要透明, 材质才透得出来.
- `AcdeWindow.bounds` / `on('bounds', handler)` / `setBounds(bounds)` / `setSizeLimits(limits)` / `center()` / `visible` / `show()` / `hide()`: 窗口自己的几何和显隐.
  `bounds` 是 `{x, y, width, height}`: `width` / `height` 是页面 (内容区) 的逻辑像素, 窗框另算; `x` / `y` 是窗口 (含窗框) 左上角在屏幕上的逻辑像素. 宿主变了 (拖动、改尺寸、
  铺满、换屏) 就发 `bounds`. `setBounds` 只改给了的字段 (宽高至少 1, 取整), `setSizeLimits({minWidth, minHeight, maxWidth, maxHeight})` 的 0 或缺省是不限, 之后用户拖边和
  `setBounds` 都夹在里面; `center()` 放到工作区正中. `show()` / `hide()` 显示、藏起窗口 (藏起的窗口不画、不拿焦点, 应用照常跑); 清单 `window.hidden: true` 让应用的窗口
  一开就藏着, `acde.open(..., {hidden})` 管这一次开的窗口 (只有桌面和应用开自己时能藏着开). 平台做不到的不起作用 (surface 没有这几个方法的, 如 C 接口的窗口, 抛 `NotSupportedError`), 页面先看 `acde:capabilities` 的 `window.size` / `window.position` /
  `window.visibility` (宿主窗口都是 `full`; acdes 会话里 Wayland 不让客户端定位置, `position` 和 `visibility` 是 `unsupported`, `size` 是 `full`).
  经 surface 的 `set_bounds` / `set_size_limits` / `center` / `set_visible` 交给宿主 (`SurfaceCommand::Bounds` 等, NaN 是不改那个字段), C 接口 (`ffi.rs`) 不转这几条.
- `AcdeWindow.zoom` / `setZoom(factor)`: 页面缩放, 同浏览器的缩放 (Electron 的 `webContents.setZoomFactor` / `webFrame.setZoomLevel` 就是它): 一个 CSS 像素占
  `zoom` 个窗口逻辑像素, 所以 `innerWidth` 是窗口宽 / `zoom`, `devicePixelRatio` 是屏幕倍数 × `zoom` (同 Chrome), 页面重排并收到 `resize`, 媒体查询重算.
  范围 0.25 到 5 (Chromium 的页面缩放范围), 超出的夹到边上, 不是正数抛 `RangeError`. 实现: DOM 的 `setZoom` 设 blitz 视口的 `zoom`, 排版、绘制、命中都按
  `hidpi_scale × zoom` (渲染线程收的是物理像素, 本来就除以这个总倍数); 页面胶水在两处换算: 进来的宿主事件 (指针、滚轮、拖放、标题栏区域、面板挪动) 在 `keys.ts`
  的 `ShellInput` 里除以 `zoom` (落在 iframe 上的指针事件在 `iframe/input.ts` 的 `FrameInput` 里先除, 命中和交给子页面都用 CSS 像素; 子页面的倍数里已含父页面的缩放), 出去的矩形 (输入法位置、可拖区域、背景材质、面板) 由 `zoom.ts` 的 `zoomedSurface` 和 `Pinned` 乘上 `zoom`; `acde:inspect` 的
  树和点 (`act` 点的位置、`input` 的页面坐标) 也按它换. 缩放只属于这个文档, 换页从 1 开始 (Electron 壳在新文档的欢迎消息里把 webContents 的缩放带过去).
  拖动时的图标不跟着缩放.
- `AcdeWindow.frame` / `setFrame(frame, controls?)`: 换窗框, 取值同清单 `frame` (`true` 运行时的标题栏、`false` 没有、`'overlay'` 按钮浮在页面上), `frame` 是现在的
  (起初是清单的). 换的时候页面 (内容区) 尺寸不变, 窗口外框跟着加减标题栏高 (铺满、全屏的窗口外框不变, 页面变). `controls` 只对 `'overlay'` 有用 (SDK
  `WindowControlsOptions`): `height` 是按钮区和标题栏区域的高 (16–128 CSS px, 缺省是桌面声明的标题栏高)、`color` 是按钮区底色、`symbolColor` 是 Windows 样式按钮的
  符号色 (红绿灯保持自己的颜色; 颜色写法同 `setFrameTheme`)、`visible` (`true` 缺省、`false` 不画、`'hover'` 指针在按钮区上才画)、`position: {x, y}` 是第一个
  (关闭) 圆点的中心, 窗口 CSS px (只对在左边的圆点, Windows 样式的按钮总在自己那一边)、`titlebarArea` (缺省 true) 决定页面有没有
  `navigator.windowControlsOverlay` 和 `env(titlebar-area-*)`. 不认识的键、坏颜色、越界的高抛 TypeError. 选择留在窗口上: 页面导航、重载后的新文档照旧
  (启动器记下 `window.setFrame` 的回报, 重起页面时放进 `WebInit.frame`, 新文档按它认领 surface). 平台做不到的抛 `NotSupportedError`, 看 `acde:capabilities` 的
  `window.frame` (宿主窗口 `full`; acdes 会话还没接 `SurfaceCommand::Frame`, 是 `unsupported`). 经 surface 的 `set_frame` 交给宿主
  (`SurfaceCommand::Frame(WindowFrame, WindowControls)`, `render/decoration.rs`), C 接口不转. `WindowControls` 的几何 (`rect`、`titlebar_area`、`button_at`、
  `shift`) 和画法 (`Decoration::controls`) 在 render 里, 前端只按它画和命中.
- `AcdeWindow.accent()` / `on('accent', handler)` (类型同在 `types/window-look/`): 系统强调色的原值 `#rrggbb`, 系统没设 (门户的 `accent-color` 是 -1 或越界) 或没有门户 (宿主会话) 时是 `null`;
  原值变了发 `accent`, 参数是新值. 用来分清"没设"和"用户正好选了默认色": CSS 的 `AccentColor` 在没设时是默认的 `#0075ff`, 区分不开. 来源只有一条, 同 `AccentColor`
  (门户 → launcher → 页面消息 `{type: 'accent', color}`, 见 `docs/agents/dev/build-run.md` 的强调色); 页面初始化参数 `accent` 和这条消息都原样保留 `null`, 渲染收空串表示没设.
- `AcdeWindow.wallTone()` / `on('wallTone', handler)` (用户选定的公开方法, 类型 `WallTone = 'light' | 'dark' | null` 同在 `types/window-look/`): 窗口所在屏的壁纸整体偏亮还是偏暗,
  `light` 表示壁纸偏亮、字该用深色; 还没收到壁纸图、算不出来或没有门户 (宿主会话) 时是 `null`. 壁纸变了或窗口换到别的屏、值变了才发 `wallTone`.
  来源是 acdes 算好经门户 `org.acde.appearance` 推的 `wall-tone` (`a{su}`, 键是屏幕名, 值 0 未知、1 亮、2 暗) 和 `primary-output` (`s`, 主屏名);
  启动器按窗口表行的 `output` (窗口中心所在屏) 取值, 取不到用主屏, 都没有是 `null`, 经页面消息 `{type: 'walltone', tone}` 和初始化参数 `wallTone` 交给页面.
- `acde:actions` (J2, 类型在 `types/actions/`): `handle(name, handler)` 给清单 `acde.apps[].actions` 里声明的操作注册处理函数,
  `handler(args, {caller, target?, signal, progress})` 回 `{ok: true, output?}` 或 `{error: {code, message}}`. 声明的形状 `AppAction` 和插件的工具同形,
  `Caller`、`ToolRisk`、`JsonSchema` 也在这里 (dopame 的插件接口以后改为从这里导出, 不再各写一份). 见 `docs/agents/runtime/webs.md`「声明式操作」.
- `AcdeWindow.on('suspend' | 'resume')` (J3): 系统挂起、恢复这扇窗口的应用时发; 收到 `suspend` 后页面的计时器和动画帧被节流, 清单
  `lifecycle.suspendable: true` 的应用会被冻结 (这之后不再跑任何代码, 所以要存的东西在处理函数里同步存好). 清单的 `lifecycle: {suspendable?, endsAnytime?}`
  (缺省都为 false) 见 `docs/agents/runtime/webs.md`「挂起与恢复」; `endsAnytime` 告诉系统这个应用可以不经询问直接结束.
- `acde:world` (`AcdeWorld`, 只在 `window.world: 'isolated'` 的 preload 的隔离世界里能 import): `exposeInMainWorld(key, value)` 把值抄到页面的 `window[key]` (不可改),
  函数变成页面里能调的函数; `executeInMainWorld({func, args})` 在页面的世界里跑 `func` 的源码; `importInMainWorld(url)` 在页面的世界里 import 一个模块; `mode` 是
  `isolated` 或 `shared`. 见 `docs/agents/runtime/realms.md`「隔离世界」.
- `AcdeWindow.on('beforeclose')`: 两个重载, 处理函数返回 `boolean` (或它的 Promise) 或 `void`; 等同于签名 `() => boolean | void | Promise<boolean | void>`.

## 系统模块的错误与事件

- **统一错误** (`AcdeError`, `AcdeErrorCode`): `acde:network`、`acde:system`、`acde:processes`、`acde:bluetooth`、`acde:audio`、`acde:devices`、`acde:power`、`acde:input`、
  `acde:display` 的方法失败时 (同步抛出或 Promise 拒绝) 都是 `name === 'AcdeError'` 的 `Error`, 带 `status`、`code`、`module`, 原错误放在 `cause`;
  原错误自己的代码 (如 napi 一侧 `network_failed`) 放在可选的 `reason`. 这个包只有类型, 判别用 `error.name === 'AcdeError'`.
  页面胶水 `js/page/src/sysmodules.ts` 的 `checkedModule` 统一换: 原错误的消息是 `{"code", "message"}` 的 JSON (runtime `failure()` 和 `bad_request()`
  这样编) 时先拆开, 消息用里面的原文. 归类顺序:
  1. 显式带的代码是下面五种之一就照用 (Rust 一侧参数校验用 `crate::runtime::bad_request` 带上 `bad_request`, 如主机名、时区、电源设置、亮度、
     蓝牙 / 声音设备号、输入法; `binding::Error::reply` 把这种 JSON 拆成消息加 `code`);
  2. `forbidden` (403): 消息含 `not given to` / `not in the capabilities` (没授予);
  3. `unsupported` (501): 这个运行时或平台做不了; `service_not_running` (503): 系统服务或总线不在 (NetworkManager、BlueZ、UPower、fcitx5 等);
  4. `bad_request` (400): 原错误是 `TypeError` (宿主一侧的参数检查);
  5. `failed` (500): 其余. 原错误带数字 `status` 时照用.
- **导入被拒** (`src/host/modules.rs` 的 `import_error`): `acde:*` 模块因为清单没声明而不给时, 动态 `import()` 拒绝、静态 `import` 抛出的都是
  同一个 `AcdeError` (`code: 'forbidden'`、`status: 403`、`module` 是去掉 `acde:` 的名字, 消息保留原文); 提供它的服务停了而被拒时是
  `service_not_running` / 503. 别的模块解析错误照旧是 `TypeError`.
- **`acde:network` 的 `on('changed', handler)`**: 返回取消函数, 和别的系统模块一样; `watch(callback)` 保留作兼容写法.
- **`acde:power` 的事件载荷**: `PowerPromptEvent` (`prompt`)、`PowerCriticalEvent` (`critical`, `action` 和 `seconds`) 具名导出.
- **`acde:processes`** (类型在 `types/processes/index.d.ts`, 实现见 `docs/agents/runtime/architecture.md`): 方法失败同样是 `AcdeError`.
  - `sample()`: `at` 是取样时刻 (毫秒), `interval` 是距同一页面上一次 `sample()` 的毫秒数, 第一次是 0, 这时所有速率都是 0.
    `ProcessEntry.cpu` 是占一个核的百分比 (同 top, 多线程可超过 100); `cpuTime` 是累计 CPU 秒数; `memory` 是内存字节 (Linux 是常驻内存 RSS, macOS 是
    `phys_footprint`, 同活动监视器的「内存」列); `started` 是启动时刻 (毫秒);
    `read` / `written` 是每秒读写磁盘的字节 (Linux `/proc/<pid>/io`, macOS `proc_pid_rusage`), 读不到 (别的用户的进程) 时是 null; `own` 是和页面同一个用户;
    `name` 是 comm, 被截断时换成 argv[0] (macOS 读不到 argv 时用可执行文件路径) 的文件名;
    `command` 是用空格连起来的命令行 (最多 1024 个字符, 内核线程为空; macOS 上别的用户的进程只有可执行文件路径).
    macOS 不让普通用户读别的用户 (root、`_spotlight` 等) 进程的计数, 这些进程照样列出, 但 `cpu`、`cpuTime`、`memory`、`threads` 是 null, `state` 是 `other`
    (Linux 上这四项总有值).
    `state` 在 macOS 上: 有线程在跑是 `running`, 否则 `sleeping`, 另有 `stopped`、`zombie`、`idle` (还在创建).
    `CpuLoad.usage` / `user` / `system` / `cores` 是整机或每个核的 0 到 100, `load` 是 1 / 5 / 15 分钟的平均负载.
    `MemoryLoad.used` 在 Linux 是总量减可用 (`MemAvailable`), `cached` 是 Cached + Buffers + SReclaimable, `pressure` 是 PSI 内存 `some avg10` 的百分比, 内核没有 PSI 时是 null.
    macOS 上 `used` 同活动监视器的「已使用内存」(App 内存 + 联动 + 被压缩), `cached` 是「已缓存文件」(external + purgeable 页), `available` 是总量减 `used`,
    `pressure` 是 null (没有对应 PSI 的量).
    `DiskLoad` 在 Linux 只算 `/sys/block` 下有 `device` 的整块盘 (不算分区、loop、zram), macOS 是各 `IOBlockStorageDriver` 的 `Statistics` 之和; 单位是每秒字节和每秒次数.
    `network` 每块网卡一项 (不含回环; macOS 只列已启用、在用、有过流量的), 没有按进程的网络数据.
    `power` 是第一块电池的功率 (瓦, Linux `power_now` 或电流乘电压, macOS 是 IOPowerSources 的电流乘电压) 和电量, 没有电池时是 null.
    `gpus` 和进程的 `gpu` / `gpuMemory` 现在只有 Linux (DRM fdinfo).
  - `details(pid)`: `command` 是 argv 数组 (macOS 上别的用户的进程只有可执行文件路径); `executable`、`cwd` 读不到时是 null;
    `files` 是打开的文件 (Linux `/proc/<pid>/fd` 的指向; macOS 是 `PROC_PIDLISTFDS`, 文件给路径, 别的写成 `socket:[fd]`、`pipe:[fd]` 这样; 最多 200 个, 余下的个数在 `moreFiles`),
    读不到 (别的用户的进程) 时是 null. 进程不在了是 `failed`.
  - `signal(pid, signal)`: 没有 `{"signal": true}` 或不是自己用户的进程是 `forbidden`, pid 不是正整数、`signal` 不是 `terminate` / `kill` 是 `bad_request`, 进程不在了是 `failed`.
- **`acde:system` 的 `on('changed', handler)`**: 载荷 `SystemChange {storage, hostname, timezone, ntp, synchronized, lastSync}`, 每次是完整的一份. 有订阅者时页面胶水
  (`SystemWatch`) 每 30 秒一起读 `storage()`、`info().hostname`、`time()` 的 `timezone`、`ntp`、`synchronized`、`lastSync` (只比较这几项, 运行时间之类会变的字段不算),
  任一和上一次不同才发; 本页面 `setHostname` / `setTimezone` / `setNtp` / `setTime` / `syncNow` 成功后立刻再查一次, 不等 30 秒. 最后一个订阅者取消就停,
  推送频率不会高过这个.
- **`acde:system` 的时间** (`machine/system/timedated.rs`): `time()` 回 `SystemTime {timezone, ntp, canSetTime, canNtp, synchronized, lastSync, server}`. `canSetTime` 是 timedated 可达,
  `canNtp` 是 timedated 的 `CanNTP`, `synchronized` 是 `NTPSynchronized`; `lastSync` 是 timesync1 `NTPMessage` 的目标时间戳 (毫秒, spike 的不算), `server` 是 timesync1 `ServerName`,
  timesyncd 刚起、还没收到应答时两者是 null. `setTime(epochMs)` 调 timedated `SetTime`, 自动设置时间开着时回 `bad_request`. `syncNow()` 经 systemd1 `RestartUnit("systemd-timesyncd.service", "replace")`
  让 timesyncd 立刻再查一次 (要 polkit 放行这一个单元的 restart, 规则在系统镜像里), 自动设置时间关着时回 `bad_request`.
- **`info().serial` 只给系统应用和桌面**, 和写方法同一个判断 (`Access::Change`), 别的应用总是 null: macOS 上任何用户都能读序列号, 它能长期认出这台机器;
  Linux 上 `product_serial` 本来只有 root 能读, 普通会话里一直是 null.
- **`acde:system` 的写方法** (`setTimezone`、`setNtp`、`setTime`、`syncNow`、`setHostname`) 只给系统应用和桌面 (欢迎消息 `tier.system`): src/host `capabilities/system.rs` 按
  进程起来时的 `tier.system` 定 `Access`, 不是系统应用时写方法回 `forbidden`; 页面胶水只在原生对象的 `changes` 为真时挂这几个方法, 第三方应用的 `acde:system` 上没有它们.
  最后一道仍是 polkit, 它只按用户判断.
- **`acde:system` 在 macOS** (`machine/system/macos.rs`): 只读, 不提权, 不调 `sudo` / `osascript`. 写方法先照样按 `Access` 回 `forbidden`, 系统应用调时回
  `unsupported`, 消息说明在 macOS 系统设置里改 (改时间、时区、电脑名都要管理员).
  - `info()`: `hostname` 是电脑名 (`SCDynamicStoreCopyComputerName`, 系统设置「共享」里的名字), 读不到时用 `kern.hostname` 去掉 `.local`; `os` 是 `macOS <kern.osproductversion>`,
    `kernel` 是 `kern.osrelease`, `cpu` 是 `machdep.cpu.brand_string`, `cores` 是 `hw.logicalcpu`, `memory` 是 `hw.memsize`, `uptimeSeconds` 按 `kern.boottime` 算.
  - `info()` 的硬件: `gpu` 是各 `IOAccelerator` 服务的 `model` (Apple 芯片上是芯片名; 读不到 `model` 时是空数组, Intel Mac 没有验证过);
    `npu` 在有 `H11ANEIn` 服务 (神经网络引擎) 时是 `"Apple Neural Engine"`, 否则 null; `serial` 是 `IOPlatformExpertDevice` 的 `IOPlatformSerialNumber` (只给系统应用和桌面, 见下).
  - `storage()`: `getfsstat` 里本地 (`MNT_LOCAL`)、访达可见 (没有 `MNT_DONTBROWSE`) 的卷, 不算 `/System/Volumes/*`、devfs、autofs 和小于 1 GiB 的; 网络卷不列,
    和 Linux 只列 `/dev/` 设备一致. `/` 在最前, 其余按路径排. `label` 是卷名 (`getattrlist` 的 `ATTR_VOL_NAME`, 如 `Macintosh HD`), `size` / `free` 来自 `statfs` (`f_bavail`).
  - `time()`: `timezone` 是 `/etc/localtime` 指向的 zoneinfo 名 (读不到时用 NSTimeZone 的系统时区); `server` 是 `/etc/ntp.conf` 第一条 `server`.
    普通用户读不到 timed 的状态 (`/var/db/timed` 只给 `_timed`), 所以 `ntp`、`synchronized` 是 false, `lastSync` 是 null; `canSetTime`、`canNtp` 是 false.
  - `timezones()`: NSTimeZone 的 `knownTimeZoneNames`, 排好序.
  - `user()`: `name` / `fullName` 是 `getpwuid_r` 的 `pw_name` / `pw_gecos` (gecos 空时用 `name`). `avatar` 来自 OpenDirectory 的用户记录: `Picture` 指向的文件是 JPEG / PNG 时用它;
    否则 (系统自带头像是 HEIC, 渲染器不解码) 把 `JPEGPhoto` 写到 `$XDG_CACHE_HOME` (缺省 `~/.cache`) 的 `acde/user/avatar.jpg`, 内容没变不重写; 都没有时是 null.
- **`acde:network`** (运行时 `src/runtime/network/`: `mod.rs` 是 hub, 缓存后端、把状态分给 `on('changed')` 的订阅者, `requestLocation` / `openSettings` 不经后端直接分派;
  Linux `linux.rs` (NetworkManager), macOS `macos.rs` + `location.rs`). 两个平台同一组方法和形状, 方法失败的 `reason`:
  `password_required` (要密码, 页面问了密码再 `connect(ssid, password)`)、`not_in_range`、`no_wifi`、`no_device` (没有这块网卡)、`network_failed` (系统接口报错, 原文在消息里)、
  `network_unavailable` (Linux: NetworkManager 不在)、`wifi_off` (macOS: Wi-Fi 关着时 `connect` / `activate`)、`location_required` (macOS, 见下).
  `location_required` 由页面胶水 (`js/page/src/sysmodules.ts` 的 `REASONS`) 归为 `forbidden` / 403, 别的照「统一错误」归类 (多是 `failed`, `reason` 留原代码);
  `unsupported` 直接是 `code`.
  - SDK 里平台相关的成员: `NetworkDevice.switchable` (只在为 false 时出现: 这块网卡 `activate` / `disconnect` 做不了, macOS 的有线网卡), `WifiNetwork.band` 多了 `'6GHz'`
    (macOS 按 `CWChannel.channelBand`; Linux 照旧只按频率分 2.4 / 5 GHz), `requestLocation()` (`NetworkLocation`: `'granted'` / `'denied'` / `'undetermined'`),
    `openSettings(pane)` (`NetworkSettingsPane`: `'network'` / `'wifi'` / `'location'`). Linux 上 `requestLocation()` 总是回 `'granted'` (Wi-Fi 名字不要权限),
    `openSettings` 是 `unsupported`.
- **`acde:network` 在 macOS** (`network/macos.rs`): 状态、变化通知、开关 Wi-Fi 不要任何权限; Wi-Fi 名字 (当前网络的 `ssid`、`networks()` 列表、`connect`、Wi-Fi 的 `activate`)
  要用户给这个程序「定位」权限 (macOS 把 SSID 算作位置信息, 没授权时 CoreWLAN 的 `ssid` 和扫描结果里的名字都是 nil). 不提权, 不调 `sudo` / `networksetup`.
  - `state()`: 网卡是当前网络位置 (`SCNetworkSetCopyCurrent`) 里接口类型为 Ethernet / IEEE80211 的服务, 按服务顺序, 只列此刻存在的 (`getifaddrs` 有它的 `AF_LINK` 项;
    没插的 USB 网卡不列, 和 NetworkManager 一样), 不列 IORegistry 里自己或上层带 `HiddenConfiguration` / `HiddenInterface` 的 (系统设置也不显示它们,
    如 Apple 芯片 Mac 当 USB 设备用的 NCM 网卡 `Ethernet Adapter (en4)`), 同一块网卡只列一次. `state`: 服务停用是 `unmanaged`, Wi-Fi 关着是 `unavailable`,
    `State:/Network/Interface/<名>/Link` 的 `Active` 为真且有地址 (IPv4, 或不是 `fe80:` 的 IPv6) 是 `connected`, 链路通了还没地址是 `connecting`, 其余 `disconnected`.
    `connection` 在连上时: Wi-Fi 是 SSID (有授权时; 没授权时是 null, 服务名「Wi-Fi」不是连接名), 有线是服务名 (「iPhone USB」、「USB 10/100/1000 LAN」这类). `ip4` 是该接口 `IPv4` 键的第一个地址加子网掩码换算的前缀.
    Wi-Fi 的 `ssid` 只取 CoreWLAN 的 `CWInterface.ssid` (没授权时没有这个字段), 不读动态存储里 `AirPort` 键的 `SSID_STR` (那里不按授权过滤, 用它就绕过了定位权限);
    `strength` 是 RSSI 换算的百分比 (`(rssi + 100) * 2`, 截到 0..100, -50 dBm 及以上是 100). 有线网卡的 `carrier` 是链路 `Active`, `speed` 是 `if_data.ifi_baudrate` / 10^6 (Mb/s;
    只在 Wi-Fi 上看到过非零值, 有线网卡没有实测), `switchable: false`.
    `wifiEnabled` 是 `CWInterface.powerOn`. `primary` 是 `State:/Network/Global/IPv4` (没有时 IPv6) 的 `PrimaryInterface`: 是列出的网卡时用它的类型, `utun` / `ipsec` / `ppp`
    开头是 `vpn`, `bridge` 开头是 `bridge`, 别的 `other`.
    `connectivity`: 有主接口时是 `full`, 主接口的 `State:/Network/Interface/<名>/CaptiveNetwork` 有 `URL` 或 `WaitingOnUI` 为真时是 `portal`; 没有主接口但有网卡连上是 `limited`,
    都没有是 `none`. macOS 没有公开的「真能上网」探测结果 (NetworkManager 的 `full` 是探测过的), 所以这里的 `full` 只表示有默认路由、系统的强制门户检查没在等用户;
    `portal` 的判断没有在真的强制门户网络上验证过.
  - `networks(scan)`: 没有 Wi-Fi 网卡回 `[]`; 没授权回 `location_required`; Wi-Fi 关着回 `[]`. `scan` 为真时 `scanForNetworksWithName:nil` (同步, 几秒), 扫描失败或 `scan` 为假时用
    `cachedScanResults`. 同名只留信号最强的一个, 按信号排序. `secure`: 支持 None / OWE (增强开放) 的算开放 (不要密码), 否则算加密; `saved` 按 `CWConfiguration.networkProfiles`
    (这个不要授权也读得到). 扫描结果里没有名字的 (隐藏网络) 不列.
  - `connect(ssid, password?)`: 要授权、Wi-Fi 开着; 按名字扫描 (`scanForNetworksWithName:`), 取最强的同名网络; 不在范围 `not_in_range`; 只支持企业认证 (802.1X) 的回
    `unsupported` (在 macOS Wi-Fi 设置里连); 加密、没给密码、没保存过回 `password_required`; 然后 `associateToNetwork:password:` (同步). 没给密码而失败 (存过但这个程序取不到钥匙串里的密码)
    也回 `password_required`, 让页面问密码; 别的失败 `network_failed`. 这些判断在纯函数 `join_password` / `join_failed` 里, 有单元测试; 真的加入网络没有实测 (会断开测试机走 Wi-Fi 的 VPN).
  - `activate(iface)`: Wi-Fi 网卡是「加入首选的已保存网络」: 扫描, 按 `networkProfiles` 的顺序取第一个在范围里的, 不带密码加入; 有线网卡 `unsupported` (消息指向 macOS 网络设置);
    别的名字 `no_device`. `disconnect(iface)`: Wi-Fi 是 `disassociate`, 有线 `unsupported`. `setWifiEnabled(on)` 是 `setPower:error:` (普通用户可以, 除非管理员在系统设置里要求了密码).
    这几个改动没有实测, 原因同上.
  - `on('changed')`: 一条 `acde-network-state` 线程拥有通知源, 收到信号后等 250 ms 没有新信号 (同 Linux) 再读一次 `state()`, 和上次发出的相同就不发. 信号来自:
    `SCDynamicStore` (派到自己的 dispatch 队列, 不要 run loop) 的键 `State:/Network/Global/IPv4|IPv6`、`State:/Network/Interface` 和模式
    `State:/Network/Interface/[^/]+/(Link|IPv4|IPv6|AirPort|CaptiveNetwork)`、`Setup:/Network/(Global/IPv4|Service/.*)` (只用作通知, 不读 `AirPort` 的内容);
    自己的 `CWWiFiClient` 的事件 (电源、SSID、BSSID、链路、信号、模式; `clientConnectionInterrupted` 时重新登记); 定位授权变化 (授权后 `ssid` 出现).
  - `requestLocation()`: 定位在 `location.rs`. `CLLocationManager` 要在有 run loop 的线程上用, 所以第一次用到时起一条 `acde-location` 线程, 在上面建 manager,
    挂一个 version 0 的 `CFRunLoopSource` (既让 `CFRunLoopRun` 不退出, 也是别的线程的请求通道), 然后一直跑 run loop. 读授权: 别的线程给 source 发信号并唤醒 run loop,
    source 的回调在定位线程上读 `manager.authorizationStatus` (和 `locationServicesEnabled`) 写进共享状态, 读的线程最多等 2 秒 (实测 60 ms 左右), 等不到回 `network_failed`.
    不靠代理的 `locationManagerDidChangeAuthorization:` 拿首个答案: 在本机的测试进程里这个回调一次也没来过 (等 2 秒超时), 代理只留着报授权变化.
    定位服务整体关着算 `denied`, `restricted` 也算 `denied`.
    `requestLocation()`: 程序的 Info.plist (bundle 里的, 或裸可执行文件 `__TEXT,__info_plist` 段里的) 没有 `NSLocationWhenInUseUsageDescription` 时回 `unsupported` (macOS 不会问);
    已经有答案时直接回; 还没问过时置「要问」, source 的回调读到仍是 `undetermined` 时调 `requestWhenInUseAuthorization` (系统弹窗), 之后每秒再读一次, 最多 120 秒,
    读到答案就回, 超时回 `'undetermined'`.
    `state()`、`networks()`、`on('changed')` 都不会弹窗, 只在页面调 `requestLocation()` 时问; 页面应只在用户点了按钮后调它.
    用户拒绝后 macOS 不会再问, 页面用 `openSettings('location')` 打开「隐私与安全性 > 定位服务」让用户自己开.
  - `openSettings(pane)`: 用 `/usr/bin/open` 打开 `x-apple.systempreferences:` 链接 (同宿主窗口 `open_default` 的做法): `network` → `com.apple.Network-Settings.extension`,
    `wifi` → `com.apple.wifi-settings-extension`, `location` → `com.apple.preference.security?Privacy_LocationServices`; 别的名字 `bad_request`.
  - 授权记在谁名下: Dopame.app 里是这个 app (`org.dopame.Dopame` 一类的 bundle id, Info.plist 由 dopame 的 `scripts/release/macos.ts` 写); 裸跑的 `acdev`
    (`acdev dev`) 只有嵌进可执行文件的 Info.plist (acdev-next `src/Info.plist`, bundle id `org.dopame.Acde`), 进程又是终端起的, 弹窗算在谁名下、授权记给 `acdev` 还是终端,
    没有实测 (要用户点一次系统弹窗才知道). 测试只读授权状态, 从不调 `requestWhenInUseAuthorization`.
