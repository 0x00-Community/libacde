# 文件 (`acde:fs`)

页面的 `acde:fs` 是 src/host `capabilities/fs.rs` 绑的 `natives.fs`, 实现在 runtime `fs/` (`Workspace` → `WorkspaceFs`), 类型 acde-api `AcdeFs`.
第一个参数是 root (`roots()` 里某项的 `id`; 下面按路径的根 `id` 就是 `path`), 第二个是相对路径: 绝对路径、`..` 出 root、经符号链接出 root 都拒绝 (见下「在 root 之下打开」),
root 本身不能替换或删. Finder 的根: 桌面文件夹、下载 (`XDG_DOWNLOAD_DIR` 或 `~/Downloads`, 存在时)、`~/agentos-work` (存在时), 按路径的根
不含借出的文件夹. 根列表每个 web 缓存 (runtime `fs/access/cache.rs` `RootCache`, 存在 `Workspace` 上): `roots()` 每次重建并刷新缓存; 别的调用用缓存,
借出变了 (任何应用的借出或收回, `Shared::changes`) 或超过 2 秒就重建; 调用点名的根 (`FsCall::targets`) 在缓存里找不到时, 先重建再执行;
只读调用 (`FsCall::reads`) 失败后, 若缓存里的根不见了或重建结果不同, 用新列表重试一次; 写操作进了文件系统后失败不重试 (避免 copy / rename / delete 执行两次), 所以根文件夹刚被删时的写操作在缓存过期 (2 秒) 前直接报错.
列表内容和顺序与不缓存时一致, 只省掉每次调用都查环境变量、建桌面 / 私有文件夹、对每个根 `is_dir`. Windows 上隐藏和系统属性的文件按隐藏文件算. 运行时不记 Finder 看到哪里 (`state()` / `place()` 已移除, 由文件管理器自己记).

**应用的根** (runtime `fs/access/files.rs` `Files`, Broker `broker/access/files.ts` `FileAccess`): 所有应用 (系统应用也是) 的 root 是不透明的标识, 不是路径:
`private` (本应用的私有数据文件夹 `$XDG_DATA_HOME/acde/files/<应用 id>`, 没设时 `$HOME/.local/share/...`, 第一次用时建), 公共位置名 (SDK `SHARED_PLACES`:
`desktop`、`documents`、`downloads`、`music`、`pictures`、`videos`, 按 XDG 用户目录 `XDG_<名>_DIR` / `user-dirs.dirs`; Windows 没设时用对应的已知文件夹
`SHGetKnownFolderPath`, `path.rs` `known_folder`; 取哪个文件夹在 `fs/workspace/userdirs.rs`, 测试里用 `ACDE_TEST_KNOWN_<名>` 代替已知文件夹;
位置名与变量名的对照、`~/.config/user-dirs.dirs` 的读法和 `$HOME` 的展开只在本仓库的 `acde-dirs` (`dirs/`, 只用标准库) 一份, acdes 的管家与会话也用它), 用户选的文件夹是借出的根, 按借出名 (`work`、`work-2`…) 当 root. `fs: true` 只给 `private` 和借给它的文件夹;
公共位置要在 `fs.roots` 里点名 (校验器: 不是这六个名字就是错误, `agentos-work` 不算;
末段是位置名的路径如 `~/Downloads` 提示改写位置名, 别的提示用户选的文件夹) 并经批准 (见 `docs/agents/runtime/webs.md`「批准」). `roots()` 回
`{id, label, source: 'private' | 'place' | 'lent' | 'removable', mode, reason, exists, place?}`, 只有点名了公共位置的系统应用另带 `path`; 别的应用拿不到绝对路径,
`locate` / `openPath` 报 403 `EACCES`. 没批准或撤销了的位置: web 侧 (`FileAccess.guard`, 经 `Permits`)
把它从 `roots()` 里去掉, 以它为 root 的调用 reject 403 `denied` (`AcdePermissionError`). `fs.revoke(name)` 收回借给自己的文件夹 (经页面调用 `unlend` 到启动器: 会话里调管家 `fs.unlend({name})`, 再从本进程去掉并发 `fsroots {removed}`;
宿主窗口里直接去掉, 不是借出的名字回 400 `EINVAL`). libacde 不再记任何按路径的授权 (原 `fs/access/grants.rs` 与 `permissions.json` 里的文件夹已删), 记住选过的文件夹由管家负责. Broker 交给 web 的授权是
`fs: {places, paths}` (src/host `web.rs` → `Workspace::files`). 下面按路径的根只给桌面页面.

**临时借出的根** (名字 `lent`; 传目录描述符, 路径不出管家): 管家可给应用的某一次拉起借出文件夹.
- 借出条目: `{name, label, kind: 'directory' | 'file', writable, fd}`, `fd` 是同一帧 `fds` 里的下标.
  描述符由管家打开 (文件夹 `O_PATH | O_DIRECTORY | O_CLOEXEC`), 经管家通道 `SCM_RIGHTS` 附在帧上.
- JS 见不到描述符号: 应用进程里的管家客户端 (acdes `crates/manager/src/client.rs`) 收到帧上的描述符, 交给 `acde::runtime::hand_fds`
  (`fs/access/handed.rs`, 由 acdes 的 main.rs 经 `acde_manager::client::hand_fds_with` 登记) 收进进程内的登记表, 换回随机令牌 (uuid 字符串);
  JS 拿到的 `fds` 是这些令牌 (`string[]`). 令牌只出现在启动器的 JS 里: 管家客户端只装在启动器 isolate 的 natives 上,
  页面 isolate 收不到管家帧. 收令牌的 `sys.adoptLent` (连同 `sys.pickFolder`、`sys.pickFiles`、`sys.pickSave`、`sys.unlendRoot`) 也只装在启动器的 `sys` 上 (src/host `sys/mod.rs` 的 `launcher`),
  页面 isolate 的 `sys` (`sys::object`) 没有这几个方法. 登记表里放了 60 秒还没人领的描述符, 在下一次 `hand_fds` 时关掉并记一行 warn.
- 拉起时: welcome 的 `lent` + `fds`, 启动器在起页面线程前交给 `sys.adoptLent(应用编号, lent, fds)`.
- 运行中: 管家推 `{type: 'lend', ...条目, fds}`, 启动器收下后给页面发 `fsroots {added}`; 带借出的打开请求是 `{type: 'request', request, lent, fds}`,
  启动器收下再把请求交给页面 (`window.request`), 请求里补 `root: <第一个收下的文件夹 name>`.
- openPath 交来的文件: 请求是 `{kind: 'open-file', file: <label>, entry: {name}}`, 条目在同一帧的 `lent` 里 (未运行的应用在 welcome 的 `lent` 里).
  启动器收下后按 `entry.name` 找到条目, 把 `entry` 换成 `{name, kind, label, writable}` 交给页面 (`main.ts` `#entered`), 找不到就去掉 `entry`;
  页面 (`remote.ts` `#received`) 按名字造句柄 (`PageCalls.lent`: 文件键 `lent-file:<name>`, 文件夹键 `lent:<name>`).
- `sys.adoptLent` (src/host `web.rs`, 只在 unix 上有) 先按 `fds` 里的令牌从登记表取走这一帧的全部描述符 (不认识的令牌得不到描述符),
  再把 `kind: 'directory'` 的条目登记成借出的根 (`LentRoot::from_fd`, 句柄是 `cap_std::fs::Dir`), `kind: 'file'` 的登记成借出的文件
  (`LentFile::from_fd`, 见「打开和保存文件」), 回 `{folders, files}` (登记上的 `name`); 没被条目用到的、登记被拒的描述符随即关掉.
