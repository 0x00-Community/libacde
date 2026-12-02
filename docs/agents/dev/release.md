# 发版

前端用 path 依赖链运行时库: acdes 把本仓库检出在旁边 (`../libacde-next`), acdev-next 以子模块 `vendor/libacde-next` 钉完整提交号.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## crates.io

libacde 和编进它的几个 crate 也发在 crates.io. 仓库里的 crate 仍是 `publish = false`, 依赖仍是 git / path: `scripts/crates.py`
把源码放到仓库外、改写清单再发, 仓库不动.

- `python3 scripts/crates.py plan`: 要发的 crate、各自的版本、crates.io 上有没有.
- `python3 scripts/crates.py stage DIR`: 把 libacde (HEAD, 含 `scene/`)、blitz fork (子模块指的提交)、acss (钉的提交) 放进 DIR,
  改写清单: git 依赖换成精确 registry 版本或带精确版本的 staging path 依赖, 去掉 `publish = false`, 为各包带上许可证.
  已发布且提交一致的 acss 直接复用 registry 版本.
- `python3 scripts/crates.py check DIR`: cargo check 放好的 libacde, 再去掉 `[patch.crates-io]` 查一次.
- 先 `cargo login` (一次, token 只在 cargo 自己的 credentials 里), 再 `python3 scripts/crates.py publish DIR`: 按依赖顺序发
  crates.io 上还没有的版本.

libacde、acde-dirs、acde-wire 用工作区的版本. 钉提交的 crate 发成 `<版本>-git.<提交号前 7 位>` (版本本来是预发布的接
`.git.<…>`). acde-scene 用 `scene/` 的 Git 树哈希代替提交号. Blitz 的版本再带 `.scene.s<树哈希前 7 位>`,
这样场景一变，Blitz 就能发布指向新场景版本的依赖清单.
blitz fork 的 crate 在 crates.io 上叫 `acde-blitz-*` (`blitz-*` 是上游的), 依赖方以 `package =` 保留原名, 代码不改; acss_taffy、
debug_timer 不改名. taffy 是上游的提交, 以 `acde-taffy` 手工发 (lib 名仍是 `taffy`): 钉的提交变了要先手工发新的, 脚本只检查它在.
crates.io 上的版本删不掉、不能重发, 只能 yank.

从 crates.io 用 libacde 的人要知道两件事: 编它要有 bun (`build.rs` 用它打包 `js/`, 或以 `ACDEV_BUN` 指定); `[patch.crates-io]`
(`vendor/wgpu-hal`、`vendor/fontique`) 不随包走, 不在自己的根写同样的 patch 也能编, 只是用的是两个 crate 的原版 (改了什么见
`docs/agents/graphics/vendor.md`).

## 场景和 Blitz

`acde-scene` 的源码在 `scene/`. libacde 和 Blitz 都从这里取场景类型. Blitz fork 在 `vendor/blitz` 下构建,
用 `../../scene` 找到本库的场景 crate. 改了两边共用的场景接口时，同时更新 Blitz 子模块指向的提交.

直接用场景 crate 的前端也走 path 依赖. acdes 取 `../libacde-next/scene`, acdev-next 取
`vendor/libacde-next/scene`. 这条路径跟它们依赖的 libacde checkout 一起更新.

Blitz fork 钉住 acss (`Akira-TL/acss`) 和 taffy (DioxusLabs/taffy) 的 Git 提交. 升 acss 时先推 acss,
再更新 Blitz 的 `rev` 和锁文件并推 Blitz, 最后更新本仓库的子模块提交.
