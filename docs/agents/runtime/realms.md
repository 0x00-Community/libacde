# realm: 一条页面线程上的几个文档

一个 realm 是一个文档和它的全局: 自己的一套 JS 内建和原型、自己的 `document`、自己的页面胶水. 现在每条页面线程 (web、`acde-frame`、Worker、启动器)
只有一个 realm, 即 `RealmId::MAIN`. 同源的 `<iframe>` 以后作为父页面线程上的第二个 realm (同一个 isolate 里的第二个 context) 跑, 设计见 libacde-next#41.
在那之前, 本篇的机制都在, 但只有 MAIN 一个 realm, 行为和每线程一份状态时一样.

## 接口 (`src/host/realm/`, 引擎无关)

- `RealmId`: 线程内的编号, MAIN 是 0, `open()` 发新的 (从 1 起, 不复用). `current()` 是当前 realm, `enter(id, f)` 在 `f` 期间换成 `id`
  (返回或 panic 时还原). 线程上什么都没进时就是 MAIN.
- `realm_local!`: 写法和 `thread_local!` 一样 (`static X: RefCell<T> = RefCell::new(…);`, 也认 `const { … }`), 每个 realm 一份, 按 `current()` 取.
  用法也一样: `X.with(|x| …)`, `RefCell` 的还有 `with_borrow`、`set` (要别的 `LocalKey` 方法时照样补上).
  所以把一个线程局部量改成每个 realm 一份, 只改声明.
  - MAIN 的那份就放在线程局部量里, 和原来的 `thread_local!` 同时建、同时随线程析构; 别的 realm 的放在旁边的表里, 第一次取时用初始值建.
  - 线程析构之后再取 (别的线程局部量的 `Drop` 里) 和 `thread_local!` 的 `with` 一样 panic. MAIN 的取值只在一处调闭包, 好让它内联进去.
- `close(id)`: 先在那个 realm 里依次跑 `on_close` 登记的收尾函数 (引擎一侧清它的定时器、回调表这类), 再丢掉它在每个 `realm_local!` 里的那份.
  关掉以后再进这个 realm 取值, 拿到的是不留下的初始值. MAIN 关不掉.
- 只有 MAIN 时 (`only_main()`, 线程上没有开着的别的 realm) 不读 context 的 slot, `enter` 进的就是当前 realm 时不改也不还原, 所以只有一个文档的页面多出的只是两次线程局部量的读.
  `current`、`enter` 和 `with` 的 MAIN 分支都内联 (release 是 `opt-level = "s"`, 不标就成了函数调用), 别的 realm 走不内联的 `other_value`;
  `const { … }` 声明的 `realm_local!` 底下的线程局部量也是 const 初始化, 取值不经懒初始化的检查.
- `liveness(id)`: 能跨线程的「还开着吗」, 给后台线程判断回调还要不要送 (`Callback::alive`). MAIN 一直开着.

realm 层不碰引擎, 两个分支 (V8 的 main、j8 的 for-j8) 共用同一份. 进哪个 realm 由引擎的适配层决定.

## V8 的适配 (`src/host/realm/v8.rs`)

- 一个 realm 一个 `v8::Context`, 同一个 isolate. `adopt(scope, context, id)` 登记: 非 MAIN 的 context 上放一个 slot 记它的 realm,
  `of(context)` / `here(scope)` 按它认 (没有 slot 的是 MAIN), 每个 realm 的 context 存在 `realm_local!` 里, `context(scope, id)` 取回.
  同源的两个 context 要设同一个 security token (`set_security_token`), 才能互相读写对象.
- `run_in(scope, id, f)`: 进 realm, 当前 context 不是它的就先进它的 context, 再跑 `f`. `task(id, f)` 包成投到事件循环的任务, realm 已关就不跑.
- 原生函数表 (`binding::v8::install`): 函数的 data 是「realm << 32 | 表号 << 16 | 下标」(一个 Number), 装表时取 `realm::current()`.
  调用时先进 data 里的 realm 再调原生函数, 所以从别的 realm 的代码调过来 (父页面调子文档的 DOM) 也落到它自己的状态上.
- 不在表上的 V8 回调 (`bind::method` / `method_with` / `crate::methods!` 装的, 如 `host`、`port`、`workers`): 包一层 `realm::v8::entering`,
  调用时先进当前 context (即函数所在的 context) 的 realm. 直接 `v8::Function::new` / `builder` 建的不经这层, 碰 realm 局部量的要自己进
  (`createDocument`). 原生函数表用不包的 `bind::plain_method_with`, realm 由 data 给.
  只读线程上的东西、不碰任何 realm 局部量的热路径 (`host` 的 `now`、`timeOrigin`、`log`、`encodeUtf8`、`parseUrl`、`randomBytes` 这些) 用
  `crate::methods!(scope, obj, plain; …)` 装, 不包这一层; 以后谁改成要读 realm 局部量, 就挪回不带 `plain` 的那组.
