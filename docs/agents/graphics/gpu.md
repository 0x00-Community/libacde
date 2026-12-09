# GPU 与性能 (硬约束)

整条链路不许 CPU 拷像素、不许 GPU 回读; 网页优先在 GPU 上画. 下面是硬约束、性能预算与 `src/render` 的已知问题.

- **整条链路不许 CPU 拷像素、不许 GPU 回读**. 例外: RDP 后端 (回读损坏区域)、截屏 / capture、标准接口要同步给像素的 (`getImageData` /
  `toDataURL`).
- **网页优先在 GPU 上画, 没有 GPU 时回退 CPU**: 没有 vello_cpu; `acde::gpu::adapters` 真 GPU 排前, CPU 类型的设备 (lavapipe)
  排最后, 只有它时用它 (虚拟机 / VNC, 慢). 这时页面的 WebGPU 适配器 `isFallbackAdapter` (`GPUAdapter` 和 `GPUAdapterInfo` 上都有) 为 true, 页面可以据此降级 (src/host/webgpu `adapter_info`: 设备类型是 CPU). 什么设备都没有时网页图层不可用 (日志 `web layer unavailable`), 页面不出帧.
  合成器自己 (GLES) 不在此列. acdes 的会话不走这条: 没有 GPU 时它在 CPU 上画页面, 不用 lavapipe (见它的 `docs/agents/window-paint.md`).
- **两种后端, 按 feature 选**: wgpu (src/vello) 和 detour (还没有, 以后在 `src/detour`). acdev 只开 wgpu: 三个平台一致, 给开发者用;
  acdes 开 detour 加 wgpu: Xe3 上走 detour, 别的 GPU 走 wgpu, 没有 GPU 时在 CPU 上画, WebGPU 总是 wgpu. wgpu 每个 OS 只编一个后端: Windows DX12、Linux Vulkan、
  macOS Metal (`acde::gpu::BACKEND`). Linux 另编进 wgpu 的 GL 后端 (`gles` 特性), 不进 `BACKEND`, 只经 `acde::vello::Device` 用
  (GL): 会话由 acdes 开始时探测一次
  (`ACDE_RENDER`: `detour:<节点>`、`wgpu:vulkan:<节点>`、`wgpu:gles:<节点>`、`cpu`, acdes 解析), 页面进程照它调
  `Device::open(Backend::Vulkan | Backend::Gles, 节点)`; 探测用 `Device::probe(backend, 节点)` (只开设备、不建 vello 管线, 成功时回 `describe()` 那一行).
  acdes 默认按 Vulkan → OpenGL ES → CPU 探测 (没有开关; libacde 不读环境变量, 调了 `open(Backend::Gles, …)` 就开). 选到 OpenGL ES 时,
  `draws_pages()` 为真的设备上页面也在 GPU 上画 (经 `vello::Raster`, 同 Vulkan), 为假时页面在 CPU 上画, 这个设备只给画布、WebGL、WebGPU.
  选适配器: 读 `/sys/class/drm/<节点名>/device/{vendor,device}`, 和 wgpu `AdapterInfo` 的 `vendor` / `device` 对上的用它; 对不上 (GL 后端常报 0) 时,
  非软件适配器恰好一个就用它; 有几个时 (WSL 的 D3D12 设备没有 PCI 编号, 渲染节点挂在 faux_driver 下) 先挑名字含 `MESA_D3D12_DEFAULT_ADAPTER_NAME`
  的 (Mesa 在 WSL 里按名字选卡的同一个变量), 再挑独显, 记一行 info. EGL 无表面平台由 Mesa 自己挑设备, 不能按节点指定, 所以 GLES 下这个比对只是核对.
  软件适配器 (wgpu `DeviceType::Cpu`, 即 lavapipe 或 llvmpipe) 在 `open_hardware` 和按节点选的 `pick` 里默认排除.
  只为开发和测量: 环境变量 `ACDE_GPU_ALLOW_CPU=1` (`gpu::ALLOW_CPU`, `gpu::allow_cpu()`) 时
  不再排除, 排在所有硬件设备之后, 选中时记一行 warn (设备名、类型、驱动). 这不是正式路线, 默认不开.
  只有会话设备 (`vello::Device`) 读这个设置: 宿主窗口和 `Offscreen` 经 `Gpu::open` 开设备, 不看它, 软件适配器在那里本来就排最后、开得成就用 (见下一条).
  acdev-win 的 `--gpu-allow-cpu` 只设 `Settings::gpu_allow_cpu`, acdev-win 里没有会话设备, 所以它不改变选哪个设备.
