# 引擎接口: V8 和 j8 共用的原生绑定

原生能力 (`acde:` 模块、DOM、宿主接口) 写成引擎无关的原生函数表, 每个引擎只写一层适配, 把表装到自己的对象上. 接口在 `src/host/binding/`,
不出现任何引擎的类型. 现在 V8 是正式引擎, j8 是实验特性 (见 [j8.md](j8.md)). 迁移是逐个模块做的:
已经在接口上的是 DOM (`src/host/dom/natives.rs`)、`acde:display` (`src/host/capabilities/hardware/display.rs`)、`acde:fs`、文件句柄 (`picker.rs`)、网页存储 (`storage.rs`、`idb.rs`、`caches.rs`)、WebGL (`webgl.rs`)、WebGPU (`webgpu/`)、窗口与 surface (`webnative.rs` 的 `SURFACE`、`IME`) 和启动器的 `sys` (`sys.rs` 的 `SYS`、`UNIX`、`WINDOWS`, `child.rs` 的 `CHILD`, `web.rs` 的 `LEND`、`ADOPT`、`SESSION`, `picker.rs` 的 `PICK`, `backends/` 的 `BACKENDS`; 平台由 `sys::adopt` 存进线程局部量, 原生函数经 `sys::platform()` 取), 其余模块还直接写 V8 回调, 照下面的写法一个个迁. `sys` 上还是 V8 回调的只剩 `spawnWeb`.
  `sys.spawn` 的输出回调是第四个参数 (`spawn(argv, options, onExit, onStdout?)`): 表读 options 时只读数据字段 (`child::Fields`), 不读里面的函数.

## 接口 (`src/host/binding/`)

接口对外公开为 `acde::binding` (宏是 `acde::natives!`, 也可写 `acde::binding::natives!`), 前端 crate 照同样的写法给启动器加原生对象, 见下「前端的原生对象」.

- `natives!` 宏声明一张表: `natives! { pub(crate) NAME: "jsName" => fn rust_name(args) { … } … }`. 每一项是
  `fn(&mut dyn Args) -> Result<Value, Error>`, 表是 `&'static Table` (`[(&str, Native)]`). 同一张表在 V8 和 j8 上都装.
  一项前面可以写属性 (如 `#[cfg(windows)]`), 函数和表里的那一项一起按它取舍, 只在某些平台有的方法不必另开一张表.
- `Args` 读参数, 语义照现有的 V8 写法: `given` (既不是 null 也不是 undefined; 遇到 null 时 `string` 回 "null"、`f64` 回 0,
  要把 null 当成没给的地方先问 `given`)、`is_string`, 以及照旧 `bind::Args` 写法的 `text` / `flag` / `count` / `data` / `given_json` (null 和 undefined 都是 None; `data` 收字符串的 UTF-8 或二进制)、`f64` (转不成数是 NaN)、`u32` (非有限或负数是 0)、`id` (超出范围是 `NONE`)、`bool` (ToBoolean)、
  `string` (undefined 是空串, 别的照 ToString)、`bytes` (ArrayBuffer、类型数组、DataView 的拷贝, 别的是 None)、`strings` (只收字符串数组)、
  `json` (经 JSON.stringify 读成 `serde_json::Value`)、`callback` (函数, 别的是 None)、`is_undefined`、`utf16` (ToString 后的 UTF-16, 保留孤立代理项, 给
  localStorage、IndexedDB、Cache 的名字用)、`input` (整个值读成 `Input` 树: 数组、对象的自有可枚举字段、二进制数据, 深 16 层; 给收结构化参数的模块用).
- `Value` 是返回值: undefined、null、布尔、数、字符串 (`String`, 或保留孤立代理项的 `Utf16`)、二进制 (`Buffer`, 见下「缓冲区」)、数组、对象 (字段按写的顺序; 字段名在编译时已知的用 `Object`, 运行时才知道的用 `Fields`)、
  JSON (`Json`, 由引擎的 JSON.parse 造)、待定结果 (`Later`)、一个装着整张表的对象 (`Natives(表, 常量)`: 新建一个对象, 装上表里的方法和 `Values` 常量). DOM 用到的类型 (`Id`、`Ids`、`Floats`、`render::Metrics` 等) 的转换都写在
  `value.rs` 一处; `Value::from(Input)` 把读进来的整个值原样变回去 (跨引擎转发消息用, `Other` 变成 undefined). `Value::json_or_undefined` 把 `null` 变成 undefined.
