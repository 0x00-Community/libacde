# realm: 一条页面线程上的几个文档

一个 realm 是一个文档和它的全局: 自己的一套 JS 内建和原型、自己的 `document`、自己的页面胶水. 现在每条页面线程 (web、`acde-frame`、Worker、启动器)
只有一个 realm, 即 `RealmId::MAIN`. 同源的 `<iframe>` 以后作为父页面线程上的第二个 realm (同一个 isolate 里的第二个 context) 跑, 设计见 libacde-next#41.
在那之前, 本篇的机制都在, 但只有 MAIN 一个 realm, 行为和每线程一份状态时一样.

## 接口 (`src/host/realm/`, 引擎无关)

- `RealmId`: 线程内的编号, MAIN 是 0, `open()` 发新的 (从 1 起, 不复用). `current()` 是当前 realm, `enter(id, f)` 在 `f` 期间换成 `id`
  (返回或 panic 时还原). 线程上什么都没进时就是 MAIN.
- `realm_local!`: 写法和 `thread_local!` 一样 (`static X: RefCell<T> = RefCell::new(…);`, 也认 `const { … }`), 每个 realm 一份, 按 `current()` 取.
  用法也一样: `X.with(|x| …)`, `RefCell` 的有 `with_borrow` / `with_borrow_mut` / `set` / `replace` / `take`, `Cell` 的有 `get` / `set`.
  所以把一个线程局部量改成每个 realm 一份, 只改声明.
  - MAIN 的那份就放在线程局部量里, 和原来的 `thread_local!` 同时建、同时随线程析构; 别的 realm 的放在旁边的表里, 第一次取时用初始值建.
  - 线程析构之后再取 MAIN 的值 (别的线程局部量的 `Drop` 里), 拿到的是一份不留下的初始值, 不 panic.
- `close(id)`: 先在那个 realm 里依次跑 `on_close` 登记的收尾函数 (引擎一侧清它的定时器、回调表这类), 再丢掉它在每个 `realm_local!` 里的那份.
  关掉以后再进这个 realm 取值, 拿到的是不留下的初始值. MAIN 关不掉.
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