- 不合规的 Vulkan 驱动 (用户要 WSL 用真显卡): wgpu-hal 把一致性版本为 0 的驱动 (WSL 的 Dozen, 即 dzn) 藏起来, 除非实例带
  `InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER`; libacde 建实例的地方 (`gpu::adapters`、`vello::Device` 的枚举) 都带上它. 宿主窗口和
  会话里自开设备的 `Gpu::open` / `Gpu::open_with(label, fits)` 按名字 (`MESA_D3D12_DEFAULT_ADAPTER_NAME`) → 合规独显 → 合规集显 → 不合规独显 →
  不合规集显 → 其他 → 软件 (llvmpipe) 逐个试: 开不了设备就换下一个; 不合规的还要过 `fits` (宿主窗口传 `Vello::probe`, 在当前线程建一遍 vello
  的管线), 不过也换下一个, 软件适配器始终是最后的退路, 换过时记一行 warn. 驱动在开设备时直接段错误 (有人报过 NVIDIA 上的 Dozen) 接不住,
  这时用 `MESA_D3D12_DEFAULT_ADAPTER_NAME` 指定别的卡.
  `open(Backend::Gles, …)` 开好设备后在当前线程上、在 Validation 和 Internal 错误作用域里、包着 `catch_unwind` 建一次 vello 的全部管线
  (`Vello::probe` 直接建全 GPU 的 renderer, 和别处一样经 `Vello::renderer` 单线程建, 见下「新 renderer 先走 CPU 阶段」),
  结果在 `fits_vello()`; 为假时调用方不给它装 vello 合成器, 画布留在 CPU 上. Vulkan 设备不建管线, `fits_vello()` 是开成的设备限额过不过 `Capacity::VELLO` (见下「`Gpu::open` 的设备档位与 vello 的下限」); Vulkan 的档位最后一档是 `vello's minimum limits` (`DeviceRequest::down_to(…, Vello::floor())`), GLES 的仍是 `downlevel limits` (GLES 设备画不了页面时还要给画布、WebGL、WebGPU). 以前 Vulkan 的 `fits_vello()` 恒为真, 落到 downlevel 档时页面整片白. GLES 设备经 `gpu::egl` (下面「EGL 上的 dma-buf 与 sync_file」) 导入画布 dma-buf (按 ABGR8888, 用途同 Vulkan 的画布) 和收发 sync_file:
  `import` 转 `Egl::import`, `wait_for` 转 `Egl::wait`, `arm` 在有 native fence 时只作标记 (`Fence::Gles`), `sync_file` 转 `Egl::signal`; 光栅 (`Raster`) 不分后端.
  取不到 EGL 时 `import` 报错、`arm` 回 None. `draws_pages()` 说这个设备能不能画页面: Vulkan 看 `fits_vello()`, GLES 还要有 EGL 导入和
  `GL_EXT_EGL_image_storage` (画布要当存储纹理); 为假时调用方只把它给画布、WebGL、WebGPU. `describe()` 在 GLES 上多一项 `egl=`. `describe()`: 适配器、后端、驱动串、档位, 以及 vello 依赖的限额
  (每阶段存储缓冲数、计算工作组尺寸和调用数、工作组共享内存、存储缓冲大小) 和 downlevel 标志. `open_hardware()` (Vulkan, 不看节点) 留给还没改成按
  `ACDE_RENDER` 选设备的调用方. 一个进程只用一个设备: 光栅线程开好 `Device` 后用 `device.gpu()` 做出要登记的 `Gpu` (同一个 wgpu 设备和队列, 并把后端、档位、downlevel、vello 能不能跑这些探测结果记在 `Gpu` 里);
  之后同一进程再起光栅线程 (如会话重连后页面重新加载) 时不再开新设备, 用 `Device::of(&gpu)` 在已登记的那个 `Gpu` 上重建 `Device`: 设备、队列、探测结果取自 `Gpu`,
  信号量 (`Signals`) 与 EGL 由新的 `Device` 自己在同一设备上新建、随它释放, 管线缓存已按设备开过不再开. 不是由 `device.gpu()` 做出的 `Gpu` (如宿主窗口的) 回错误.
  光栅 (`Raster`) 只画自己设备上的图片: 页面的图片集不是登记在它设备上的那个 `Gpu` 的、或某张图片不在那个图片集里时, 这些图片不画, 记一条警告 (每个光栅一次), 进程不会因跨设备的纹理崩掉. 只建 OpenGL ES 上下文靠 `vendor/wgpu-hal` 的补丁 (见 `vendor.md`). 2D 场景 (`PaintScene` / `Scene` / `RenderCommand` / `Filter`, blitz-paint 和 render 直接画进它) 是 `acde-scene` 的;
  渲染器 (`Vello` / `Raster` / `Composer` / `Device` / `Offscreen` / `GpuImage`, Linux 上 dma-buf 画布导入和 sync_file) 在 src/vello;
  导出 dma-buf 的图像是 `Exported::export(device, &Export {size, format, modifiers, usage})`: 格式 `Rgba8Unorm` 或 `Bgra8Unorm`,
  `modifiers` 是允许的 DRM 修饰符 (至少一个, 由驱动从中选), 选中的那个在 `Exported::modifier`, `dmabuf()` 带着它; `Exported::texture` 是线性 RGBA、
  可存储可采样的那一种 (离屏画布用). acdes 合成器分配自己的输出缓冲也用它, 不另写一份; src/gpu 的 `Gpu`
  (设备登记, 唯一一份) 包着 src/vello 的 `Shared`. acgpu 和 detour-gpu 0.1 都不再用. acdes 的 crates/paint 只剩线程、GBM 画布、损伤和区域、把帧拆成 `Part`
  (`plane.rs`), 以及 CPU 画页面.