- `Error`: 种类 (`Error` / `TypeError` / `RangeError`) 加消息; 带 `code` (和可选的 `status`) 时是 `acde:` 模块约定的失败对象 (`Error` 带 `status`、`code` 字段,
  字段由 `Error::fields` 一处给出, V8 的 `error_value` (也是 `offload::failure` 的实现) 和 j8 的 `throw` 都照它加在错误对象上). `Error::reply` 把后台返回的错误串照旧规则解析 (`{"code", "message"}` 的 JSON 就取出来, 否则 `GenericFailure`).
- `Later` (待定结果): 原生函数返回 `Value::Later(Later::new("线程名", || …))`, 引擎在名为该线程的线程上跑这个闭包, 页面拿到一个 promise,
  闭包返回 `Ok` 时兑现、`Err` 时以对应的错误拒绝. 只能作为整个返回值, 嵌在数组或对象里的会被丢掉 (记一行 warn).
  要在指定的线程上跑 (比如 `acde:fs` 的有序改动队列和读线程池) 时用 `Later::on(executor, || …)`: `executor` 是实现了 `Executor` (`submit(job) -> bool`)
  的对象, `offload::Queue` (一条线程、按提交顺序) 和 `offload::Pool` (几条线程共用) 都实现了它; `submit` 回 false (线程没了) 时调用以错误结束.
  后台算完还要在页面线程上做一步 (放进线程局部的 `STATE`、建只能在页面线程上建的对象、页面已关时补一个收尾命令) 时用
  `Later::then(runner, work, finish)`: `work` 在 `runner` (`Runner::Thread("线程名")` 或 `Runner::On(executor)`) 上返回一个能跨线程的中间结果,
  `finish` 在页面线程上、落定 promise 之前把它变成 `Result<Value, Error>`; `work` 出错时不跑 `finish`. 页面在这之前没了, `finish` 随任务一起丢掉不跑.
  结果由别处的回调给出 (wgpu 的 map 完成、适配器就绪、GPU 提交完成) 时用 `let (later, settle) = Later::deferred()`: 返回 `Value::Later(later)`,
  把 `settle` (能跨线程) 交给那个回调, 在任意线程上调 `settle.ok(value)` / `settle.fail(error)` / `settle.then(|| …)` (`then` 的闭包在页面线程上跑).
  `settle` 没落定就被丢掉时 promise 以错误结束; 先落定、后交给引擎也行.
- `Callback`: `args.callback(i)` 拿到的回调可以交给别的线程; `call(args)` 把调用排进页面的事件循环, 返回页面是否还在 (页面没了是 false,
  监听方据此退订). `alive()` 不调用回调, 只报告页面还在不在 (V8 看页面的事件循环还在不在, 与发送端还连着同义; j8 看任务队列有没有关闭),
  供后台在没有东西要送时判断要不要继续.
  `call_then(args, after)` 在 JS 回调返回之后 (页面线程上) 再跑 `after`, 用来做背压: 后台等 `after` 发回信号才送下一件
  (`acde.backend` 的流式响应就靠它). `call_with(make, after)` 的 `make` 在页面线程上、送达之前跑, 能看线程局部的状态再决定送不送、送什么:
  回 `None` 就不调 JS 函数 (比如 abort 之后迟到的事件), `after` 照样跑. 页面没了时两个闭包都不跑, 随任务一起丢掉 (等 `after` 的一方看到发送端断开).
  回调对应的 JS 函数在页面线程的登记表里. `Callback` 的最后一个克隆被丢掉时, 往页面的事件循环投一件「删掉这一项」的事 (排在之前投的调用后面,
  所以已经排队的调用照样送到), 所以后台丢掉回调 (比如请求结束后 `FetchClient` 丢掉 `Deliver`、取消监听) 时 JS 函数随之释放;
  页面结束时剩下的随 `binding::v8::clear()` 一起清掉. JS 函数总是在页面线程上释放.
- 原生函数里不碰引擎, 也不碰 JS 值; 要页面线程上的状态 (文档、各模块的 `STATE`) 时, 属于一个文档的用 `realm_local!`, 整个 web 共用的用线程局部量
  (分法和进出 realm 的规则见 [../realms.md](../realms.md)). 原生函数、`Callback`、`Post`、`Later` 的落定都在出生的 realm 里跑
  (j8 的页面只有 `MAIN` 一个 realm, 见 [j8.md](j8.md)「j8 的缺口」).

