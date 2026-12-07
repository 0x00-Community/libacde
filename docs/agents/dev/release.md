# 发版

前端用 path 依赖链运行时库: acdes 把本仓库检出在旁边 (`../libacde-next`), acdev-next 以子模块 `vendor/libacde-next` 钉完整提交号.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## crates.io

本仓库发布 libacde、acde-dirs、acde-wire. 源码工作区仍是 `publish = false`, 发版在仓库外暂存并改写清单.

- `python3 scripts/crates.py plan`: 查发行版本及已发布的渲染依赖.
- `python3 scripts/crates.py stage DIR`: 暂存 HEAD, 为本仓库发布的 crate 带上许可证. 渲染依赖沿用精确 registry 版本.
  用 `js/acde.lock` 钉住的原生 esbuild (从 PATH 或 `ACDEV_ESBUILD` 取) 预编译j8 的预编译 JS 模块, 并写版本和 SHA-256 清单.
- `python3 scripts/crates.py check DIR`: cargo check 放好的 libacde, 再去掉 `[patch.crates-io]` 查一次.
- 先 `cargo login` (一次, token 只在 cargo 自己的 credentials 里), 再 `python3 scripts/crates.py publish DIR`: 按依赖顺序发
  crates.io 上还没有的版本. 在 macOS 等非 Linux 主机发布时, 用 `ACDE_WIRE_TARGET` 指定已安装的 Linux Rust 目标, 用于验证 `acde-wire`.

三个 crate 共用工作区版本. crates.io 版本可 yank, 已发布的版本号不能再次上传.

从 crates.io 编 libacde 时，`build.rs` 校验预编译模块的版本和 SHA-256，再复制进 `OUT_DIR`. 消费者不需要 Node、Bun 或 esbuild.
`[patch.crates-io]`
(`vendor/wgpu-hal`、`vendor/fontique`) 不随包走, 不在自己的根写同样的 patch 也能编, 只是用的是两个 crate 的原版 (改了什么见
`docs/agents/graphics/vendor.md`).

## 场景和渲染

在 `new` 上, libacde、acdom 和 acrender 锁定同一个 crates.io `acde-scene`. 链接运行时的前端可用
`acde::scene` 取得同一组类型. 单独连接场景 crate 的调用方也应锁定同一个 registry 包.
DOM 和绘制的公共重导出是 `acde::render::acdom` 和 `acde::render::acrender`.

渲染源码与上游版权记录见 `0x00-Community/acrender` 的 `UPSTREAM` 和许可证. 旧快照的树为
`bc5b7ac73c5900f5f3060e50e277cc77923791a9` (libacde `96bad73e` 的 `vendor/blitz`).
