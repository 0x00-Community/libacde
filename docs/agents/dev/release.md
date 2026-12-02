# 发版

前端用 path 依赖链运行时库: acdes 把本仓库检出在旁边 (`../libacde-next`), acdev-next 以子模块 `vendor/libacde-next` 钉完整提交号.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## crates.io

libacde 和编进它的几个 crate 也发在 crates.io. 仓库里的 crate 仍是 `publish = false`, 依赖仍是 git / path: `scripts/crates.py`
把源码放到仓库外、改写清单再发, 仓库不动.

- `python3 scripts/crates.py plan`: 要发的 crate、各自的版本、crates.io 上有没有.
- `python3 scripts/crates.py stage DIR`: 把 libacde (HEAD, 含 `scene/` 和 `vendor/blitz`) 的发版源码放进 DIR,
  改写清单: git 依赖换成精确 registry 版本或带精确版本的 staging path 依赖, 去掉 `publish = false`, 为各包带上许可证.
  已发布且提交一致的 acss 直接复用 registry 版本. staging 用 `js/acde.lock` 钉住的原生 esbuild（从 PATH 或
  `ACDEV_ESBUILD` 取）预编译 V8 和 j8 的七个 JS 模块，并写版本和 SHA-256 清单.
- `python3 scripts/crates.py check DIR`: cargo check 放好的 libacde, 再去掉 `[patch.crates-io]` 查一次.
- 先 `cargo login` (一次, token 只在 cargo 自己的 credentials 里), 再 `python3 scripts/crates.py publish DIR`: 按依赖顺序发
  crates.io 上还没有的版本. 在 macOS 等非 Linux 主机发布时, 用 `ACDE_WIRE_TARGET` 指定已安装的 Linux Rust 目标, 用于验证 `acde-wire`.

libacde、acde-dirs、acde-wire 用工作区的版本. 钉提交的 crate 发成 `<版本>-git.<提交号前 7 位>` (版本本来是预发布的接
`.git.<…>`). acde-scene 和 Blitz 分别用 `scene/` 和 `vendor/blitz/` 的 Git 树哈希代替提交号. Blitz 的版本再带 `.scene.s<树哈希前 7 位>`,
这样场景一变，Blitz 就能发布指向新场景版本的依赖清单.
blitz fork 的 crate 在 crates.io 上叫 `acde-blitz-*` (`blitz-*` 是上游的), 依赖方以 `package =` 保留原名, 代码不改; acss_taffy、
debug_timer 不改名. taffy 钉 crates.io 的正式版本，打包时直接复用。ACSS 的 Git 头如只包含发布后的文档说明，发版时仍复用同源码的 crates.io 版本。
crates.io 上的版本删不掉、不能重发, 只能 yank.

从 crates.io 编 libacde 时，`build.rs` 校验预编译模块的版本和 SHA-256，再复制进 `OUT_DIR`. 消费者不需要 Node、Bun 或 esbuild.
`[patch.crates-io]`
(`vendor/wgpu-hal`、`vendor/fontique`) 不随包走, 不在自己的根写同样的 patch 也能编, 只是用的是两个 crate 的原版 (改了什么见
`docs/agents/graphics/vendor.md`).

## 场景和 Blitz

`acde-scene` 的源码在 `scene/`. libacde 和 Blitz 都从这里取场景类型. Blitz fork 在 `vendor/blitz` 下构建,
用 `../../scene` 找到本库的场景 crate. 改了两边共用的场景接口时，在同一个仓库一起更新.

链接 libacde 的前端可用 `acde::scene` 取得同一组类型. 只用场景 crate 的前端走 path 依赖. acdes 取 `../libacde-next/scene`, acdev-next 取
`vendor/libacde-next/scene`. 这条路径跟它们依赖的 libacde checkout 一起更新.

Blitz fork 钉住公开的 acss Git 提交与 taffy 的 crates.io 版本。更新依赖时同步改 `vendor/blitz` 的清单和锁文件。
更新整份 Blitz 源码时记录确切上游提交，保留现有许可证与署名.
