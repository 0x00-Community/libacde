# 实验特性 engine-j8: 应用页面跑在 j8 上

特性 `engine-j8` (默认关) 打开后, 宿主窗口里的应用窗口 (`spawnWeb` 收到 `kind: 'window'` 且带 `app` 的 init) 不起 V8 isolate,
改在 [j8](https://github.com/0x00-Community/j8) 上跑页面; 启动器 (Broker)、桌面页和 Web Worker 仍在 V8 上. 它是原型, 只保证纯 HTML 应用
(DOM、样式、内联和模块脚本、定时器、`requestAnimationFrame`) 能显示, 别的能力还没接.

j8 是 git 依赖, 钉完整提交号 (`Cargo.toml` 的 `j8`, 带 `json` 特性). 升 j8 单独一个提交, 写明从哪个提交升到哪个、为什么.

## 怎么跑起来

- `src/host/j8web/spawn.rs`: Broker 线程上的 `spawnWeb` 先问这里; 是应用窗口就把 init 转成 JSON (`token` 是 BigInt, 单独取出), 起线程
  `acde-j8`, 返回的句柄 `post` / `terminate` 什么都不做, `busyMs` / `cpuMs` 回 0. 线程结束时照常调 `onExit`.
- `src/host/j8web/mod.rs`: 每个页面一个 `j8::EventLoopSet` (一条循环线程) 和一个运行时 `J8Web`, 原生对象装在 `__j8_native` 的
  `host`、`dom`、`surface` 上. 启动参数 (`Start`: 名字、init、surface 令牌、应用、`Platform`) 经 `rt.enter` 放进循环线程的线程局部量, 然后把
  `acde-runtime:/j8.js` 当模块求值, `run_until_idle` 一直跑到页面关掉.
- 文档、surface 和资源都在循环线程的线程局部量里 (`Document` 不是 `Send`); 所以一个页面只能有一条循环线程.
- `src/host/j8web/dom.rs`: DOM 原生接口和 V8 那边共用同一张表 (`src/host/dom/natives.rs` 的 `dom_natives!`, 参数助手和返回值转换各引擎自己写).
  `setLoader` / `loaded` 是空的 (页面经网络取的资源还没接); `wantAnimationEvents` 的唤醒在下一次 `pump` 时请求出帧.
- `src/host/j8web/surface.rs`: `claim` 认领宿主给的 surface; `wait` 回一个 promise, surface 有事件或要出帧时由出帧线程的唤醒落定.
- `src/host/j8web/natives.rs`: 时间、日志、读资源、URL 解析、编解码、随机数, 和 `moduleSource` (登记内联模块的源码).
- `src/host/j8web/modules.rs`: j8 的 `Platform`. `load_module` 把说明符按引用方解析成 URL, 先查登记过的内联模块, 再按应用的资源目录读
  `http://acde.local/...` 下的文件. 资源目录在建文档时登记; 登记表是进程级的, 所以同一时刻只支持一个 j8 页面.
- `js/page/src/j8/index.ts` (打成 `j8.js`): 在原生对象上拼出 acde-dom 要的 `HostNative` (定时器用 `host.sleep`; `runScript` 是间接 `eval`;
  `importModule` 是 `import()`; `runModule` 先 `moduleSource` 再 `import()`; `serialize` / `deserialize` 暂用 JSON), 建文档、认领 surface、
  `install` acde-dom、读应用入口的 HTML 交给 `loadPage`, 然后用页面胶水的 `Host` 跑事件循环. 定时器回调之后调 `page.endTask()`, 页面才会请求出帧.
- 设了 `ACDEV_JS_DIR` 时 `j8.js` 也从那个目录读 (带这个特性时发布构建也认), 改 JS 不用重编 Rust.

## j8 的缺口 (原型里遇到的)

- 错误没有调用栈, 也不给出错位置 (`Error.stack` 没有, 异常文字只有消息). 查问题只能靠打点二分.
- `#[j8::object]` 装上的方法不可枚举: `{ ...natives }` 什么都拷不到. acde-dom 的 `bindDom` 是展开原生对象的, 所以 `j8.ts` 先把 `dom` 拷成
  一个方法可枚举的普通对象. V8 那边的 `methods!` 装的是可枚举属性.
- 没有 `Intl`.
- 没有未处理拒绝的回调: 异步回调里抛的错没人报.
- 事件循环里没有定时器: 每个 `setTimeout` 起一条睡眠线程再唤醒 (原型的做法, 要换成一个定时器线程或 j8 自带的定时器).
- 绑定里不能求值模块: 只能经 `Platform::load_module` 供源码再 `import()`; `Platform` 是整个 `EventLoopSet` 共用的, 拿不到是哪个运行时在问.
- 没有结构化克隆的序列化接口, `postMessage`、IndexedDB 这类要 `serialize` 的地方现在走 JSON, 类型会丢.
- 运行时不能钉在一条线程上: 循环线程多于一条时会互相偷任务, 依赖线程局部量的绑定就会错, 所以每个页面只开一条.
- 字符串按 UTF-8 存, 孤立的代理项会丢.

## 原型还没做的 (不是 j8 的缺口)

- 和 Broker 之间的消息 (`port`): 页面不收不发, 所以开发通道里要页面回答的请求 (`eval`、`inspect`、控制台转发、热重载) 都不工作;
  `shot` 由宿主读回窗口, 能用.
- 经网络取的资源 (`fetch`、外链样式表和图片的加载回调)、存储、`acde:` 模块、Worker、WebGL / WebGPU、音频、DevTools.
