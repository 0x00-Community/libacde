# C 接口 (`src/ffi.rs`, `include/acde.h`)

`src/ffi.rs` 是 C 接口, `build.rs` 用 cbindgen (`cbindgen.toml`, 只解析 `src/ffi.rs`) 每次构建重写 `include/acde.h` (进 git, 随 so 发):

- 入口: `acde_start(script, argc, argv, platform)` (script 为 NULL 即 Broker; argv 是 script 之后的参数) / `acde_common(argc, argv, platform, &code)`
  (argv 是整条命令行, 返回是否处理了) / `acde_version(program)` (用 `acde_string_free` 释放) / `acde_api_level()` / `acde_exit(code)`.
  `platform` 为 NULL 即 `Headless`.
- `acde_exit(code)` 同 `acde::exit`: 停掉子进程、挂断终端、存储和日志写盘、写出标准输出, 然后在 Unix 上用 `_exit` 结束, 不跑 C 的 atexit
  (Windows 照旧 `std::process::exit`). 原因: Mesa 的 libEGL 在 atexit 里释放所有 EGLDisplay (`_eglFiniDisplay`), 这时前端别的线程 (如 acdes 的光栅线程)
  可能还在用 wgpu 的 GL 设备, 之后的 `eglMakeCurrent` 回 `BadDisplay`, wgpu-hal 在那里 `unwrap` 而 panic. 要在退出时做的事都写进 `acde::exit`, 不靠 atexit
  和析构.
- `AcdePlatform`: `ctx` + 回调表 (`claim` / `content_type` / `choose_folder` / `open_files` / `save_file` / `release`); 表按值拷进去, `ctx` 归 libacde,
  最后一个引用没了时调 `release(ctx)`; 回调可能在任意线程上来. 没给的回调走 Rust 的缺省 (claim 拒绝, 文件选择器走 portal, 内容类型无).
  选择器返回 `AcdeChoice` (CHOSEN / CANCELLED / FAILED), 路径或错误用 `acde_strings_push` 写进给的 `AcdeStrings`.
- `claim` 收到的 `AcdeRender*` 归 C (`acde_render_free`; `tick` / `pointer` / `scroll_at` / `commit` / `invalidate`), 成功时填 `AcdeWindow`
  (同样 `ctx` + 回调表 + `release`, 没给的回调取 trait 缺省), 失败时把原因 push 进 strings 并返回 false.
- 事件: `pump` 里 C 用 `acde_event_init()` 得到「全部缺省」的 `AcdeEvent` (整数 -1、浮点 NaN、指针 NULL 即没有), 填好后 `acde_events_push`.
  `set_waker` 给的 `AcdeWaker*` 归 C (`acde_waker_wake` / `acde_waker_free`, NULL 即清掉).
- 命令: `send` 收到 `AcdeCommand` (`kind` 决定哪些字段有意义; 指针只在回调期间有效). `OPEN_PANEL` 用 `id`、`token`、`rect`, `flag`、`number`: `flag` 为 true
  时面板独占键盘 (页面 `pin(…, {keyboard: 'exclusive'})`; false 是按需取得键盘), `number` 为 1 时面板是只有用户本人能答的卡片 (`pin(…, {userOnly: true})`), 0 不是. 弹出窗口 (`popup`、`parent`) 还没进 C 接口, C 前端照常按普通面板打开. `READ_CLIPBOARD` 带 `AcdeReply*`, 必须恰好一次
  `acde_reply_send` 或 `acde_reply_free`. 还没进 C 的: 光标 (`RenderHandle::on_cursor`), `FRAME_THEME` 只有 kind, `START_DRAG` 不带拖拽图像, 帧本身 (`RenderHandle::frame`
  是 GPU scene) 拿不到, `Platform::exports` (给启动器的原生表) 只在 Rust 里. 指针锁定不进 C: `AcdeWindow` 没有 `pointer_lock`, 取 trait 缺省 (false),
  页面因此直接以 `NotSupportedError` 拒绝, 不会发出 `PointerLock` (`Outgoing::of` 遇到也丢掉).
- 导出表: rustc 给 cdylib 自己生成导出表 (本 crate 和依赖里所有 `#[no_mangle]` 的 `extern` 函数: Linux 是匿名版本节点 `{ global: …; local: *; };` 的版本脚本,
  macOS 是 `-exported_symbols_list`), `build.rs` 不再另给一份. Linux 只加 `-Wl,--exclude-libs,ALL`, 把来自静态库 (依赖的 rlib、V8) 的符号藏起来,
  所以 `libacde.so` 导出的是本 crate 自己定义的: 19 个 `acde_*` 和 `src/napi` 的 107 个 `napi_*` (aarch64 Debian 上实测, GNU ld 和 lld 逐条相同, 都没有符号版本);
  V8、temporal、diplomat 等依赖的符号不导出. macOS 没有对应的选项, `libacde.dylib` 导出 rustc 的整张表 (约 500 个, 含 temporal、V8 的 C 符号). MSVC 照旧
  写 `acde.def` 只列 `acde_*`.
  以前 Linux 另给一个 `{ global: acde_*; local: *; };` 的版本脚本: lld 把两个匿名节点合并 (rustc 表里点名的 `napi_*` 仍是全局的, 等于没起作用),
  GNU ld (bfd) 不许有第二个匿名节点, 报 `anonymous version tag cannot be combined with other version tags`, aarch64 Linux (默认链接器是系统的 ld) 上
  `libacde.so` 链不出来; x86_64 Linux 从 Rust 1.90 起默认用 rust-lld, 所以没暴露. macOS 另给的 `_acde_*` 表和 rustc 的取并集, 也没起作用.
- Windows 上 N-API 的导出 : 链进 libacde 的可执行文件 (acdev) 要导出 `napi_*` / `node_api_*`, napi-rs 在 MSVC 上总是经 `GetProcAddress`
  从本进程找这些函数 (`napi-sys` 的 `setup`), 找不到就 `LoadLibraryExW failed` 并在启动时 panic. `build.rs` 从 `src/napi/*.rs` 收 `#[napi_sym]` /
  `#[unsafe(no_mangle)]` 的函数和带 `#[napi_sym]` 的宏 (`napi_is!` 等) 列出的名字, 写进 `OUT_DIR/napi.def`, 经 `links = "acde"` 的元数据交给依赖方
  (`DEP_ACDE_NAPI_DEF`); acdev-next 的 `src/build.rs` 拿它加 `/DEF:`, 少了这一步 Windows 运行时启动即崩.