- 记住出生的 realm, 送达时进它: `Callback` (调用、`call_with` 的 make / after、释放登记项都在那个 realm 里跑; `alive()` 在 realm 关掉后是 false),
  `Post`、`Later` 的落定 (`deferred`、`offload` 的线程和执行器、`then` 的 finish). 送给已关 realm 的回调不跑.
- 事件循环 (`rt.rs`) 一条线程一个, 上面挂的按 realm 分: `set_after_task` / `set_reporter` 记在调用时的 realm 名下, 每个任务之后按登记的先后
  在各自的 realm 里跑收尾钩子; 未捕获的错误和未处理的拒绝交给错误对象 (拒绝时是 promise) 出生的 context 的 realm 的 reporter;
  `setTimer` 的定时器、`delay`、`spawn_local` 记下当时的 realm, 到时在它里面跑, realm 已关就不跑. 关 realm 时 (`on_close`) 删掉它的钩子、reporter 和 JS 定时器.
- 检查: `cargo test --lib host::realm` (`two_contexts_in_one_isolate_route_natives_and_deliveries_to_their_own_realm`: 一个 isolate 两个 context,
  原生函数互相调用、realm 局部量、`Later`、回调、`Post` 各自落到自己的 realm, 关掉后不再送达; `timers_end_of_task_hooks_and_error_reports_belong_to_their_realm`:
  定时器、收尾钩子、拒绝的上报各归各的 realm).
- j8 (for-j8 分支) 现在没有同一个 isolate 里的第二个 context 可用 (见那个分支的 `engine/j8.md`「j8 的缺口」), j8 的页面只有 MAIN; realm 层和各模块的 `realm_local!` 两边共用.

## 哪些状态每个 realm 一份

只有属于一个文档或一个全局的状态才每个 realm 一份; 整条线程共用的资源 (事件循环、isolate、授予的 `acde:` 模块、和启动器的连接、GPU 设备、存储的分区)
仍是线程局部量. 一个模块的状态两样都有时, 拆开: 监听 (JS 回调) 跟着 realm, 资源留在线程上.

| 每个 realm 一份 (`realm_local!`) | 仍是每条线程一份 |
| --- | --- |
| `dom` 的文档、资源目录、外链加载、拖拽图 (`DOC` `ASSETS` `LOADS` `PICTURE`) | `rt` 的事件循环 `LOOP` (钩子、reporter、定时器按 realm 记在里面) |
| `webnative` 的 surface 与唤醒 (`STATE`) | `web` 的页面表、上行连接、堆上限、线程记录 (`WEBS` `UPSTREAM` `HEAP_MB` `THREADS`), `webnative/dialog` 等回答时看的停止标志 (`STOPPING`) |
| `iframe` 的子框架、框架信件的监听、到父文档的连接 (`FRAMES` `LISTENER` `UP`) | `sys` 的平台、`child`、`backends`、`backend` 的后端配置 |
| `modules` 的模块表与 import map (`MAP` `IMPORT_MAP`, 含授予的 `acde:` 模块) | `capabilities/` 的各模块 (授予只给顶层页面) |
| `host` 的结构化克隆钩子与占位 (`HOOKS` `PLACEHOLDERS`) | `picker` (选择器、拖放的文件)、`inspector`、`profile`、`gpuwatch` |
| `web` 的 `port.onMessage` (`ON_MESSAGE`) | `storage/caches` 的租约和队列, `webgpu/canvas` 的管线 `PASSES` |
| `binding` / `bind` / `offload` 的回调与 promise 登记 (`CALLBACKS` `PROMISES`) | `dom/offscreen` 的离屏线程 |
| `storage` 的 localStorage 订阅、`idb` 的连接主人与监听 (`STATE`) | `worker` 的 `PAGE` 与 `SELF`: 见下 |
| `webgl`、`webgpu` (`STATE` `ERRORS`)、`audio`、`capture`、`device` 的 `STATE` | |
| `codecs` (`OPEN` `NEXT`)、`compression` (`CODERS`)、`encoding` (`STREAMS`) | |

带外部登记的 (`webgl` / `webgpu` 的设备丢失监听、`idb` 的连接主人、`audio` 的混音客户端) 在 `State` 的 `Drop` 里注销, 所以关 realm 和页面结束时的
`clear()` 一样收干净.