- 登记的根放在进程内 (`fs/mod.rs` 的 `Shared.lent`, 按应用编号), 同一应用同名的后来的替换先前的, 进程结束就没了, 不记进批准.
  `roots()` 里排在私有文件夹和公共位置之后: `{id: name, label, source: 'lent', mode}`, `label` 为空时用 `name`; `writable` 为假时 `mode: 'read_only'`,
  写入一律 403 `EACCES` (由 libacde 守, 描述符本身不限读写). 按 `name` 当 root 用.
  根直接带着这个句柄 (`FinderRoot::holding`, `FinderRoot.held`), 没有路径: 不出现在 `path` 里, `locate` 不在它下面找, `openPath` 拒绝 (`EINVAL`),
  也不参与按路径的交出核对 (`Finder.admit`); 查根自身的 `stat` 名字取 `label`.
  `name` 不能是 `private`、公共位置名或 `folder-`、`removable-` 开头, 不合的拒绝 (`LentRoot::checked`).
- 收回: 应用自己 `fs.revoke(name)` (见上), 或桌面经管家 `fs.unlend({app, name})` (列出用 `fs.lent({app?})` → `[{name, label, writable}]`; 只有桌面能带 app,
  应用带了回 403; 旧的 `apps.unlend(dir)` 管家只留一个版本过渡). 管家对借过的其他进程推 `{type: 'unlend', name}` (应用自己收回时不给发起的进程推);
  启动器经 `sys.unlendRoot(应用编号, name)` 从 `Shared.lent` 去掉 (`Workspace::unlend`), 之后 `roots()` 不再列它, 拿它当 root 的调用按不是自己的根拒绝;
  去掉了就给页面发 `acde:fs` 的 `roots` 事件 `{removed: [name]}`, 页面据此重新取 `roots()`. 宿主上没有管家, 没有这条路.
- 桌面经 `acde:apps` 的 `open(app, request, {root: {name, dir, label?}})` 请管家借出 (SDK `OpenWindowOptions.root`, 只给桌面用), 管家决定给不给;
  `dir` 只到管家为止, 管家打开后按上面的帧交给应用.

**U 盘的根** (用户同意按推荐路线做, 来源名 `removable`; runtime `fs/removable.rs`): 已挂载的 U 盘和移动硬盘自动成为根, 卸载或拔掉时自动去掉.
- 哪些挂载算: `/proc/self/mountinfo` 里挂载点正好在 `/run/media/$USER/` 或 `/media/$USER/` 下一层 (UDisks2 给用户挂可移动盘的位置), 且来源是 `/dev/` 下的块设备;
  `/mnt`、`/home` 这类别处的手动挂载、更深一层的挂载、网络和 FUSE 挂载都不算.
- 根的样子: `{id: 'removable-<卷 UUID>', label, source: 'removable', mode, reason, exists, drive}`, 系统视图和带 `paths` 的应用另带 `path` (挂载路径).
  - `id` 用卷 UUID (`/dev/disk/by-uuid`, 和 `acde:devices` 的 `device` 同源), 同一个盘拔插后不变; 没有 UUID 时用 `removable-<设备名>`, 不保证稳定.
    不用设备名做 id: 设备名 (如 `sdb1`) 拔插后可能变成 `sdc1`.
  - `drive` 是设备名, 等于 `acde:devices` 里那块盘的 `id`, 用来对上设备列表和推出; `label` 是卷标 (`/dev/disk/by-label`), 没有卷标时用设备名
    (`acde:devices` 没有卷标时退到型号, 两边可能不同, 对盘用 `drive`).
  - `mode` 按挂载选项: 带 `ro` 是 `read_only`, 否则 `writable`; 挂载点没了是 `unavailable`.
- 谁能看到: 系统视图 (`grants.fs === true`, 如桌面) 总列出; 应用要在 `fs.roots` 里点名 `removable` (`"fs": {"roots": [..., "removable"]}`,
  SDK `FS_ROOTS` / `FsRootName`), 和公共位置一样经批准 (`fs.removable`), 管家原样放进 `grants.fs.places`, `Files` 认到它才列 U 盘的根.
  没批准或撤销时 `FileAccess.guard` 把 `source: 'removable'` 的根去掉, 对 `removable-*` 根的调用按 `fs.removable` 拒绝. 借出的根不能用 `removable-` 开头的名字.
  按路径列表授权的旧形式 (`grants.fs` 是数组) 不认 `removable`, 只看路径.
- 系统视图里按路径和按 `id` 都能当 root 用 (`Shared::root_in`).
- 事件: 声明了的进程 (`fs: true` 或 places 含 `removable`) 起页面时, 启动器调 `sys.watchRemovable(回调)` (`src/host/web.rs`, 一个进程只起一个线程 `acde-mounts`):
  线程对 `/proc/self/mountinfo` 等 `POLLPRI` (内核在挂载表变化时通知), 醒来后重算 U 盘根的 id, 变了就把新列表交给回调;
  启动器和上次比较, 给页面发 `{type: 'fsroots', added, removed}`, 页面发出 `acde:fs` 的 `roots` 事件 `{added?, removed}` (`added` 只在有新盘时带).
  不经管家, 也不订 UDisks2 的 D-Bus 信号. 只在 Linux 上有; 别的平台 `roots()` 不列 U 盘.

**拖放和打开请求的句柄**: 用户交给应用的文件和文件夹是标准的 `FileSystemHandle`, 页面拿不到路径.
- 系统拖放: `dnddrop` 带 `files` 时 (acde-host `dnd.ts` `DragDrop`), 放下的文件和文件夹先借给这个应用, 再派发 `drop` (放下因此是异步的, 目标和坐标先记下):
  - 会话: 页面取 data 里的 `text/uri-list` 原串 (acdes `crates/window` 保留它), 经页面调用 `dropped({uris})` 到启动器 (`app/lending.ts` `dropped`),
    启动器调管家 `fs.dropped({uris})`, 管家和合成器报的放下核对后回 `{files: Lent[]}` + `fds` (文件只读, 文件夹 `O_PATH`), 交 `sys.adoptLent`, 文件夹另发 `fsroots {added}`.
  - 宿主窗口: 没有 `text/uri-list` (acdev hostwin 只给 `files`), 页面调 `natives.picker.dropped()` (src/host `picker.rs`): 只认 Rust 在 `webnative.rs` `pump`
    里记下的这个页面最近一次 `dnddrop` 的 `files` (5 秒内, 取一次就清), 页面报的路径一概不收; 当场只读打开 (`PickedFolders::lend_dropped`, 和 dev 通道 `open {path}` 共用 `picked.rs` `lend_path`) 并登记给本应用.
  - 两种都回 `{name, label, kind, writable: false}`, 页面按名字造句柄 (`PageCalls.lent`), `text/uri-list` 和 `text/plain` 不进页面的 `DataTransfer`.
  不超过 64 MiB 的普通文件进 `dataTransfer.files` (内容经 `natives.picker` 读进来),
  每个文件和文件夹在 `items` 里是 `kind: 'file'` 的一项, `getAsFileSystemHandle()` 给只读句柄 (`createWritable` / 新建 / 删除是 `NotAllowedError`,
  `queryPermission({mode: 'readwrite'})` 是 `prompt`). 和 Chromium 不同: 文件夹和超过 64 MiB 的文件不在 `files` 里, 那一项的 `getAsFile()` 是 null, 只能用句柄.
  页面自己的 `DataTransfer` 和页面发起的拖动 (没有 `files`) 的项没有句柄, `text/uri-list` 里的 `file:` 也不再变成 `File`.
  `dataTransfer.items` 同浏览器按下标取 (`items[i]`, 活的, 越界是 `undefined`, 同一项每次是同一个对象), 也能迭代; 下标经 acde-dom `events.ts` 的代理.
  `items.clear()` 同规范移除全部项 (字符串、文件和句柄项), `clearData()` 只清字符串. 没有拖放数据存储的只读 / 受保护模式, 页面拿到的列表一律可写.