- `Post` (页面线程投递口): `args.post()` 在同步调用里拿到, 可以克隆、交给别的线程; `post(|| …)` 把一段不调 JS 的 Rust 代码排到页面线程上跑
  (比如 GPU 提交完成后回页面线程更新 DOM 的画布), 返回页面是否还在. V8 走事件循环的发送端, j8 走任务队列 (和 `Callback` 同一个队列, 先后照投的顺序).
  要调 JS 函数的用 `Callback` (`call_with` 的 `make` 同样在页面线程上跑, 可以先改状态再给参数).
- `Hold` (撑住事件循环): `args.hold()` 在同步调用里拿到, 能跨线程; 拿着时这个运行时的事件循环不会因为「没事可做」而结束, 丢掉 (任意线程上) 时放开.
  给子进程这类「外面还有事没完」的情况用 (启动器的 `spawn`、Windows 的 `spawnBackend`: 起进程时 `hold`, 退出回调之后丢掉). V8 上是 `rt::Loop::keep_alive`
  的计数, 丢掉时经事件循环投一件把计数减一的事; j8 上是在事件循环上挂一个算引用的异步作业 (`tasks::hold`), 放开时落定; 只对空了就结束的启动器起作用, 页面的寿命靠显式关队列.
- `args.exit(code)`: 结束这个运行时, 原生函数返回后 JS 不再往下跑 (启动器的 `sys.exit`). V8 上记下退出码 (`rt::Loop::exit`) 再
  `terminate_execution`; j8 上请求终止 (`Scope::stop`), 退出码记进任务队列并关掉队列, 适配层在原生函数返回后见到终止请求就交出 `Error::Terminated`, JS 不再往下跑 (和 V8 一样, `process.exit` 之后的语句不执行), 运行时随之结束, 启动器取 `tasks::exit_code()` 作进程的退出码.
- 常量 (原生对象上的数据属性, 比如 `natives.audio` 的 `sampleRate`、`videoTypes`): 模块给一个返回 `Values` (`Vec<(&str, Value)>`) 的函数,
  V8 的 `install` 在装表之后调 `binding::v8::set_values(scope, object, values)`, j8 的授予里调 `dom::set_values(a, object, values)`. 值在装的时候算一次.

## 缓冲区 (`src/host/binding/buffer.rs`, 不拷贝的交接)

- 借用 JS 的数据: `args.with_bytes(i, f)` 把 ArrayBuffer、类型数组或 DataView 的那段内存借给 `f`, `args.with_bytes_mut(i, f)` 借成可写的
  (给 readPixels、getBufferSubData 这类往页面给的数组里写的方法). 只在这次同步调用里有效, 不能留到以后或带到别的线程; 要带走用 `bytes` (拷贝) 或 `take`.
  `&mut dyn Args` 上的 `read` / `write` / `read_elements::<f32>` 是方便写法, `read_elements` 在对齐时直接把字节当成元素, 不对齐才拷一份.
- 拿走 JS 的数据: `args.take(i)` 只收没共享的 ArrayBuffer, 把它的内存交给 Rust (`Store`), 页面上的 ArrayBuffer 随之 detach (规范要求 detach 的地方用,
  比如 decodeAudioData 的输入). 拿到的 `Store` 用 `as_slice()` (或 `AsRef<[u8]>`) 当字节读, 可以带到别的线程; 读外部内存的 unsafe 只在 `buffer.rs` 一处.
  `args.detach(i)` 只 detach 不要内容.
- 交给 JS: 返回 `Value::Buffer(Buffer { store, view })`. `Store::Owned(Vec<u8>)` 直接成为 ArrayBuffer 的内存; `Store::from_owner(x)` 收任何
  `AsMut<[u8]> + Send` 的东西 (`Buffer::elements(Vec<f32>)` 就是这样不拷贝地交出浮点数组); `unsafe Store::from_raw(ptr, len, owner)` 给别处管着的内存
  (比如 WebGPU 映射出来的那段), 页面的 ArrayBuffer 活着时 `owner` 不放. `view` 决定页面拿到的是 ArrayBuffer 本身还是 Uint8 / Int32 / Uint32 /
  Float32 / Float64 数组 (整段). 内存最后由引擎在任意线程上随 `owner` 一起释放.