还没分的: `worker` 的 `PAGE` 把 Worker 表和 `onEvent` (属于文档) 与同时运行的名额、堆预算 (属于整个 web) 放在一起, Worker 线程发回页面的任务也没带 realm;
拆开 (表和监听跟 realm, 名额和预算留在线程上, 起 Worker 时记下 realm、回送时进它) 留到同线程 iframe 要用 Worker 时做.


## 隔离世界 (`src/host/world.rs`, `js/page/src/world/`, `js/dom/src/world/`)

同一个文档的第二个 JS 世界, 照 Blink 的 isolated world (Electron 的 preload 在 `contextIsolation` 下跑在这里): 和页面共用 DOM, 但全局、内建、原型都是自己的,
页面改不了它用的东西, 也拿不到它的对象. 页面线程上一个 realm (`realm::open`) 加一个 `v8::Context`.

- **开**: 页面的 `natives.world.create(options)` (只给 web 页面, `web.rs` 的 `Init::Page`; 只能在主世界里调). Rust 一侧: 主 context 登记为 MAIN (`realm::v8::adopt`),
  新 context 设一个自己的 security token (和页面的不同: 两边的全局代理互相读不了, V8 抛 `no access`), 登记成新 realm; 在里面装 `host` (同页面一套: 定时器、上报、
  模块按 realm 记)、`backend` 原生接口 (到本应用后端的请求, 线程上一份), 资源目录抄主 realm 的 (`dom::adopt_resources`), 模块加载器委托给主 realm 的
  `WebLoader` (`WorldLoader`). 然后 import `acde-runtime:/world.js` (`js/bundle.ts` 的第四个入口) 并调它的默认导出, `create` 回一个 promise, 落定为世界的控制对象
  (`defineModules`, `importModule`).
- **世界自己的平台** (`installWorldScope`, 同 worker 的那套去掉 worker 的部分): console、定时器、`fetch` / XHR (含同步) / `EventSource` / `WebSocket`、流、URL、
  编码、crypto、`structuredClone`, 都是世界里新的一份 JS, 用世界自己的内建. 世界的 `fetch` 等走同一个后端通道和同一条线程 (`acde-window` 照样由原生层写).
  未捕获的错误进世界的 console.
- **DOM 经膜** (`js/page/src/world/membrane.ts` 的 `Membrane`): 世界的 `window` / `self` 和页面全局上其余的名字 (`document`、`location`、各 DOM 类、`addEventListener`…;
  `Event` / `EventTarget` / `CustomEvent` 这些事件类也用页面的, 好让世界造的事件派进页面的 DOM) 是页面对象的代理. 规则:
  - 世界创建时 (页面脚本还没跑) 记下页面全局的自有属性和所有接口原型链上的描述符; 之后经代理取属性、调方法用记下的那份, 页面改了原型 (`Node.prototype.appendChild = …`)
    世界不受影响. 记下的没有的才读当时的值 (动态属性、页面加的 expando).
  - 页面的全局本身有访问检查, 世界不能直接读写它: 经 Rust 在主 context 里编好的辅助函数 (`MAIN_HELPER`: get / set / has / keys / descriptor / define / delete / proto,
    创建时取好 `Reflect` 的方法).
  - 页面对象进世界: 纯数据 (普通对象、数组、TypedArray、ArrayBuffer、Date、RegExp、Map、Set、Error) 抄成世界的值; promise 变成世界的 promise; 函数和其他对象
    (DOM 节点、事件、window) 变成稳定的代理 (同一个对象同一个代理, `instanceof` 对页面的类成立).
  - 世界的值进页面: 同样抄 (用页面的构造器, 抄出来的是页面的对象), 代理还原成页面对象, 函数变成页面 context 里的原生函数 (Rust `bridge`: 数据里放着世界的函数,
    页面拿到的函数的 `constructor` 是页面的 `Function`, 碰不到世界), 抛出的错误抄成页面的错误; 别的类实例照 Electron 的 contextBridge 抄成只有自有字段的普通对象.
  - `MessagePort` 两个世界各有一套, 不能直接用对方的. 世界的端口进页面时 (比如 `window.postMessage(data, '*', [port])` 的转移列表) 先转移到膜手里, 换成页面的
    一对端口, 膜在世界那端和页面那端之间互转消息 (消息里的端口照样换)、互传 `close`, 页面拿到的是页面的 `MessagePort`; 页面的端口进世界同理. 事件处理函数的
    `this` 是端口时给代理, 不换 (否则一调处理函数端口就被转走了). 和 Chromium 不同: Chromium 里两个世界拿着同一个端口, 这里一个端口只能在一边; 世界读到页面的端口
    (比如世界的 `message` 监听读了 `event.ports`) 就把它从页面转走了, 页面手里那个作废. 中转一侧的消息交不过去时只在世界的 console 打一句固定的话, 不把页面的值转成字符串.
  - `isolated` (缺省): 世界往 `window` 上放的东西只在世界里 (expando 留在膜上); DOM 节点上的写照写到页面. `shared` 时一律写到页面 (给 Electron 的 `contextIsolation: false` 用).