- **`Gpu::open` 的设备档位与 vello 的下限** (acdev #46): `Gpu::open` / `open_with` 开的设备都要跑 vello (宿主窗口、进程级 `Offscreen`、测试), 所以每个适配器按
  `DeviceRequest::down_to(特性, 适配器限额, Vello::FLOOR_TIER, Vello::floor())` 依次请求: 全部 WebGPU 可选特性 → 不带可选特性 → `vello's minimum limits`
  (`Vello::floor()`: downlevel 默认限额, 只把 vello 依赖的几项抬到它要的值, 纹理尺寸取适配器的). 不用 `DeviceRequest::tiers` 最后那档 `downlevel limits`:
  它每阶段只有 4 个存储缓冲, vello 的管线建不出来 (`Too many bindings of type StorageBuffers … limit is 4, count was 5`), 以前设备照样开、就绪行照样报好,
  窗口整片白 (lavapipe 上强制这一档复现过, 每个像素都是白的). 每档开好后用 `Capacity::of(设备限额, downlevel).check()` 核对 vello 依赖的几项
  (计算着色器、每阶段 8 个存储缓冲、256 个调用的工作组, 即 `Capacity::VELLO`; `Vello::probe` 也先查它), 不够就算这档失败 (`vello cannot draw on it: …`),
  三档都不行换下一个适配器, 全都不行时 `open` 的错误带着这个原因 (宿主窗口就绪行 `ready: false` 的 `error`). 开成的档位在 `Gpu::tier()`
  (`Device::gpu` 做出的 `Gpu` 从 `Facts` 记), `Gpu::is_cpu()` 说适配器是不是 CPU 类型. vello 不要任何 WebGPU 可选特性 (不要 `SHADER_F16`, 着色器里没有
  `enable f16`): lavapipe 上按 `no optional features` 开的设备画出的页面和全特性的逐像素相同. 测试在 `tests/gpu_request.rs` (按 vello 下限开的设备画一块红色读回;
  把下限换成 downlevel 默认限额这一项就失败).
- **EGL 上的 dma-buf 与 sync_file** (`acde::gpu::egl`, 只在 Linux; 网页光栅和 acdes 合成器的 EGL 后端共用这一份): `Egl::new(&device)` 从 wgpu 的
  OpenGL ES 设备经 hal (`as_hal::<Gles>`、`context()`) 取 EGL 实例和 display, 要求 `EGL_EXT_image_dma_buf_import` 和 `GL_OES_EGL_image`, 缺了报出缺哪个.
  - `modifiers(fourcc)`: `eglQueryDmaBufModifiersEXT` 报的修饰符带 `external_only`; 没有 `EGL_EXT_image_dma_buf_import_modifiers` 或驱动一个也不报时只给线性.
  - `import(dmabuf, fourcc, size, usage)`: 单平面 dma-buf (acde-scene 的 `Dmabuf`) 经 `eglCreateImageKHR` 成 EGLImage, 绑到一个 GL 纹理
    (有 `GL_EXT_EGL_image_storage` 时用 `glEGLImageTargetTexStorageEXT` 给不可变存储, 要当存储纹理用就必须有它; 否则 `glEGLImageTargetTexture2DOES`),
    再 `texture_from_raw` 交给 wgpu, 格式一律 `Rgba8Unorm` (EGL 采样时已按 fourcc 排成 RGBA), wgpu 用途换算成 hal 用途. 带 `RENDER_ATTACHMENT` 时挂一个临时帧缓冲查
    `glCheckFramebufferStatus`, 不完整就报错, 合成器探测可扫描修饰符只要试着导入. 修饰符为 `DRM_FORMAT_MOD_INVALID` 时不带修饰符属性. 导入不了 (比如 virgl
    不认 udmabuf) 只回错误. 纹理释放时 GL 纹理和 EGLImage 进待删列表, 下一次 `import`、`wait`、`signal` 锁住上下文时删, `Egl` 析构时也清一次.
  - `wait(sync_file)`: `EGL_ANDROID_native_fence_sync` 建同步对象再 `eglWaitSyncKHR`, 在 GPU 上等, 要在提交依赖它的命令之前调; 做不到时原样退回描述符, 调用方在 CPU 上等.
  - `signal()`: `queue.submit` 之后调 (wgpu GLES 的 submit 返回前已发出 GL 命令), 建 native fence、`glFlush`、`eglDupNativeFenceFDANDROID` 出 sync_file;
    没有 native fence 时回 `None`. `fences()` 说这台机器有没有这一对扩展.
  - 测试在 `src/gpu/egl.rs` 里: 从 Vulkan 设备导出一块线性 RGBA (`vello::Exported::texture`), 导入 GLES 设备清成红色读回, 出 fence 等它落定再 `wait`;
    以及一块不是 dma-buf 的 memfd 导入报错. 要同时有 Vulkan 和 OpenGL ES 的机器.
- Windows DX12 的着色器编译器是静态链接的 DXC (wgpu `static-dxc`, mach-dxcompiler 的预编译库): 不用 FXC (FXC 编的 vello 着色器约 10 秒后
  `DXGI_ERROR_DEVICE_REMOVED`), 不用 dxcompiler.dll.
- 原生应用经 linux-dmabuf v4 零拷贝, 全屏且格式合适时直扫; pre-commit 钩子等 syncobj acquire point 或 dmabuf 的读 fence. 缺口: presentation
  不是硬件时间戳, 没有 tearing-control 和 VRR.
- 网页图层 (会话): vello 画进 web 自己 GBM 分配的 linear dmabuf. 交上去时不等 GPU 画完: 光栅线程的 sync_file 作为写 fence 挂到画布 dma-buf 上 (隐式同步, `DMA_BUF_IOCTL_IMPORT_SYNC_FILE`) 就 commit, 合成器在 GPU 上等它 (`Device::wait_for`: sync_file 临时导入 64 个二值信号量里的一个, 挂进下一次提交的等待; 导入失败把 fd 退回, 调用方在 CPU 上等), CPU 读画布时内核在 `DMA_BUF_IOCTL_SYNC` 里等; 挂不上 fence 的内核上照旧等 sync_file 落定再 commit. 光栅化线程 `acde-web` 一次一帧, CPU 编码和 GPU 执行
  重叠, 挪窗口不重新光栅化, 闲 2 秒 (`Raster::idle`) 放掉中间纹理和 vello 的中间缓冲 (见下「vello 的中间缓冲」). 一帧里所有窗口、所有图层按损伤区切出的块 (`Part::pieces`) 排进一张图集
  (`Raster` 的 `Atlas`, 架子式摆放, 先排高的; 宽高取这一帧最大的画布、至少 4096, 不超过设备的 2D 纹理上限; 放不下时退回按顺序分批), 整张图集
  一次 `Vello::render_clipped` (每块裁在自己的格子里), 再按原顺序在同一个编码器里清区、背景模糊、阴影、贴回画布 (`Composer` 的 `at` 是块在图集里
  的位置; 同一画布上连续的无阴影无滤镜块并成一个渲染通道); 只在编码器里有读图集的操作时才在 vello 之前提交一次, 不会每块一次 vello 渲染加两次提交
  (损伤区多 (最多 48 块) 时那样一帧要几十次提交).
  不带滤镜和背景模糊的图层 (`render::Layer::areas`, 只在没有非 SrcOver 合成的图层上给) 不再取整块外接框: 它的绘制矩形向外取整到像素 (加 2 像素)
  后两两相减成互不重叠的矩形 (超过 64 块退回外接框), 只按这些矩形切块. 第一个特效 (滤镜、阴影、背景模糊) 之前的普通块当底块; 后面的普通块完全
  落在某个底块里、且它和底块之间单独贴的块 (特效的范围含阴影和模糊外扩、背景模糊的采样区, 以及没并进去的普通块) 和更后的底块都不压到它时, 直接
  画进那个底块的格子 (按原顺序叠在底块之上, 裁在自己的范围内), 不再单独占一格、单独贴一次. .243 (Xe3, 1080p@144) 上满屏 60 张移动卡片、15 个
  滤镜层的压力页: 逐块贴要一帧 9.5 M 像素分 4 批 vello (约 9 M 像素是整屏的 4.4 倍), 这样是 6.5 M 像素一批; 冻结帧和逐块贴的结果逐像素比过, 只差在
  字形抗锯齿像素的量化上 (合并后少一次 8 位往返, 字色更准). 两套 vello 都在会话开始时建好 (先用 CPU 阶段, 见下「新 renderer 先走 CPU 阶段」): 光栅化线程自己的 (`vello warm-up`) 和
  页面画布、阴影、截图用的进程级 `Offscreen` (src/render `gpu.rs`, 进程里第一个光栅化线程起来时 (`Once`, 进程里可能有多个 `Raster`) 在 `acde-warm` 线程里 `gpu::warm()`, 日志 `offscreen vello warm-up`),
  不再等第一个用到画布或阴影的窗口打开时才编, 编的时候还拿着全进程一把 `Offscreen` 锁. 宿主窗口 (Windows、macOS、Linux 宿主) 同样在
  `hostwin/src/app.rs` 的 `run` 里 `Gpu::publish` 之后起 `acde-warm` 线程预编这套 `Offscreen` 着色器.
- **新 renderer 先走 CPU 阶段** (src/vello `vello_scene.rs`): `Vello::new` / `Vello::warmed` 先建 vello 的 `use_cpu: true` renderer (细光栅化之前的阶段在 CPU 上跑,
  只编 `fine_area` 一个着色器), 马上能画, 输出照旧写进同一张 wgpu 纹理; 同时起 `acde-vello-full` 线程在同一设备上建全 GPU 的 renderer, 建完 `pipelines::save`.
  来由: virgl 的驱动到第一次派发才编着色器, 原先 `Raster::new` 建管线 (约 176 ms) 加预热要等约 0.9 s, 新窗口这么久才出第一帧 (vello issue #485).
  - 换上: 每帧开头 (`render_clipped`) 看后台好了没有, 好了就换上并换编号 (GPU 图片照下面的 `follow` 重登), 记一行 `vello: full GPU pipelines ready after …ms`;
    建不出来 (错误作用域里有错或 panic) 记 warn, 一直用 CPU 阶段. 后台线程在 Linux 上 nice 10.
  - 每个 renderer (CPU 阶段的、后台全 GPU 的、`probe` 的、`trim` 重建的) 都经 `Vello::renderer` 建: vello 的 `num_init_threads = 1`, 全部管线在调用线程上建,
    包在 `checked` 里 (Validation 和 Internal 错误作用域加 `catch_unwind`), 有错就回错误, 管线无效的 renderer 不会被当成建好.
  - 为什么单线程: wgpu 的错误作用域只管压它的那个线程. vello 默认 (`None`) 起 `Vello shader initialisation worker thread` 并行建管线, 那些线程上的
    校验错误进不了作用域, 只到设备的未捕获处理 (`gpu.rs` 记 `wgpu error on thread … with no page to report it to`). vello 的 `reload_shaders` 也为此单线程建.
  - 建不出来: CPU 阶段的让 `Vello::new` / `Vello::warmed` 回错误, 和设备画不了一样 (`Raster::new` 失败, `Shared::vello` 回错误); 全 GPU 的照上面留在 CPU 阶段.
  - 代价 (单线程对并行, 空闲机器): 后台全 GPU 那次 M4 Metal 约 120 ms 对 66 ms, 容器里的 lavapipe 约 270–320 ms 对 195 ms, CPU 阶段先画, 不挡第一帧;
    `trim` 在调用线程上重建 (拿着 `Vello` 锁), M4 Metal release 约 14–17 ms 对 5 ms (着色器已在驱动缓存里, 全 GPU 管线).
  - 回归测试 `tests/gpu_request.rs` `pipelines_that_do_not_validate_are_never_ready`: 照 downlevel 限额直接开设备 (每阶段 4 个存储缓冲, vello 要 8; `Gpu::open`
    不会开出这样的设备), CPU 阶段能建能画, `full_pipelines` 为假, 主线程的作用域里没有错.
  - `Vello::full_pipelines(等多久)` 最多等这么久, 后台建好就换上, 回答现在是否在用全 GPU 管线; `tests/vello_trim.rs` 先用它等到全 GPU, 免得前后两次画跨了两种 renderer.
  - `Vello::warmed` (会话的 `Raster::new`) 在两个 renderer 上各画一次 64×64 预热: CPU 阶段的在调用线程上, 全 GPU 的在后台线程里. `Vello::new`
    (`Offscreen`、宿主窗口) 不预热: 预热会让 renderer 提前占上下面那 165 MiB 中间缓冲.
  - 预热的提交拿着出帧用的提交锁 (`Raster::new` 找发布的、设备相同的 `Gpu` 的 `Shared`): Vulkan 的 `arm` 把信号量挂在下一次提交上, 别的线程插进来的提交会把它带走.
  - 等预热画完用 `on_submitted_work_done` 加每 2 ms 一次非阻塞 `poll`, 不用阻塞的 `poll`: wgpu GLES 等 fence 时拿着 GL 上下文锁, 会卡住出帧线程.
  - CPU 阶段每帧要按 `BufferSizes` 写死的大小新分配并清零 CPU 缓冲, 再把细光栅化读的 (segments 48 MiB、ptcl 32 MiB 等) 整块上传, 只用在后台建好之前的几帧.
    换上前后只在形状边缘的抗锯齿覆盖率上有差别: CPU 阶段 (flatten、path_tiling 等) 和 GPU 着色器的浮点运算不完全一样, vello 0.3–0.6 的
    `vello_tests/tests/compare_gpu_cpu.rs` 也只要求两者的 FLIP 平均误差小于 0.01. `vello_scene.rs` 的单元测试 (要 GPU) 因此只要求离边缘 2 像素以外的像素
    和 GPU 图片内部逐字节相同, 边缘上的差别只打印出来.
- **vello 的中间缓冲** (闲时放掉): vello 0.12 每次画都按写死的大小 (`vello_encoding` `BufferSizes::new`, 和场景、目标尺寸无关) 从 renderer 自己的缓冲池
  取 bump 分配的中间缓冲: lines、segments 各 48 MiB, ptcl 32 MiB, tiles、seg_counts 各 16 MiB, blend_spill 4 MiB, bin_data 1 MiB, 共 165 MiB; 画完放回池里,
  池只增不减, vello 没有放掉它的接口. 场景里有图片时 renderer 还留着图片图集 (从 1024² 起翻倍, 页面上有铺满窗口的 WebGPU canvas 时 4096², 64 MiB).
  统一内存的机器上这些都是进程的物理内存 (macOS `footprint` 的 `Owned physical footprint (unmapped) (graphics)`). 每个画过的 renderer 各留一份,
  所以同一设备上的画都经一个 renderer: `Shared::vello(画)` (src/vello `offscreen.rs`) 锁着设备的那一个 `Vello` (第一次用时建) 交给调用方, 宿主窗口
  每个 web 的 `Presenter` 和进程级 `Offscreen` (canvas 当图片源、`getImageData`、`putImageData`、`shadowBlur`、`ctx.filter`、`capture` 用到它) 都这样画;
  各自留自己的 `Overrides` (下面的编号让它们在重建后各自重登 GPU 图片; `forget` 只撤掉已经没了的图片, 不碰别人登记的). 以前出帧和离屏各有一个
  renderer: DOM 每帧在变、页面同时画 2D canvas 时 (比如来回切换文档标签的界面) 两套 165 MiB 缓冲和两张图集同时留着, 进程 GPU 多出约 200 MiB.
  锁按 `Vello` → 提交锁的顺序拿, 拿着 `Vello` 时不去拿 `Offscreen` 锁. 会话每个 web 进程的 `Raster` (`Raster::new` 预热时就画一次) 用自己的设备, 仍是自己的 renderer. `Vello::trim` 重建 renderer (同一设备; 后台还没建好全 GPU 管线时重建的仍是 CPU 阶段的; 着色器走驱动缓存; 会话的 Vulkan 设备有 `PIPELINE_CACHE` 时管线还走 `vello::pipelines` 的 wgpu 管线缓存, 存在 `<缓存目录>/wgpu/<libacde 版本>/<适配器与驱动的键>` 下 (`gpu::cache`), 每个 `Vello` 的后台线程建完 (要预热的预热完) 后大小变了才写回, 写回后删掉别的版本留下的; 缓存目录按用户共享: 启动方给 `ACDE_GPU_CACHE_DIR` (绝对路径), 没给时是 `$XDG_CACHE_HOME/acde/gpu` (只放 GPU 缓存: 启动方把它整个可读写地挂进每个应用的沙箱, 所以不能是 `$XDG_CACHE_HOME/acde`, 那下面还有管家给各应用分的私有缓存 `apps/<应用>`); 启动方用 `gpu::cache::environment(目录)` 一次拿到要设的两个变量, 另一个是 `MESA_SHADER_CACHE_DIR=<目录>/mesa`, 让 Mesa 的驱动 (GL 路径和 Vulkan 驱动自己的着色器) 也把磁盘缓存放进同一个目录, Mesa 按驱动版本自己作废; 这个设备的队列在有 `VK_KHR/EXT_global_priority` 时要低优先级, 好让合成器先走,
  M4 Metal 约 15 ms, 单线程建, 见上「新 renderer 先走 CPU 阶段」) 再 `poll` 一次, 旧的缓冲池和图集随旧 renderer 放掉; 上次建好以来没画过就不重建 (回 `false`), 建不出来时留着旧的 (回错误).
  每个 `Vello` 建出来有个进程内唯一的编号, `Overrides` 记着给哪个编号登记过 GPU 图片 (`follow`), 换了就清掉重登 (不然新 renderer 把 GPU 图片当成
  没有字节的普通图片). 闲时调它的: 宿主窗口的出帧线程, 最后一次画出新内容 2 秒后 (acdev-next `docs/agents/hostwin.md`); 会话的 `Raster::idle` (acdes 光栅化线程
  闲 2 秒时调); 进程级 `Offscreen` 由 `acde-offscreen-trim` 线程在最后一次离屏绘制 2 秒后做 (`gpu::Offscreen::trim`, 拿着 `Offscreen` 锁, 这十几毫秒里
  画布绘制要等), 设备丢了时不做. 宿主窗口和 `Offscreen` 经 `Shared::trim_vello(闲多久)`: 设备的 renderer 最近这么久里有谁画过就不动 (回 `false`),
  所以谁最后画, 谁的计时到了才真的重建, 一个还在画时另一个的计时不会把共用的缓冲放掉. 代价在闲下来之后的第一帧: 重新分配并清零这些缓冲 (`tests/vello_trim.rs` 打出时间, M4 1280×800 含 GPU 执行: 平时 1.4–1.7 ms, 重建后第一次
  8.2–8.5 ms); 一直在画的窗口不受影响.
  宿主窗口 (M4, 1323×808@2x, 空闲 30 s) 进程的 GPU 部分: 只有文字的页面 239.6 → 53.3 MiB, 用了离屏画布 (`putImageData` / `getImageData`) 409.0 → 53.6 MiB,
  铺满窗口的 WebGPU canvas 336.1 → 89.4 MiB; 剩下的是窗口大小的页面纹理、草稿和合成器画布.
  「闲」要按 vello 算: 页面只有 WebGPU canvas 在变时, 前端可以不经 vello 出帧 (`vello::Hole` 找出场景里那张不透明、一对一、整像素的 GPU 图片和
  它的矩形, `Hole::above` 给出盖在它上面的命令, `Kept` 判断这一帧除了图片是哪一张以外和上一帧是否相同; `Composer::place_from` 从任意纹理贴),
  宿主窗口的出帧线程这样做 (acdev-next `docs/agents/hostwin.md`「只有 WebGPU canvas 变了的帧」), 中间缓冲因此在 canvas 动着时也能放掉. WebGPU canvas 的
  `present` 按 `alphaMode` 标 `GpuImage::set_opaque`; `opaque` 模式下 alpha 置 1 的那一遍推迟到第一个要读 alpha 的人 (`GpuImage::settle`:
  `Overrides::apply`、`Hole::find`、`render::gpu::read`、`image_pixels`、canvas 读回), 只贴 rgb 的路径不付这一遍.
  会话的 `Raster` 也走这条路: 平的段里每块用 `Hole::largest` (可缩放、取最大的一张, 采样同 vello 的 Low / Medium) 找出洞,
  洞里 `Composer::opaque_from` 不混合地贴图片 (alpha 记 1, 不清区, 不进 vello、不拷进 vello 的图集), 洞外的边条照常画 (去掉这张图片);
  盖在上面的内容 (`Hole::above`, 只许在新开的层里用非 SrcOver 混合) 画一次存进按 (平面, 段, 洞) 的缓存纹理, `Kept` 认出没变时只按它的绘制范围
  (至多 32 块) 混合贴回. `Content::segments` 给出内容的命令段 (`Drawing::segments`, 前端的 `Content` 转给它) 时, 除了图片所在的那段以外各段都没变 (同一份 `Arc` 或 64 条以内逐条相等且没有 GPU 图片)、那段只换了图片, 就不再取整块命令 (`scene_for`) 和逐条比对. 一块覆盖了此前没画过的区域时不清区、不混合地贴 (`Op::Cover`); 一批里只有一块且铺满时 vello 不再套裁剪层.
- **大画布** (边长超过 4096 的 canvas 位图, 上限见 render.md): vello 0.12 一次画不了这么大的目标 (ptcl 缓冲固定 2^23 个字, 每个 16×16 的块
  先占 64 个, 按 `vello_encoding` `BufferSizes::new` 和 `coarse.wgsl` 算约 5800² 以上就溢出), 它的图片图集最大 8192² 且每张图片整张拷进去. 所以:
  `Offscreen::draw` 目标两边都不超过 4096 时照旧一次画; 否则按 4064² 一块 (场景里有大于 4096 的 GPU 图片时 2032², 好让裁出的图片和别的
  图片一起放进 4096² 的图集) 画进一张临时纹理再拷进整张位图, 每块交上去后等它画完 (不等的话一张 16384² 一次排上百个命令缓冲,
  Metal 的命令缓冲资源表 (`MTLResourceList`, 每个 48 KiB) 涨到约 80 MiB 并一直留在进程的 malloc 里).
  `Vello::render_clipped` 里 `Fit` 把场景中大于 4096 的 GPU 图片 (大画布的位图) 和边长超过 8192 的 CPU 图片 (`<img>`、CSS 背景, 如 HiDPI
  雪碧图; vello 放不进图集就整张不画, libacde#76) 换成这次看得见的那块: 目标矩形 ∩ 裁剪 ∩ 填充形状反算到图片里,
  外扩 2 像素; 缩小着画 (每个目标像素对应 ≥ 2 个图片像素) 或这块边长超过 4096 时先按 2 的幂盒式缩小 (`shrink.wgsl`, 预乘平均, 最多 256 倍).
  CPU 图片先整张传成一张 GPU 纹理 (按图片 id 留到下一次渲染) 再同样裁; 超过设备 2D 纹理上限 (Metal 16384) 时在 CPU 上裁和缩小 (同样的盒式平均),
  只传这一块. 只处理非预乘的 RGBA8 (acrender 和 libacde 产生的都是). 看得见的部分在一个图块里时换成 Pad 采样的那块; Repeat / Reflect 采样又露出
  不止一块时 (平铺的背景): 两边都不超过 8192 的照常整张画, 更大的整张按倍数缩到 4096 以内、保留原来的采样方式, 用非等比的刷子变换让每块周期不变. 描边和字形的图片刷子不换.
  换出的图按 (图片, 代, 矩形, 倍数) 留到下一次渲染, 窗口每帧同一块不重拷. 不大于 4096 的 GPU 图片和不大于 8192 的 CPU 图片不经它, 照常画.
- **叠得太深的裁剪层** (src/vello `clips.rs`): vello 0.12 在一个 16×16 的块里叠着的层 (裁剪路径在这块里有边, 或是 `push_layer` 的混合层, 它在
  整个外框里都算) 超过 4 层 (`BLEND_STACK_SPLIT`) 时, 多出的每层在 `blend_spill` 里占 256 个字; 这个缓冲写死 2^20 个字, 即全场景合计 4096 块·层.
  超了 coarse 只记失败, fine 一个像素都不写: 目标纹理留着上一次画的内容 (画布刚放掉时是空的), `render_to_texture` 不报错.
  网页里 `overflow: hidden` 一层套一层, 常常是同一个矩形或比外层还大 (VSCodium 1361×835@2x 时一帧 60 个裁剪、最深 22 层, 视口右边和下边
  非 16 对齐的边上每块十几层, 合计超过 4096), 整页重画就画不出来, 窗口只剩底色. 所以场景交给 vello 时 (`VelloScene`) 用 `Clips` 记着
  当前看得见的范围 (目标或格子的矩形, 每进一层与这层的外框求交): 轴对齐的矩形裁剪 (`Rect`, 或四条横竖边围成的路径; 变换只有缩放和平移)
  盖住这个范围时什么也裁不掉, 不交给 vello, 配对的 `pop_layer` 也不交. `push_layer` 照交 (它把内容当一组合成, 里面可能有非 SrcOver 的混合).
  省掉的裁剪与外层的分数边重合时, 边上的像素只乘一次覆盖率.
  各不相同的裁剪照样可能套得太深, 所以 `Vello::render_clipped` 画之前先估: 有哪一项 (省掉之后) 超过 4 层时, `Spill` 按 vello 的规则在
  16×16 的格子上逐层累计每块的层数 (矩形裁剪只算四条边经过的块 (各外扩 1 像素), 别的裁剪算轮廓各段的外框经过的块, `push_layer` 算外框里
  所有的块; 都限在外层看得见的范围里), 合计 (每块超出 4 的层数之和, 全场景所有项一起算) 不超过 4096 的 7/8 时照常一次画; 超过就按块行把目标
  切成几段 (一行就超的再按块列切), 每段各自交一次 vello (场景平移, 只带碰到这段的项) 画进一张留着的临时纹理 (`parts`, 随 `trim` 放掉),
  再拷进目标的对应位置, 都按提交顺序排在同一队列上, 不等 GPU. 所以目标纹理要有 `COPY_DST`, 没有时这一次画回错误. 记一行 debug
  (`perf::raster`, `drawn in N parts`). 估计只会多算: 13 层错开 1 像素的嵌套 vello 实际要 4022, 估计不少于它; 14 层 (4566) 的 vello 画不出来.
  `tests/vello_clips.rs`: 2722×1670 上 48 层同样的裁剪 (靠省掉), 40 层各不相同的裁剪 (靠分段, 每个像素和接缝都对).
- 帧预算: 120 fps 下每帧 8 ms. 盯 acde-dom `test/cost.test.ts` / `test/caches.test.ts`、dom 原生的 `stats`; 提交里写测到的数.
- WebGPU (`navigator.gpu`, Linux 和 macOS; Windows 上还关着 (没编过也没跑过)): src/host `webgpu/`, 跑在光栅化线程的设备上; 页面的 `mapAsync` / `onSubmittedWorkDone` 回调由 `acde-gpu-poll` 线程办: 设备能导出 sync file 时 (会话里 `VK_KHR_external_semaphore_fd`, src/gpu `Gpu::wait_fence`) 它在提交锁里挂一个 `vello::Signals` 信号量、空提交一次、取出 sync file, `poll` 等它可读后非阻塞 `poll` 一次设备, 不用定时器; 没有时 (宿主窗口、没开这个扩展的设备) 才每 2 ms 非阻塞轮询. canvas 的帧数在途不经它 (见 `docs/agents/graphics/webgl.md`) (每帧路径上不用
  `poll(Wait)`, 它拿着 snatch 读锁会卡住别的线程的提交). WebGL 也只经 wgpu, 见 `docs/agents/graphics/webgl.md`.
  原生函数是引擎接口上的两张表 (`webgpu::GPU`、`canvas::CANVAS`). 写映射 (`mapAsync(WRITE)`) 的 `getMappedRange` 直接把 wgpu 映射出来的那段交给页面
  (`Store::from_raw`, 不拷贝), 那段的 `BufferViewMut` 由页面的 ArrayBuffer 和 `Buffer.views` 共同持有; `unmap` 先 detach 页面交回的每一段, 再清掉
  `views` 里的视图, 最后 `buffer.unmap()`, 所以 wgpu 不会在还有视图时 unmap (它会 panic), 页面也碰不到已失效的内存. 还有页面没交回的视图时
  `destroy` / 设备销毁不 destroy 这块缓冲区 (留给视图释放后回收). 读映射和 `mappedAtCreation` 仍拷一份: 读映射写回会被丢掉, 拷贝避免写只读映射;
  建时映射在 `unmap` 时把页面的内容写进映射. `unmap` 的参数是偏移数组, 后面依次跟各段 ArrayBuffer.

## src/render 的已知问题和测试数据

- 正好 4096×4096 的画布先 `putImageData`、再画几笔后当 `drawImage` 的来源缩小画进别的画布时可能是全透明 (推测: 离屏 vello 的图集里还留着前几次的
  4096² 位图, 放不下新的一张; 大于 4096 的走 `Fit`, 没有这个问题). 修改前后一样, 还没修.
- vello 0.11 没有图片的场景把图集当 1x1 重建、已上传的图片画空; 每个场景垫一块 1x1 渐变绕开 (src/vello `Vello::render`), 升级 vello 时看
  上游修了没有.
- `ACDE_PAINT_VERIFY=1` 下机器忙时 `tests/render/frame/damage.rs` 偶发等帧超时, 单独重跑都过.
- `tests/fixtures/replay/*.ops.gz` 是旧 acde-host 的 DOM 操作流 (`tests/render/frame/replay.rs` 回放, 格式见它), `svg/*.svg` 是简单 SVG 的对比用例, 元素的特殊渲染
  在 `tests/render/paint/elements.rs`. 渲染测试是一个测试程序 (`--test render`), 测试在同一个进程里并行跑; 要整个进程只给自己的放在
  `tests/render_alone/` (`--test render_alone`): `release_keeps_memory_flat` 读整个进程的常驻内存, 只在 Linux 上跑.