- 用 `from_raw` 交出去的内存, 在它失效之前 (比如 unmap) 必须先把页面上的 ArrayBuffer `detach` 掉; 这是调用方的责任, 接口不替它记.
- 没有的: SharedArrayBuffer 和跨线程长期共享的内存.

## 引擎适配

- V8 (`src/host/binding/v8.rs`, 特性 `engine-v8`): `install(scope, object, table)` 给每一项建一个函数, 函数的 data 是「realm << 32 | 表号 << 16 | 下标」(一个 Number), 一个公共的回调按它进那个 realm、找到原生函数;
  `add(scope, target, name, table)` 建对象装表并挂到 `target` 上.
  `set_result` 把结果交回: `Later` 走 `crate::host::offload` (每次一条线程, 照旧), 其余经 `to_v8` 转换; 错误按种类抛出. `error_value` 造错误对象.
- j8 (`src/host/j8web/dom.rs`): 一个公共的原生函数 `dispatch`, 按表项 `bind` 出带「表号 << 16 | 下标」的函数, 用普通赋值装上 (所以方法可枚举,
  和 V8 一致). `Later` 用 `Glue::spawn` 加一条线程跑闭包; `callback` 经页面的任务队列 (见 [j8.md](j8.md)「任务队列」).
- DOM 没有引擎专有的原生函数. 引擎专有的只有建文档时交给 `open_document` 的唤醒回调 (往本引擎的事件循环投任务, 请求出帧; V8 是 `dom/v8.rs` 的 `frame_waker`, j8 是 `tasks.rs` 的 `frame_waker`). 外链资源的加载是共用表 `LOADER` (`src/host/dom`):
  `setLoader` 存一个 `Callback`, 文档的 `Loader` (`dom::loader()`, 两个引擎建文档时都用它) 在渲染线程上经它的 `call_with` 回到页面线程登记这次加载并调页面的加载函数, 页面取完调 `loaded`.
- Node-API 不经这层接口: V8 上是 `src/napi`, j8 上是 j8napi, 见 [j8.md](j8.md)「Node-API」.

## 迁一个模块

1. 把模块的 V8 回调改写成一张 `natives!` 表: 参数用 `args.*`, 返回 `Value` 或能转成 `Value` 的类型; 异步的返回 `Later`; 收回调的用 `args.callback`.
2. 模块只留表和一个引擎无关的 `adopt(...)` (授予的对象、`realm_local!` 或线程局部的 `STATE`), 原来存 `v8::Global` 的登记表去掉 (样板: `capabilities/hardware/display.rs`).
   两个引擎各加一段装它: V8 在 `src/host/web/v8.rs` 的 `Grants::install` 里 `adopt` 后 `add(scope, natives, "名字", TABLE)`;
   j8 在 `src/host/j8web/grants.rs` 的 `install` 里 `adopt` 后 `add(a, natives, "名字", TABLE)`, 名字相同; 模块的 `clear()` 加进 j8 那边的 `clear`.
3. 行为不变: 错误的种类和消息、`null` 和 undefined、返回的类型数组种类、对象字段的顺序都照原样. 对照原来的回调逐条核对.
4. 每个模块一个提交. 模块之间不共享文件, 可以并行.

## 还没定的 (由后续的工作项接)

- WebAssembly (#9): 属于引擎本身, 不经这层接口.
- 存 JS 值的原生对象 (类实例、弱回调) 和结构化克隆: 迁到用得着的模块时再加, 先在这里写定形状.

## 前端的原生对象 (`Platform::exports`)

- 前端 (acdev-next 等) 实现 `Platform::exports() -> Values`, 返回要放到启动器 `natives.native` 上的具名值, 启动器在内置模块的导出对象上逐个设上.
  原生方法写成 `natives!` 表 (`acde::natives!`), 用 `Value::Natives(表, 常量)` 做成对象; 一个方法要返回一组方法时 (比如 `Shell.broker()` 返回窗口宿主) 也返回 `Value::Natives`.
  表里的函数不带每个对象各自的数据, 状态放在启动器线程的线程局部量里. 后台线程回 JS 用 `args.callback(i)` 拿到的 `Callback`, 耗时的事返回 `Value::Later`.
- 宿主事件转成值用 `acde::event_value(event)` (和页面拿到的事件对象同一份字段).