- **跨过去的调用在被调的一侧的 context 里跑** (同 Electron 的 contextBridge): V8 的 `Function` 构造器和 `Promise` 构造器 (执行器不是本 context 的函数时) 查的是
  当前「进入」的 context, token 不同就抛 `no access`, 而 JS 调用不换进入的 context. 所以世界调页面的函数 (膜代理的 apply / construct、`executeInMainWorld`、
  `importInMain`) 经 Rust 的 `enter` 先进页面的 context, 页面调桥出来的世界函数 (`bridged`) 先进世界的 context; 世界的 promise 抄成页面的 promise 时, 执行器是
  `bridge` 出来的页面原生函数, 不是世界的箭头函数. 不这样的话, 世界的任务 (preload 的 IPC 监听、`WebSocket` 的消息) 调到的页面回调里, `ipc.invoke` 这类世界的
  async 函数一返回就抛 `no access` (Zettlr 的文件树刷新不了), 页面回调里的 `new Function` 也一样.
- **错误和 promise 不带出世界的对象**: 桥出来的函数 (Rust `bridged`) 在 TryCatch 里调世界的函数, 抛出来的不是页面 realm 的对象就换成页面的新 `Error`
  (原始值照传); 膜的抛出路径 (`thrownToMain`) 先按规则抄, 抄不了也给页面的新 `Error`, 世界的 promise 落定时转换出错同样; 错误按 `name` 选构造器只从固定的
  标准错误表里选 (两边各在启动时记下), 别的名字一律 `Error`, 页面给的名字 (比如 `Function`) 选不到别的东西. 页面启动代码等世界的 `create` / `importModule` 时经
  `js/page/src/world/settle.ts` (`settle` / `worldFailure`): 拒绝的原因换成页面 realm 的新错误 (只取 `message`、`stack`、标准 `name` 的字符串), 模块的命名空间不留,
  所以 `page.reportError` 和页面的 `error` 事件拿不到世界的对象.
- **给 preload 的模块** `acde:world` (只在世界里有): `world.exposeInMainWorld(key, value)` (在页面 `window` 上定义一个不可改的属性, 值照上面抄过去, 已有这个名字时抛错, 同
  Electron), `world.executeInMainWorld({func, args})` (函数源码由 Rust 在主 context 里编译 (`mainFunction`): V8 不许从 token 不同的世界调页面的 `Function`), `world.importInMainWorld(url)`
  (在页面的世界里 import 一个模块), `world.mode`. 页面授予的 `acde:` 模块也在世界里 (`defineModules`, 值是页面那份经膜的代理).
- **清单**: `window.preload` 加 `window.world: 'isolated'` 时 preload 在隔离世界里跑 (缺省 `main` 和以前一样跑在页面的世界). 页面加载等 preload 连同顶层 `await` 做完.
- **开销**: 有第二个 realm 后页面的原生调用不再走「只有 MAIN」的捷径; 实测 20 万次 DOM 原生调用 (`getAttribute` + `setAttribute`), 有隔离世界 34.13 ms、没有 34.10 ms.
- **检查**: `cargo test --lib host::world` (两个 token 互相读不了全局, 辅助函数和 `bridge` 可用, 桥出来的函数属于页面; 真的世界里 preload 的定时器把 IPC 数据交给
  页面的回调, 回调拿到 async 函数给的页面 promise, 两边的 `Function` 都能用); `js/page/test/world.test.ts` 用两个真 realm (`node:vm`) 查膜:
  DOM 共用且代理稳定、页面改原型不影响世界、世界的监听收页面事件、isolated / shared 的写、`exposeInMainWorld` 的抄、promise 和错误两个方向、类实例抄成普通对象,
  页面经抛出、拒绝和错误名都拿不到世界的对象, `settle` 交给页面启动代码的是页面 realm 的值.
- j8 (for-j8): 没有同一个 isolate 里的第二个 context, 不给 `natives.world`; 清单要隔离世界时 preload 照旧跑在页面的世界里, 打一行警告.
