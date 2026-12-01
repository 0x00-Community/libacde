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