- 交给系统的文件 (拖出宿主窗口、复制给访达; 宿主一侧见 acdev-next `docs/agents/hostwin.md`「拖出」「剪贴板」): 页面发起的拖动和复制只把**本页本来就读得到**的东西交出去,
  在 Rust 里核对后打开成 `runtime::Outgoing` (`fs/outgoing.rs`: 打开的文件、目录句柄或页面给的字节; 交给前端的只有它, 没有页面给的路径). 来源两种:
  - 页面的 `File` 项 (dragstart 的 `dataTransfer.items.add(file)`、copy 事件的 `clipboardData.items.add(file)`; 页面胶水经 acde-dom `handles.outgoing` 取):
    带句柄的项和从句柄 `getFile()` 来的大文件 (`RangedSource.origin`) 交句柄键, 由本 web 的 `PickedFolders::export` 在它的借出里找 (别的应用的、没借的回 403);
    内存里的 `File` 交字节 (名字只留一段: `/`、`\`、控制字符换成 `_`, 空、`.`、`..` 是 `file`). 只在文件夹句柄里的项也交 (目录).
  - 拖动数据或写剪贴板的 `text/uri-list` 里的 `file:` 网址: 只对能按路径调 `acde:fs` 的 web (桌面页、声明了公共位置的系统应用) 有用:
    `FsCall::Export {path}` 照 `locate` 找到本 web 允许的根和相对路径, 再在根下打开 (`beneath`, 最后一段是链接不交, 中间经链接出了根的 cap-std 拒绝);
    根外、清单没给的位置、不认的都不交 (日志一行 `... is not given out`). `text/uri-list` 本身照旧留在数据里 (宿主窗口内部的拖放和会话的剪贴板照用).
  `Outgoing::write_to(目标)` 新建 (已有同名报错) 并写入: 文件按位置读 (同一份可写多次), 目录先查一遍有没有链接 (有就不写), 再照 `copy` 的 `tree` 复制,
  失败时删掉写了一半的; 来源带隔离标记 (macOS `com.apple.quarantine`, 下载来的文件) 的, 写出的文件和目录照抄 (`beneath::keep_quarantine`,
  `fs.copy` 和 `copy_into` 也一样, 和访达复制一致), 没有的不加; 页面给的字节 (`made_by_page()`) 由前端加隔离 (见 acdev-next hostwin「拖出」).
  `location()` 是来源在磁盘上的真实路径 (macOS `F_GETPATH`, Linux `/proc/self/fd`), 字节没有.
  前端经 `platform::Window` 的 `start_drag_with_files` / `set_clipboard_with_files` 收它们; 这两个和 `clipboard_files` 有默认实现 (丢掉文件、照旧发
  `SurfaceCommand::StartDrag` / `SetClipboard`, 只有文件、没有数据或条目时什么都不发, 和以前一样; `clipboard_files` 没有文件), 所以 `SurfaceCommand` 的形状不变, acdes 和 C 接口不用跟着改.
- 系统剪贴板上的文件 (粘贴): 页面胶水在 paste 事件派发前调 `natives.picker.pasted()`, 和拖放一样借出并放进 `clipboardData` (`File` 和只读句柄,
  见上). 路径由 Rust 自己向前端要 (`Window::clipboard_files`), 页面给不了; 而且只在这个 web 5 秒内收到过 `keydown` / `pointerdown` 时才借 (`picker.rs`
  `note_input`, 和拖放的 `note_drop` 同在 `pump` 里记), 否则回空. 前端不给 (会话、Windows) 时没有文件, 只有文字和图片照旧.
- `File.type`: 拖放的 `File`、句柄的 `getFile()`、`<input type=file>` 和 `showOpenFilePicker` 的文件都按名字取类型, 和选应用用的同一套
  (`mimedb.ts` `FileTypes.byName`: Windows 是扩展名登记的 `Content Type`, 别处是 shared-mime-info 的 globs; 见 `docs/agents/web/default-apps.md`「默认应用」的「文件的类型」),
  acde-host `PageCalls` 把它设成 acde-dom 的 `env.fileType`. 系统不知道的是空字符串, 同浏览器. 不按内容猜 (浏览器也只看名字).
- 打开请求: 接收方的 `request` 带内部的 `entry: {name, kind, label, writable}` (见上「openPath 交来的文件」), 接收方的 web (`remote.ts`
  `WindowSelf`) 把它换成 `handle` 再交给页面, `entry` 不进页面. 来源可写 (`mode` 有属主写位; Windows 只读属性) 时句柄可写. `FileAccess.view` 是 `handle` 的
  应用 (第三方应用, 和只有 `fs: true` 的系统应用) 只拿 `{kind, handle, file?}`; 点名了公共位置的系统应用和没有 `fs` 的系统应用拿 `url` 加 `handle`;
  按路径的 `{root, path, file}` 加 `handle` 只给桌面页面.
- 选择器: `showOpenFilePicker` 的文件先是只读句柄 (`queryPermission({mode: 'readwrite'})` 是 `prompt`), 要写时页面在用户手势里调
  `requestPermission({mode: 'readwrite'})` 问用户 (见下「打开的文件要写」); `showSaveFilePicker` 可写; `showDirectoryPicker` 照 `mode`.
- 打开的文件要写 (照 File System Access 与 Chromium): 只有文件句柄、只有 `prompt` 时才问; 没有暂时激活 (`activation.ts`, 5 s) 抛 `SecurityError`
  (`User activation is required to request permissions.`, 同 Chromium); 问的是 `env.files.permit` → 页面调用 `permit {name, file}` → 启动器
  `PageCalls` 拼问句、说明和两个按钮 (`HostStrings.writeFile` / `writeFileDetail` / `allow` / `deny`, 带应用名和文件名) → `Lending.permit` → `sys.permitWrite(应用编号, 名字, 问句, 说明, 按钮)`
  (src/host `picker.rs`). 原生一侧: 借出的文件已经可写回 true; 打开时没能以读写打开 (只读文件、只读卷) 回 false, 不问; 否则在 `acde-picker` 线程上调
  `Platform::message_box` (`question`, 问句作 `message`, 说明作 `detail`, 按钮 [允许, 不允许], 默认和取消都是「不允许」; 默认实现回 `None`), 回第 0 个按钮才 `LentFile::grant`, 之后同一个借出条目 (所有克隆共用 `Held`) 可写, 页面句柄变成 `readwrite`,
  `requestPermission` 回 `granted`; 拒绝、关掉、没有对话框都回 `denied` (下次再按仍会再问, 不记). 授权只到这次运行结束, 不写 `permissions.json`:
  它是对一个文件的一次授权, 和清单能力的批准不同. 宿主的消息框和别的 `sys.messageBox` 一样: dev 通道的 `choose {button: 0}` (允许) / `{button: 1}` (不允许) 事先给答复, 没有消息框回 `None` = 拒绝. 选这种做法的原因: 打开面板里选一个文件只表示要读它
  (同浏览器), 写回原文件会覆盖用户的数据, 所以另问一次, 而且只在用户手势里问; 不给 `showOpenFilePicker` 加非标准的 `mode`.
  会话里 (有管家) `Lending.permit` 直接回 false: 管家给的打开描述符只读、没有路径, 要管家另加 `fs.permit` (重新以读写打开并交来, 外加所在文件夹的描述符, 才能原子替换), 还没有.
- 句柄怎么登记: 选中的、拖进来的、交来的文件和文件夹都是借出的条目 (键 `lent-file:<name>` / `lent:<name>`), 读写一律经 `natives.picker` 到这个 web 的
  `PickedFolders`, 不出这个文件夹、不跟随链接; 页面不再有按路径的文件句柄 (`picker.adopt`、`picker.allowFile` 已删; `PickedFolders::add` 只留给 Rust 内部的私有文件夹 `opfs`). acde-dom 经 `WebInternals.handles` (`of` / `picked` /
  `transfer`) 造句柄、认句柄、往 `DataTransfer` 里放; 页面自己 `new FileSystemFileHandle(...)` 造不出能读的句柄 (`PageCalls` 只认登记过的路径).
- 同一个条目 (`isSameEntry`): 每次选、拖、交都借出新名字, 同一个文件因此可能有好几个键 (`lent-file:file`、`lent-file:file-2`、`lent:work/a.psd`),
  所以键相同只是充分条件. 两个句柄种类不同回 false, 键相同回 true; 否则 acde-dom 问 `env.files.same(a, b, kind)` → acde-host `PageCalls`
  (两个键都得是这个页面登记过的、落在同一个 `natives.picker` 上, 否则 false) → `natives.picker.same(a, b, kind)` (src/host `picker.rs`) →
  `PickedFolders::same`: 两边各取宿主上的身份再比较. 借出的文件取它拿着的描述符的 `(dev, ino)` (Windows 是卷序列号和文件索引, `save::identity`),
  借出文件夹里的条目和私有文件夹按路径在根下打开 (不跟随最后一级链接, 和读写同一套 `beneath`) 再取, 文件夹取目录句柄的. 键不属于这个应用
  (403)、条目不在了、种类不对都是失败, 页面得到 false. 只回真假, 编号不进 JS, 也只能问这个应用已经拿着的两个条目.
  这样定的语义: 两个句柄是同一个条目, 当且仅当此刻经它们读写会落在宿主上同一个文件或文件夹. 因此同一路径选两次、符号链接和它的目标、硬链接、
  大小写不敏感的卷上只差大小写的名字、`/var` 和 `/private/var`、带 `.` / `..` 的路径、拖进来的和选中的、借出文件夹里的和单独借出的, 都是同一个条目;
  另一个文件内容相同、不同卷、文件被别的程序改名替换或删了重建 (句柄拿着的还是旧文件, 读到的也是旧内容) 都不是. 句柄自己保存时原子替换会换进新文件的
  描述符 (`LentFile::commit`), 所以它仍和这个路径重新选出的句柄相同, 而在它保存之前借出的另一个句柄还拿着旧文件, 不再相同.
  会话里描述符由管家打开后交来 (`adoptLent`): 每次 `fs.pick` 一个描述符, 名字由管家定 (acdes 的管家在同一进程里把同一路径借在同一个名字下, 链接和 `..` 先解析), 管家打开路径时跟随链接; 保存时 `fs.replace` 把草稿改名到原名上,
  再交回重开的新文件 (`reopened` → `LentFile::reopened`), 所以同样是保存的那个句柄跟着新文件走, 之前借出的另一个句柄仍拿着被替换的文件.
  身份就在应用进程里对这些描述符取, 不经管家, 应用也没有因此多拿到任何文件夹或路径 (测试 `picked.rs`
  `files_a_session_manager_lends_as_descriptors_are_compared_by_the_files_they_reach`).
  规范的 `isSameEntry` 比较定位符 (种类、根、路径), 根是实现定义的不透明串, 路径可以是虚拟的 (WHATWG File System「Concepts」);
  Chromium 比较 URL 的路径字节 (`SerializeURLForEqualityComparison`), 不解析链接、不折叠大小写, 被替换后仍相同. 这里的借出文件是描述符而不是路径
  (会话里页面和 libacde 都没有路径), 所以按宿主身份定, 和读写的行为一致. 没有为同一个文件复用借出的名字: 每次借出各有自己的读写权限、授权和名字,
  合并会把只读的选择变成可写 (或反过来), 也覆盖不到文件夹里的条目.
- 交出去 (转交): 应用的 `acde.apps.open({kind: 'open-file' | 'open-folder', handle})` (或 `open(appId, …)`) 在 web 里 (`remote.ts` `#outgoing`, `PageCalls.handed`)
  把 `handle` 换成 `lend: [{name, path?, writable?}]`: `name` 是这个页面借到的条目名 (句柄键 `lent:` / `lent-file:` 后面那段); 借出文件夹里面的文件或子目录
  (键 `lent:<name>/sub/x`) 拆成 `name` 和相对借出根的 `path` (`sub/x`), 整个借出时不带 `path`. 私有文件夹里的文件和没登记过的句柄抛 `TypeError`;
  句柄只读时带 `writable: false` (只能由可写变只读), 可写时不带 (沿用). 请求的 `kind` 照应用给的原样转发, 条目的类型由管家按 `path` 打开后的实际类型定.
  `acde:office` 的 `state(handle)` 只认整个借出的文件 (`PageCalls.lentFile`).
  页面自己给的 `lend` / `entry` / `handed` 丢掉, 不再有按路径的 `held`. 会话里请求经启动器原样交给管家 `apps.open`: 管家核对名字确实借给了发起的进程,
  按自己记的路径 (带 `path` 时在那个根下用 openat2 `RESOLVE_BENEATH` 打开子项, `label` 是子项自己的名字) 重新打开, 以目标应用自己的名字交过去 (见 acdes `docs/agents/manager/calls.md`「转交借来的东西」). 目标收到的请求带 `lend: [{name}]`, 条目和描述符在
  welcome 或 `request` 事件的 `lent` 里; 启动器 (`Lending.entered`) 取第一个名字, 和 openPath 交来的一样换成 `entry` 交给页面, 页面造出句柄.
  宿主窗口里没有管家, 单应用启动器不支持 `apps.open` (501), 也就没有转交.
  借出的文件 (`lent-file:`) 也能交给 `acde:office` 的 `state` (原生 `office.openLent(name)`, 见 `docs/agents/runtime/architecture.md` 的 office 一段).

工作区内的相对路径用 `/` 分隔. Windows 上拒绝反斜杠、数据流分隔符、保留设备名和以空格或点结尾的名称;
判断解析后的路径是否在 root 内时按系统路径组件比较.

Windows 的 `XDG_DESKTOP_DIR` 和 `XDG_DOWNLOAD_DIR` 支持盘符绝对路径及普通 UNC 文件共享路径, 可用 `/` 或 `\` 分隔.
`$HOME` 可用两种分隔符展开. 设备路径、逐字路径、IPC 共享、相对路径和指向用户主目录的覆盖项使用默认目录 `%USERPROFILE%\<名>`.
没设 (或为空) 时按路径的根和第 1 级公共位置一样用系统已知文件夹 (`known_folder`), 桌面挪进 OneDrive 时不再新建 `%USERPROFILE%\Desktop`.

**看着文件夹** (`watch(root, path, handler)`, 桌面文件夹和 Finder 靠它代替定时重列): 回 `Promise<() => boolean>` (取消函数, 第二次调回 false),
handler 收 SDK `FsWatchEvent {root, path, changes}`, 每项 `FsChange {type, path, from?, kind}`, `path` / `from` 是相对 root 的路径. `type` 借 WICG `FileSystemObserver`
记录的名字: `appeared` / `disappeared` / `modified` / `moved` (同一批里配上对的改名, `from` 是旧路径) / `unknown` (内核的事件队列溢出, 要重列); 看着的文件夹自己被删或挪走时
发一项 `disappeared`, `path` 就是它. 只看这一层 (不递归). 不用标准的 `FileSystemObserver`: 它看的是 `FileSystemHandle`, `acde:fs` 的根和路径不是句柄, 它也还只是 WICG 的草案.
实现 (只在 Linux; 别的平台 reject 501 `ENOSYS`, 页面照旧轮询): 和 `list` 一样按根和路径在 root 之下打开文件夹 (`FsCall::Watch`, 在读的线程池里, 权限和根的缓存同 `list`),
页面线程上把 `/proc/self/fd/<fd>` 交给全进程一个 inotify (runtime `fs/watch.rs`, 线程 `acde-fs-watch` 阻塞读, 不轮询), 之后关掉描述符, inotify 按 inode 看着.
看 `CREATE` / `DELETE` / `CLOSE_WRITE` / `ATTRIB` / `MOVED_FROM` / `MOVED_TO` / `DELETE_SELF` / `MOVE_SELF` (不看 `MODIFY`: 写一次发一次; 写完关闭才算 `modified`),
一次读到的事件按看的文件夹合成一批、去重, 经页面的事件循环交给 handler (handler 抛错只记日志). 同一文件夹被看多次共用一个 inotify watch, 最后一个取消时 `inotify_rm_watch`;
页面没了 (投递失败) 的订阅随即去掉. 页面胶水 `fsmodule.ts` `FsModule.watch` 把原生的 `{type, name, from?, directory}` 转成上面的形状, 原生的 `unwatch` 不出现在模块上.

**失败**: reject 一个 `Error` (`AcdeFsError`), 字段来自 runtime `failure.rs` 的 `Failure`: `message` 人读的英文, `status`, node 风格的 `code`:

| `code` | `status` | 什么时候 |
| --- | --- | --- |
| `EINVAL` | 400 | 参数不对、出 root、类型不对、符号链接 |
| `EACCES` | 403 | 清单没给这个 root、系统不让 |
| `ENOENT` | 404 | 不存在 |
| `EEXIST` | 409 | 已经有了 |
| `ECONFLICT` | 409 | 打开之后被改了 / 没了 (`expectedModifiedMs` / `ifModifiedMs` / `ifVersion` 对不上) |
| `ENOTEMPTY` | 409 | 删非空的文件夹 |
| `EFBIG` | 413 | 超过上限 |
| `EILSEQ` | 400 | `readText` 读到的不是 UTF-8 |
| `ENOSPC` | 507 | 磁盘满 |
| `EIO` | 500 | 别的 (细节进日志) |

`code` 由造 `Failure` 的地方定 (`exists` / `conflict` / `with`), 否则按 status; io 错误按 `io::ErrorKind` 映射 (unix 上另认 ELOOP).
系统拒绝 (Windows 的拒绝 ACE、只读属性) 在写入、新建、mkdir、copy、rename、删除和打开路径时都是 403 `EACCES`;
拒绝 `W` 也拒绝了 `SYNCHRONIZE`, 连打开文件夹都失败, 所以那个文件夹的列出也是 403. 父目录不存在仍是 400 `EINVAL`. 只有
`acde:fs` 是这个形状; napi `Finder.locate` 的 message 照旧是失败的 JSON.

调用: `roots` / `list` / `preview` (文字最多 256 KiB) / `download` / `mkdir` / `rename` / `delete` / `locate` / `openPath` / `revoke`, 和文件级的
(移除了 `write` (用 `writeFile`)、`desktop()` (用 `list`)、`state()`、`place()` 和 `copyIn` (用 `copy` 和句柄)):

- `list(root, path, hidden)` → `{root, path, entries, truncated, skipped?}`: `hidden` 默认 false, 不列隐藏项 (点开头的名字, Windows 另加隐藏或系统属性, 之前默认列出), 给 true 才列; 先排好 (文件夹在前, 区域排序规则) 再截到 5000 条 (`truncated`);
  名字不是合法 UTF-8 (Windows UTF-16) 的项跳过, `skipped` 是个数 (没有时不出现); 目录句柄的列出同样跳过这些名字.
- `download(root, path)` → `{name, contentType, data: Uint8Array}`: runtime 只回名字和内容 (`FsReply::File`), `contentType` 由 web 侧 `fsmodule.ts` `FsModule.typed`
  (`modules/index.ts` 的 `nativeModules` 把 `natives.fs` 包上它再交出去) 按名字从 `FileTypes.system().byName` 取, 和 `File.type` 同一个库 (见 `docs/agents/web/default-apps.md`「默认应用」的「文件的类型」:
  `.md` 是 `text/markdown`); 系统不认识的名字是 `application/octet-stream`.
- `stat(root, path)` → `FinderEntry & {path}` (lstat; 普通文件多带 `version`; 悬空的链接也照样报告是链接, 不是 404).
- `readText` → `{text, modifiedMs, size, version}` (最多 64 MiB, BOM 原样留), `readBytes` → `{data: Uint8Array, modifiedMs, size, version}`.
  `version` 是不透明字符串 (`fs/save.rs`: 大小、完整修改时间、文件编号 (unix dev + inode, Windows 卷序号 + 文件索引)), 只用来比相等,
  不保证跨机器、跨平台可比; 同一毫秒里的两次写、FAT 的 2 秒精度、改系统时间都分得开.
- `writeFile(root, path, data, {create: 'always' | 'new' | 'never', ifModifiedMs, ifVersion, mkdirs})` → `FinderEntry` (带写后的 `version`):
  替换已有文件是先在同一文件夹写临时文件 (`.<名字>.<uuid>.acde-save`), fsync, 再原子替换 (在文件夹句柄下改名覆盖; unix 之后 fsync 文件夹, 保留权限、尽量保留属主;
  Windows 先把原文件的属性 (隐藏、只读等) 和创建时间抄到临时文件上, 原文件单独设的 ACL 不保留, 临时文件按文件夹继承), 中途出错原文件不动、临时文件删掉; 文件夹不让新建文件 (建临时文件 `EACCES`) 时退回在原文件上截断写入,
  结果带 `inPlace: true`, 这时没有崩溃安全. 新文件直接写 (0644). `ifModifiedMs` (毫秒) 和 `ifVersion` 任一对不上都是 409 `ECONFLICT`, 不能和
  `create: 'new'` 一起用 (`EINVAL`). 目录句柄的 `createWritable().close()` 同样原子替换. 选项对象经 JSON 交给 runtime, 类型不对 `EINVAL`.
- `mkdir(root, path, {recursive})`: recursive 从 root 起逐级建, 已是文件夹算成功.
- `copy(fromRoot, fromPath, toRoot, toDir)` → `FinderEntry & {path}` (runtime `fs/copy.rs`): 在本应用可用的两个 root 之间复制, 两边各是 root 加相对路径,
  不传绝对路径. 原生复制文件和文件夹 (流式, 不限大小), 名字被占用时照 `numbered` 编号 (`a 2.txt`、`project 2`), `path` 是在目标 root 里的相对路径.
  两个 root 都要在本应用的 root 里 (按路径的根两边都过清单检查), 否则 403 `EACCES`; 没批准的公共位置 403 `denied`; 源是 root 本身、`..` 或经链接 /
  联接出 root (源或目标)、源本身是链接、文件夹里有链接 (先整棵查一遍, 复制中途变成链接也停, 删掉已复制的部分)、把文件夹复制进它自己, 都是 `EINVAL`.

**大文件** (runtime `fs/ranged.rs`): `readText` / `readBytes` / `writeFile` 和整读整写仍限 64 MiB. 更大的文件主路径是标准接口:
句柄的 `getFile()` 超过 64 MiB 时给按需读的 `File` (acde-dom `core/blob.ts` `RangedSource`), `slice()` 不读, `stream()` 每次读 4 MiB,
`text()` / `arrayBuffer()` 才整读; 打开时记下 `version`, 之后文件变了读是 `NotReadableError` (同 Chromium). 按需读的 `Blob` (和它的 `slice()`) 照标准
是任何地方都能用的 `Blob`: `fetch` / `Request` / `Response` / XHR 的请求体 (acde-dom `net/index.ts` `extractBody` 给 `blob.stream()`, 发送前
和别的流式请求体一样读成整块, `Content-Type` 取 `blob.type`, 长度由传输按字节数给), 表单的 multipart (`multipart` 把各段拼成一个 `Blob`,
全在内存时照旧一块字节, 否则给它的流), `blob:` URL 的 `fetch` (`fetchObject`: 响应体是 `blob.stream()`, `Content-Length` 是 `size`,
`Content-Type` 是 `type`)、异步 XHR 和图片 / 样式 / 字体资源 (`resources.ts` `loadResource`, 先整读), WebSocket 的 `send(blob)` (`websocket.ts`:
读完才发, 之后的 `send` 排在它后面按顺序发, 排队的字节计入 `bufferedAmount`、发出去再减; 排队时 `close()` 的关闭帧也排在后面; 读失败时连接失败,
`error` + `close` 1006, 排队的都丢掉), `FileReader` 照常. 还是 `NotReadableError` 的 (要同步拿到字节的): `structuredClone` / `postMessage` /
`history.pushState` 的状态 (整个值经 v8 的 ValueSerializer 同步序列化)、存进 IndexedDB、同步 XHR 和 `blob:` 的模块脚本 / `importScripts`
(同步取文字, `inline` 只认内存里的 `Blob`; 取不到时按取不到报, 不是 `NotReadableError`).
`createWritable()` 开一个写入 (`keepExistingData` 先把原内容复制进去), `write` 按位置写进同一文件夹的临时文件 (`.<名字>.<uuid>.acde-part`,
每块最多 16 MiB, 大的数据和按需读的 `Blob` 分块写), `seek` 只移位置, `truncate` 截断或补零, `close()` 提交: fsync 后和 `writeFile` 一样原子替换
(unix 保留权限和属主, Windows 保留属性和创建时间; 目标文件不存在时不覆盖地改名), `abort()` 删掉临时文件. 写的位置超过当前长度时中间补零, 同
`FileSystemWritableFileStream.write({position})`. 文件夹不让建临时文件时是 `EACCES`, 不退回原地写. 同一个流的操作按调用顺序排队, 一次失败后流的操作都 reject.

`acde:fs` 的底层调用 (根和路径的规则同上): `readRange(root, path, offset, length, {ifVersion}?)` → `{data, offset, size, modifiedMs, version}`
(`size` 是整个文件的; 一次最多 16 MiB, 超过 413 `EFBIG`; 超出文件末尾的部分不返回; `ifVersion` 对不上 409 `ECONFLICT`);
`openWrite(root, path, {keepExistingData, create, ifVersion, mkdirs}?)` → `{id, size}`; `writeChunk(id, offset, data)`; `truncateWrite(id, size)`;
`commitWrite(id)` → `FinderEntry` (带 `version`); `abortWrite(id)`. `create` 同 `writeFile`, 在提交时再查一次 (`new` 时文件已有是 `EEXIST`, `never` 时没了是 `ENOENT`);
给了 `ifVersion` 时打开和提交时都比, 中途别人改了是 `ECONFLICT`, 临时文件删掉、原文件不动. 偏移、长度和大小是非负整数, 否则 `EINVAL`.
限制 (`Writes`, 每个 web 一份): 同时最多 16 个写入 (再开是 `EINVAL`); 加长文件前查剩余空间, 写完剩不到 256 MiB 时 507 `ENOSPC`;
10 分钟没有操作的写入自动放弃 (`acde-fs-writes` 线程每 30 秒查一次; 之后用这个 `id` 是 `EINVAL`); web 结束 (关页面、崩溃) 时放弃它全部的写入;
进程被杀留下的 `.acde-part` 在下次在同一文件夹开写入时删掉超过 20 分钟没改的. 写入的调用和 `writeFile` 一样进这个 web 的改动队列, `readRange` 走读的线程池.

**在 root 之下打开** (`fs/beneath.rs`, 依赖 `cap-std` / `cap-fs-ext`): 每个调用先拿 root 的目录句柄 (`FinderRoot::open`; 借出的根复制它带着的句柄,
按路径的根每次 `Dir::open_ambient_dir` 打开), 之后读写、列出、建、删、改名都相对这个句柄, 不再拼绝对路径, 各平台只有这一份代码. 中间的文件夹在句柄之下逐级解析:
Linux 用 `openat2(RESOLVE_BENEATH)`, 其他平台由 `cap-std` 模拟; root 内的相对链接照常可走, 绝对链接 (哪怕指回 root 里) 和走出 root 的 `..`
都算出 root, 是 400 `EINVAL` (`cap-std` 的出界错误在 `Failure` 的 io 映射里认出来, `fs::escaped`). 检查和使用之间换掉中间文件夹也出不了 root.
打开文件一律不跟随最后一级的链接 (`FollowSymlinks::No`; unix 另加 `O_NONBLOCK`, 不会卡在 FIFO 上; Windows 打开后再查是不是链接).
改名不覆盖同时出现的同名项 (`EEXIST`): Linux、macOS 用 `renameat2(RENAME_NOREPLACE)` (对两个文件夹句柄), Windows 用不带
`MOVEFILE_REPLACE_EXISTING` 的 `MoveFileExW` (路径取自文件夹句柄的 `GetFinalPathNameByHandleW`). 剩余空间按句柄查 (unix `fstatvfs`).
把文件夹复制进它自己, 是复制时遇到和新建的目标文件夹同一个 (unix dev + inode, Windows 卷序号 + 文件索引) 的子文件夹时停下.

**拖放不再授权**: 系统拖放只交给页面 `File` 和只读句柄, 不记一次性授权, 也不往 `text/uri-list` / `text/plain` 里放绝对路径;
页面胶水造 `DataTransfer` 前去掉这两项 (会话里 acdes `crates/window` `drop_performed` 保留 `text/uri-list` 只为交给管家核对).

**选文件夹和授权**: 标准的 `showDirectoryPicker(options?)` → `FileSystemDirectoryHandle` (acde-dom `dom/picker.ts`, 参数校验和错误照 Chromium,
取消或没有选择器是 `AbortError`, `requestPermission` 不弹窗; handle 只活到页面结束). 选中的文件夹一律成为借出的根 (见「临时借出的根」),
页面和 libacde 都拿不到它的路径. 链路: acde-dom 的 `env.files.directory` → acde-host `pagecalls.ts` 的页面调用 `folder({title, writable})`
→ 启动器 (`launcher/src/app/page.ts` `PageCalls`, `main.ts` `#pickFolder`):
- 会话里调管家 `fs.pick({kind: 'folder', title, writable})`, 应答 (借出条目和 `fds`) 交 `sys.adoptLent`; 管家记住这次借出, 下次随 welcome 的 `lent` 回来.
- 宿主窗口里没有管家, 调 `sys.pickFolder(应用编号, title, writable)` (src/host `picker.rs`): 选择器在 `acde-picker` 线程上开, 先取 `choose` 事先给的答复
  (acdev runtime 的 `src/chooser.rs`, 三种选择器都在这里定去哪): Linux 是 portal FileChooser (`directory: true`), macOS 是 hostwin 主线程上的
  `NSOpenPanel` sheet, Windows 是 `SHBrowseForFolderW`; 拿到的路径当场打开成目录句柄 (`LentRoot::open`), 名字由 libacde 取 (`work`、`work-2`…),
  标签是文件夹名, 只在这次运行有效, 不记.
- 两种都回 `{name, label}` 并给页面发 `fsroots {added}`; 页面的目录 handle 内部键是 `lent:<name>` (子项 `lent:<name>/<相对路径>`), 读写经 `natives.picker`
  到 runtime `fs/picked.rs` `PickedFolders`, 它按名字到这个应用的借出里找根 (`Workspace::lent_root`), 别的应用的借出找不到 (403 `EACCES`).
  新建 `O_EXCL | O_NOFOLLOW`; 整读整写一个文件最多 64 MiB, 更大的见「大文件」.
`bash scripts/directory-picker/check.sh` 用预设选择结果验收.
借出的根同时出现在 `acde:fs` 的 `roots()` 里 (`source: 'lent'`). 默认的只读选择给只读网页句柄和只读的根 (`mode: 'read_only'`, 能列出和读, 写入、新建、mkdir、
rename、删除、复制进去都是 403 `EACCES`, 检查在 `WorkspaceFs` 的各写入函数和 `copy` 开头的 `FinderRoot::writable`); `mode: 'readwrite'` 的选择提示明确读写授权, 根可写.
桌面没有应用编号, 选不了文件夹.

**选路径** (`acde:fs.choose({kind, title?, multiple?, name?, filters?})`, `kind` 是 `open` / `save` / `folder`, 缺省 `open`; 回 `{paths}`, 取消回 null): 和上面的选择面板同一个,
但交回的是宿主上的绝对路径, 不借出文件. 只给清单 `capabilities.fs.paths: true` 的应用, 而清单规则 (`Manifest.check`) 只许有后端的应用这么写: 后端本来就能读写本机任意文件,
给它路径不多给权限; 用途是 Electron 应用的 `dialog.showOpenDialog` / `showSaveDialog`. 这样的应用 `fs` 授权的 `paths` 也为真 (根带 `path`, `locate` / `openPath` 可用).
页面调用 `page.choose` → 启动器 (`PageCalls.#choose`, 查 `Manifest.paths`, 不许回 403 `forbidden`) → `Lending.choose`: 宿主上 (单应用会话和本地会话, 启动器与会话同一进程)
直接调启动器的 `sys.pickPaths(kind, title, multiple, filters, name)` (src/host `picker.rs`, 在 `acde-picker` 线程上调 `Platform::open_files` (`folder` 带 `directory`) /
`save_file`); 有管家时问管家 `fs.choose` (acdes `docs/agents/manager/calls.md`, 同样只给有后端、声明了 `fs.paths` 的应用). 后端也能不经页面直接要
(`docs/agents/web/backend.md`「后端的调用通道」的 `choose`, 同一个判断 `mayChoose`), Electron 的 `showOpenDialogSync` 走那条.
**打开和保存文件**: `showOpenFilePicker` / `<input type=file>` / `showSaveFilePicker` (acde-dom `dom/picker.ts`、`dom/forms.ts`) → `env.files.open` /
`save` → acde-host `pagecalls.ts` 的页面调用 `open` / `save` → 启动器 (`launcher/src/app/page.ts` `PageCalls` 拼标题 `<窗口当前标题>: 打开/保存`、
清理 filter, `main.ts` `#openFiles` / `#saveFile`), filter 是 `{name, globs, mimes}` (页面的 `types` / `accept` 换来的). 选中的文件交出的是
文件描述符, 页面和 libacde 都拿不到路径; 取消时页面得到 `AbortError` / `cancel`.
- 会话里调管家 `fs.pick({kind: 'open', title, multiple, filters})` → `{files: Lent[]}` + `fds` (只读描述符), `fs.pick({kind: 'save', title, name, filters})`
  → 一个 `Lent` + 可写描述符; 应答交 `sys.adoptLent`. 管家打开要保存的文件用读写加创建、不截断 (`O_RDWR | O_CREAT`, 不带 `O_TRUNC`), 原文件在页面提交写入前不变.
  用户选了一个原本不存在的文件名又放弃保存时, 管家已经建出的空文件留着 (libacde 拿着描述符也删不了它; 宿主窗口里已改为第一次写入时才建, 见下「还没写过的保存目标」,
  会话里要管家在 `fs.pick` 保存时不建文件、交草稿而不是描述符, 还没有). 打开和保存都不记住.
- 宿主上 (没有管家的单应用会话, 和本地会话: 启动器与会话同一进程, `Lending` 的 `local`) 调 `sys.pickFiles(应用编号, title, multiple, filters)` / `sys.pickSave(应用编号, title, name, filters)` (src/host `picker.rs`):
  在 `acde-picker` 线程上调宿主的 `Platform::open_files` / `save_file`, 拿到的路径当场打开 (`LentFile::open_asking`: 打开先试读写 (不创建), 不行就只读,
  两种都先当只读借出, 读写打开的才能经 `requestPermission` 变可写; `LentFile::open_to_save`: 保存时已有的文件读写打开、不截断, 不存在的名字不建文件), 路径不经 JS. 同时打开文件所在的文件夹
  (`Place`: 文件夹的目录句柄、文件名、文件夹路径; Unix 上先解析掉路径里的链接, 所以经符号链接选中的文件写进它的目标, 链接留着), 供原子替换和 `startIn` 用; 文件夹打不开时没有 `Place`, 写入退回原地写.
- `startIn` (三个选择器的标准选项; `showSaveFilePicker` / `showOpenFilePicker` 现在生效): acde-dom 校验 (句柄或六个公共位置名, 否则 `TypeError`, 文字同 Chromium),
  把句柄的内部键 (`lent-file:<name>`) 或位置名作 `startIn` 交给页面调用 `open` / `save`, 启动器原样交 `sys.pickFiles` / `sys.pickSave` 的第 5 个参数.
  原生一侧在页面线程上换成文件夹路径 (`picker.rs` `start_folder`: 借出文件取 `Place` 的文件夹, 位置名取 `Workspace::place_dir`; 不是存在的文件夹就不给),
  放进 `OpenRequest` / `SaveRequest` 的 `start_in`. 路径只交给原生面板, 不进 JS. macOS 面板 `setDirectoryURL` (hostwin `chooser.rs` `start_in`, 记一行
  info `the panel starts in …`); Linux portal 的 `current_folder` (以 NUL 结尾的字节); `choose` 的预设答复记 `(starts in …)`. 借出文件夹里的句柄
  (`lent:<name>/…`) 还没有路径可取 (`LentRoot` 不记路径), 当没给. 会话里启动器 `Lending` 把 `lent-file:` / `lent:` 开头的 `startIn` 原样放进管家的 `fs.pick`,
  管家换成那个借出条目的文件夹交门户的 `current_folder` (位置名不传). C 接口 (`ffi.rs`) 的请求不带它.
- 会话里的写权限和原子替换 (管家交的描述符没有 `Place`): `Lending.permit` 调管家 `fs.permit({name})`, 桌面问用户, 允许后应答带新的读写描述符,
  启动器以同名 `adoptLent` 换掉借出条目 (可写). 写入时页面胶水 `PageCalls.#replacing` 包住整写 `write` 和分块写的 `commitWrite`: 先发页面调用 `stage {name}`
  → 启动器 `Lending.stage` → 管家 `fs.draft` (草稿在原文件的文件夹里) → `adoptLent` 种类 `draft` (`web.rs` `restage` → `LentFile::stage`, 存进 `Held.staged`);
  接下来这次 `LentFile::write` / `pour` 写进草稿并 `sync_all` (原文件不动); 再发 `replace {name, keep}` → 管家 `fs.replace` 核对、`rename`、`fsync` 文件夹,
  应答的新描述符以种类 `reopened` 换进 `Held.file` (`LentFile::reopened`). 写失败时 `keep: false` 让管家删草稿. 管家回 404 / 409 / 403 时启动器换成
  `ENOENT` / `ECONFLICT` / `EACCES` (`{done: false, code, message}`), 页面胶水抛带这个 code 的错, acde-dom 报 `NotFoundError` / `NotReadableError` /
  `NotAllowedError`, 什么都没写. 宿主窗口里没有管家, `stage` 回 `{done: false}`, 写入照旧走 `Place`.
- 两种都回 `{name, label, writable}` (打开是它的数组), 名字由管家给或 libacde 取 (`file`、`file-2`…), 登记在进程内 (`fs/mod.rs` 的 `Shared.files`,
  按应用编号; 撤销 `unlend {name}` 同时查文件和文件夹). 页面的文件 handle 内部键是 `lent-file:<name>`, 读写都经 `natives.picker` 到 `PickedFolders`,
  它按名字在这个应用的借出文件里找 (`Workspace::lent_file`), 别的应用的找不到 (403 `EACCES`); `writable` 为假时写入 403.
- 借出的文件 (`fs/access/lent.rs` `LentFile`) 按位置读写 (`pread` / `pwrite`, Windows `seek_read` / `seek_write`), 不动共享的文件偏移. 描述符放在
  `Held` 里 (各克隆共用), 替换后换成新文件的描述符, 所以同一个句柄接着读到的是自己刚存的内容.
- 有 `Place` 时写入是原子替换 (整写 `write` 和 `createWritable` 的分块写一样): 先确认文件夹里这个名字仍是借出的那个文件 (`still_there`: 按名字打开、比 dev + inode;
  名字不在了 404 `ENOENT` (页面 `NotFoundError`, 文字说移走或删了, 什么也没写), 换成了别的文件 409 `ECONFLICT` (页面 `NotReadableError`, 别的程序替换过,
  不覆盖它)); 在同一文件夹建草稿 `.<名字>.<uuid>.acde-part` (`O_EXCL`、不跟随链接; 先清掉这个文件夹里 20 分钟以上的旧草稿, 同目录句柄的写入), `keepExistingData` 时拷入现有内容;
  提交时把原文件的权限和属主 (`save::keep`) 和扩展属性 (macOS / Linux `flistxattr` + `fgetxattr` → `fsetxattr`, 尽力而为) 抄到草稿上、`sync_all`,
  再查一次 `still_there`, `rename` 到原名, 草稿的描述符就成了借出文件的描述符 (Windows 上改名前要关掉它, 改名后按名字重开), 再 `fsync` 文件夹. 同一个借出文件的提交、原地写和拷回 (`Held.installing`) 一次只做一个. 中途崩溃原文件不动, 留下的草稿下一次写这个文件夹时 (20 分钟后) 清掉;
  失败时删草稿. 改名与检查之间有一小段竞争 (检查后别的程序再改名), 和目录句柄的 `place` 一样. ACL、创建时间不保留 (Finder 标签是扩展属性, 保留):
  新文件是新的 inode, 原文件的其他硬链接仍指向旧内容.
- **还没写过的保存目标**: 保存面板选了一个不存在的名字时 (`LentFile::open_to_save`), 宿主上不建文件, 借出的是只有 `Place`、没有描述符的条目 (`Held.file` 为 `None`).
  页面读它得到空文件 (`getFile()` 大小 0, `lastModified` 是选中的时刻, 版本串 `0-unwritten`), 和标准里「把条目的数据设为空」一致; `createWritable({keepExistingData: true})` 也从空开始.
  整写 `write` 在写入时建草稿, `createWritable` 在打开时就建草稿, 名字要等第一次整写或流的 `close`: 草稿写完 `sync_all`, 再以不替换的改名 (`beneath::rename_no_replace`: Linux `renameat2(RENAME_NOREPLACE)`,
  macOS `renameatx_np(RENAME_EXCL)`, Windows `MoveFileExW` 不带 `REPLACE_EXISTING`) 放到选中的名字上, 草稿的描述符成为这个条目的描述符, 再 `fsync` 文件夹 (这一步失败时文件已经在了, 写入报错但条目已拿着它); 之后和别的借出文件一样.
  这个名字在选中之后、写入之前被别的程序占了 (文件、文件夹或链接) 时什么都不写, 回 409 `ECONFLICT` (页面 `NotReadableError`, 文字说别的程序建了它).
  放弃写入 (`abort`、提交失败、页面不写就关掉) 只删草稿, 文件夹和选之前一样; 删草稿是尽力而为, 分块写失败后页面没有 `abort` 的流, 草稿留到下一次清扫. 文件夹不让建草稿时不退回原地写 (原地写不是一步完成的), 回 403, 什么也不建.
  选中的名字是一个指向不存在目标的符号链接时选择失败 (不跟着链接去建文件). 已有的文件照旧: 选中时读写打开、不截断, 内容到第一次写入的改名才变.
  `isSameEntry` 里还没写过的条目没有宿主身份, 只和它自己 (同一个键) 相同; 同一个名字选两次得到两个键, 写之前互不相同, 先写的那个建出文件后它和这个路径上的文件相同,
  另一个仍没写过, 它再写会因名字已被占而 409. 标准 (WICG File System Access `showSaveFilePicker`) 的说明文字和 Chromium (`CreateAndTruncateLocalFile`) 都在面板返回前建空文件、截空已有文件,
  这里两样都不做: 取消保存不留空文件、不丢原有内容. 对不存在的名字, 页面能看到的 (读到空、可写) 和标准的步骤一致; 选已有的文件时写入前 `getFile()` 读到原内容, Chromium 读到空.
- 没有 `Place` (管家交来的描述符) 或文件夹不让新建 (`EACCES` / `EPERM` / `EROFS`) 时退回原地写 (只对已有的文件; 还没写过的保存目标没有描述符可写, 见上): 整写是从 0 写入、截到新长度、`sync_data`; 分块写先写进
  系统临时目录里的草稿 (`.acde-lent-<uuid>.acde-part`), 提交时拷回描述符、截到草稿长度、`sync_data` 后删草稿, 放弃只删草稿. 原地写不是原子的 (写到一半进程崩了
  文件会损坏), 属主、权限、ACL 都保留; 有 `Place` 时原地写前也先查 `still_there`. 会话里要原子替换, 管家要交来文件所在文件夹的描述符 (或者管家自己做替换), 还没有.
- 选择面板 (宿主窗口里由 acdev 的 `Platform` 实现; 会话里由管家起): acdev runtime 的 `chooser.rs`: 先取 `choose` 的答复; Linux 有窗口时
  是 portal (runtime `open_files` / `save_file`, 和 napi 同一段); 别的交给 hostwin 主线程: macOS 是挂在宿主窗口上的 `NSOpenPanel` /
  `NSSavePanel` sheet; Windows 是 `platform/win32/dialog.rs` 的 `IFileOpenDialog` / `IFileSaveDialog`, 以宿主窗口为 owner (`multiple` 是
  `FOS_ALLOWMULTISELECT`, `directory` 是 `FOS_PICKFOLDERS`, 总是 `FOS_FORCEFILESYSTEM`, 返回盘符或 UNC 绝对路径, 取消回 `None`); headless 回错.
  COM 的 vtable 在 `dialog.rs` 手写 (windows-sys 0.61 没有这些接口), 次序对照 `windows` crate 的定义, 测试覆盖选项、文件名、IShellItem 和数组.
- macOS 的类型过滤 (`chooser.rs` `content_types`): `*.ext` 按扩展名、MIME 按 MIME、`image/*` / `text/*` / `audio/*` / `video/*` 按大类换成
  UTType; 有一项换不了 (`*`、别的通配、`application/*`、不认识的 MIME) 就不限类型 (宁可多给不能少给). UTType 按类型的继承匹配: `text/plain`
  也放行 Markdown, 和 Linux 上 shared-mime-info 的子类型一样. 保存面板不按 filters 限扩展名 (GTK 的保存对话框也只拿它筛显示的文件),
  建议的名字原样填进去.
- Windows 的类型过滤 (`dialog.rs` `specs`), 同 Chromium 的 `accept`: 过滤器有 `*.ext` 扩展名时只按扩展名映射成 `SetFileTypes`, 同一过滤器里的 MIME 忽略
  (`types: [{accept: {'image/png': ['.png']}}]` 只显示 .png). 只有没有扩展名的过滤器 (只有 MIME) 退回 All files, 因为 Windows 没有完整的 MIME 到扩展名表;
  一项扩展名换不了 (`*`、`report-*`、含 `;`) 也整体退回 All files, 不藏起页面接受的文件 (宁可多给不能少给, 和 macOS 同一规则).
- 验收: 无头 `bash scripts/file-chooser/check.sh` 用 `choose` 的预设答复 (`answerOpen` / `answerSave`) 检查打开多选、取消、无答复时失败、
  保存写入句柄、保存取消. 真对话框: `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts\file-chooser\real-dialog-acceptance.ps1`
  (有界面的桌面, 会打开真的打开/保存对话框). 它用 dev 管道 (`ACDE_DEV`) 点探针页面的按钮、读结果行, 用 UI Automation 找到宿主窗口拥有的对话框
  (文件名框的值不对外暴露, 所以路径经剪贴板 Ctrl+V 贴进去, 确认 Enter, 取消 Esc; 每次按键前核对前台窗口是对话框, 否则不输入), 检查列表项和保存结果, 截图和
  `summary.json` 写到 `logs/file-chooser-real.<时间戳>`. 人工探针 (`scripts/file-chooser/manual.ts`) 仍可用, 不带参数时新建
  `logs/manual-file-chooser.<时间戳>`; 它的 `--prepare-only` 只生成环境.
